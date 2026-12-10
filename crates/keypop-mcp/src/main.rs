//! KeyPop MCP server (stdio, JSON-RPC 2.0, MCP protocol 2024-11-05).
//! Tools: list_accounts, get_code, recent_accounts, add_account.
//! By design there is NO tool that returns a secret or exports the vault.

use keypop_core::{fuzzy_score, otpauth, rank, Account, History, Vault};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("KEYPOP_HOME").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        format!("{home}/.keypop")
    }))
}

struct Server {
    vault: Vault,
    history: History,
}

impl Server {
    fn open() -> Result<Self, String> {
        let password = match std::env::var("KEYPOP_PASSWORD") {
            Ok(p) if !p.is_empty() => p,
            _ => keypop_core::keychain::stored_password().ok_or(
                "no password available: set KEYPOP_PASSWORD or run `keypop keychain enable` (macOS) — vault stays locked",
            )?,
        };
        let vault = Vault::open(&keypop_core::paths::vault_path(), &password)?;
        let history = History::load(&home_dir().join("history.json"));
        Ok(Self { vault, history })
    }

    fn audit(&self, account_id: &str, result: &str) {
        let line = format!("{}\tmcp\t{}\t{}\n", now(), account_id, result);
        let path = home_dir().join("audit.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn public(a: &Account) -> Value {
        json!({ "id": a.id, "issuer": a.issuer, "account": a.account })
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        // iCloud sync: pick up writes from other machines.
        self.vault.reload_if_changed();
        match name {
            "list_accounts" => {
                let list: Vec<Value> = self.vault.accounts.iter().map(Self::public).collect();
                Ok(json!({ "accounts": list }))
            }
            "recent_accounts" => {
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                let ranked = rank(&self.vault.accounts, &self.history, "", now());
                let list: Vec<Value> = ranked
                    .iter()
                    .take(limit)
                    .map(|a| {
                        let (uses, last) = self
                            .history
                            .entries
                            .get(&a.id)
                            .map(|e| (e.use_count, e.last_used_at))
                            .unwrap_or((0, 0));
                        json!({ "id": a.id, "issuer": a.issuer, "account": a.account,
                                "use_count": uses, "last_used_at": last })
                    })
                    .collect();
                Ok(json!({ "accounts": list }))
            }
            "get_code" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let ranked = rank(&self.vault.accounts, &self.history, query, now());
                let Some(account) = ranked.first() else {
                    self.audit("-", "no-match");
                    return Ok(json!({ "error": "no account matches the query", "candidates": [] }));
                };
                // Refuse to guess when the runner-up ties on fuzzy score.
                if ranked.len() > 1
                    && fuzzy_score(ranked[1], query) == fuzzy_score(account, query)
                    && self.history.frecency(&ranked[1].id, now())
                        == self.history.frecency(&account.id, now())
                {
                    let cands: Vec<Value> = ranked.iter().map(|a| Self::public(a)).collect();
                    self.audit("-", "ambiguous");
                    return Ok(json!({ "error": "ambiguous query — pick an account id", "candidates": cands }));
                }
                let account = (*account).clone();
                let (code, remaining) = account.current_code(now())?;
                self.history.record(&account.id, now(), "mcp");
                let _ = self.history.save(&home_dir().join("history.json"));
                self.audit(&account.id, "code-issued");
                Ok(json!({
                    "account_id": account.id, "issuer": account.issuer,
                    "account": account.account, "code": code,
                    "seconds_remaining": remaining
                }))
            }
            "add_account" => {
                let mut account = if let Some(uri) = args.get("uri").and_then(|v| v.as_str()) {
                    otpauth::parse_otpauth(uri)?
                } else {
                    let get = |k: &str| args.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
                    Account::new(
                        &get("issuer").ok_or("issuer required")?,
                        &get("account").ok_or("account required")?,
                        &get("secret").ok_or("secret required")?,
                    )
                };
                account.updated_at = now();
                let id = self.vault.upsert(account);
                self.vault.save()?;
                self.audit(&id, "account-added");
                Ok(json!({ "id": id }))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }
}

fn tools_list() -> Value {
    json!([
        { "name": "list_accounts", "description": "List stored 2FA accounts (id, issuer, account). Never returns secrets.",
          "inputSchema": { "type": "object", "properties": {} } },
        { "name": "get_code", "description": "Get the current TOTP code for the account matching a fuzzy query (e.g. 'github'). Records usage history. Returns an error with candidates when ambiguous.",
          "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] } },
        { "name": "recent_accounts", "description": "Accounts ranked by frecency (most/recently used first) from usage history.",
          "inputSchema": { "type": "object", "properties": { "limit": { "type": "number" } } } },
        { "name": "add_account", "description": "Add a 2FA account from an otpauth:// URI or issuer+account+secret fields.",
          "inputSchema": { "type": "object", "properties": {
              "uri": { "type": "string" }, "issuer": { "type": "string" },
              "account": { "type": "string" }, "secret": { "type": "string" } } } }
    ])
}

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut server: Option<Server> = None;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let response: Option<Value> = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "keypop", "version": "0.1.0" }
                }
            })),
            "notifications/initialized" | "notifications/cancelled" => None,
            "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "tools/list" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools_list() } })),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(Value::Null);
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
                if server.is_none() {
                    match Server::open() {
                        Ok(s) => server = Some(s),
                        Err(e) => {
                            let _ = writeln!(stdout, "{}", json!({
                                "jsonrpc": "2.0", "id": id,
                                "result": { "isError": true,
                                    "content": [{ "type": "text", "text": e }] }
                            }));
                            let _ = stdout.flush();
                            continue;
                        }
                    }
                }
                let result = server.as_mut().unwrap().call_tool(name, &arguments);
                let body = match result {
                    Ok(v) => json!({ "content": [{ "type": "text", "text": v.to_string() }] }),
                    Err(e) => json!({ "isError": true, "content": [{ "type": "text", "text": e }] }),
                };
                Some(json!({ "jsonrpc": "2.0", "id": id, "result": body }))
            }
            _ => Some(json!({
                "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": format!("method not found: {method}") }
            })),
        };
        if let Some(resp) = response {
            let _ = writeln!(stdout, "{resp}");
            let _ = stdout.flush();
        }
    }
}
