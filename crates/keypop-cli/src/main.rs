//! KeyPop CLI: init / add / list / code / recent / import.
//! Password comes from KEYPOP_PASSWORD, the macOS Keychain, or a hidden
//! interactive prompt (echo disabled, prompt on stderr).

use keypop_core::{otpauth, rank, Account, History, Vault};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn home_dir() -> PathBuf {
    keypop_core::paths::keypop_home()
}

/// Resolved by keypop-core: with `sync = "icloud"` in config.toml this is
/// the vault inside iCloud Drive; otherwise `~/.keypop/vault.enc`.
fn vault_path() -> PathBuf {
    keypop_core::paths::vault_path()
}
fn history_path() -> PathBuf {
    home_dir().join("history.json")
}

fn password() -> Result<String, String> {
    if let Ok(p) = std::env::var("KEYPOP_PASSWORD") {
        if !p.is_empty() {
            return Ok(p);
        }
    }
    // macOS Keychain (opt-in via `keypop keychain enable`): lets the MCP
    // server and the popup unlock without a password in any config file.
    if let Some(p) = keypop_core::keychain::stored_password() {
        return Ok(p);
    }
    prompt_password()
}

fn open_vault() -> Result<Vault, String> {
    Vault::open(&vault_path(), &password()?)
}

fn audit(channel: &str, account_id: &str, result: &str) {
    let line = format!("{}\t{}\t{}\t{}\n", now(), channel, account_id, result);
    let path = home_dir().join("audit.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn copy_to_clipboard(text: &str) -> bool {
    for (cmd, args) in [
        ("pbcopy", vec![]),
        ("wl-copy", vec![]),
        ("xclip", vec!["-selection", "clipboard"]),
    ] {
        if let Ok(mut child) = std::process::Command::new(cmd)
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    let result = match cmd {
        "init" => cmd_init(),
        "add" => cmd_add(rest),
        "list" => cmd_list(),
        "search" => cmd_search(rest),
        "serve" => cmd_serve(),
        "code" => cmd_code(rest),
        "recent" => cmd_recent(rest),
        "import" => cmd_import(rest),
        "sync" => cmd_sync(rest),
        "keychain" => cmd_keychain(rest),
        _ => {
            eprintln!(
                "keypop — light Rust 2FA\n\nUSAGE:\n  keypop init\n  keypop add --issuer GitHub --account you@mail --secret BASE32\n  keypop add --uri 'otpauth://totp/...'\n  keypop list\n  keypop code <query>     fuzzy search, prints + copies the code\n  keypop recent [--limit 5]\n  keypop import <file>    otpauth lines, Aegis/2FAS JSON, or Google Sheet CSV\n  keypop sync status|icloud|off   iCloud Drive sync of the encrypted vault\n  keypop keychain enable|disable|status   store the master password in the macOS Keychain"
            );
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn cmd_init() -> Result<(), String> {
    let pw = password()?;
    let v = Vault::create(&vault_path(), &pw)?;
    println!("vault created at {}", v.path.display());
    Ok(())
}

fn cmd_add(args: &[String]) -> Result<(), String> {
    let mut vault = open_vault()?;
    let mut account = if let Some(uri) = arg_value(args, "--uri") {
        otpauth::parse_otpauth(&uri)?
    } else {
        let issuer = arg_value(args, "--issuer").ok_or("--issuer required")?;
        let account = arg_value(args, "--account").ok_or("--account required")?;
        let secret = arg_value(args, "--secret").ok_or("--secret required")?;
        Account::new(&issuer, &account, &secret)
    };
    account.updated_at = now();
    let id = vault.upsert(account);
    vault.save()?;
    println!("saved: {id}");
    Ok(())
}

fn cmd_list() -> Result<(), String> {
    let vault = open_vault()?;
    if std::env::args().any(|a| a == "--json") {
        let list: Vec<_> = vault
            .accounts
            .iter()
            .map(|a| serde_json::json!({ "id": a.id, "issuer": a.issuer, "account": a.account }))
            .collect();
        println!("{}", serde_json::json!({ "accounts": list }));
        return Ok(());
    }
    for a in &vault.accounts {
        println!("{}\t{}\t{}", a.id, a.issuer, a.account);
    }
    Ok(())
}

/// `keypop search <query> --json` — ranked candidates for the native UI.
/// Never returns codes or secrets; the UI calls `code` for the chosen id.
fn cmd_search(args: &[String]) -> Result<(), String> {
    let query = args.iter().filter(|a| a.as_str() != "--json").cloned().collect::<Vec<_>>().join(" ");
    let vault = open_vault()?;
    let history = History::load(&history_path());
    let ranked = rank(&vault.accounts, &history, &query, now());
    let total = ranked.len();
    let list: Vec<_> = ranked
        .iter()
        .take(500)
        .map(|a| {
            let (_, remaining) = a.current_code(now()).unwrap_or_default();
            serde_json::json!({ "id": a.id, "issuer": a.issuer, "account": a.account, "seconds_remaining": remaining })
        })
        .collect();
    println!("{}", serde_json::json!({ "accounts": list, "total": total }));
    Ok(())
}

fn cmd_code(args: &[String]) -> Result<(), String> {
    let json_out = args.iter().any(|a| a == "--json");
    let query = args.iter().filter(|a| a.as_str() != "--json").cloned().collect::<Vec<_>>().join(" ");
    let vault = open_vault()?;
    let mut history = History::load(&history_path());
    let ranked = rank(&vault.accounts, &history, &query, now());
    let Some(account) = ranked.first() else {
        audit("cli", "-", "no-match");
        return Err(format!("no account matches '{query}'"));
    };
    if ranked.len() > 1 && keypop_core::fuzzy_score(ranked[1], &query)
        == keypop_core::fuzzy_score(account, &query)
    {
        eprintln!("ambiguous — candidates:");
        for a in &ranked {
            eprintln!("  {} ({} / {})", a.id, a.issuer, a.account);
        }
        audit("cli", "-", "ambiguous");
        return Err("refine the query".into());
    }
    let (code, remaining) = account.current_code(now())?;
    history.record(&account.id, now(), "cli");
    history.save(&history_path())?;
    audit("cli", &account.id, "code-issued");
    let copied = copy_to_clipboard(&code);
    if json_out {
        println!(
            "{}",
            serde_json::json!({ "code": code, "account_id": account.id, "issuer": account.issuer, "account": account.account, "seconds_remaining": remaining, "copied": copied })
        );
    } else {
        println!("{}  ({} / {}, {}s left{})", code, account.issuer, account.account, remaining, if copied { ", copied" } else { "" });
    }
    Ok(())
}

/// `keypop serve` — resident JSON-lines server for the native UI.
/// The vault is opened ONCE (Argon2 runs once), then each stdin line is a
/// request: {"cmd":"search","query":"git"} / {"cmd":"code","id":"..."} /
/// {"cmd":"list"} / {"cmd":"ping"}. Each answer is one JSON line.
/// Secrets never leave this process; answers contain metadata + codes only.
fn cmd_serve() -> Result<(), String> {
    use std::io::BufRead;
    let mut vault = open_vault()?;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: serde_json::Value =
            serde_json::from_str(&line).unwrap_or(serde_json::Value::Null);
        let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
        // iCloud sync: pick up writes from other machines before answering.
        vault.reload_if_changed();
        let answer = serve_one(&mut vault, cmd, &req);
        let _ = writeln!(stdout, "{answer}");
        let _ = stdout.flush();
    }
    Ok(())
}

fn serve_one(vault: &mut Vault, cmd: &str, req: &serde_json::Value) -> serde_json::Value {
    match cmd {
        "ping" => serde_json::json!({ "ok": true }),
        "list" => {
            let list: Vec<_> = vault
                .accounts
                .iter()
                .map(|a| serde_json::json!({ "id": a.id, "issuer": a.issuer, "account": a.account }))
                .collect();
            serde_json::json!({ "accounts": list })
        }
        "search" => {
            let query = req.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let history = History::load(&history_path());
            let ranked = rank(&vault.accounts, &history, query, now());
            // Return every match (the popup shows 8 rows and scrolls);
            // the cap only bounds a pathological payload.
            let total = ranked.len();
            let list: Vec<_> = ranked
                .iter()
                .take(500)
                .map(|a| {
                    let (_, remaining) = a.current_code(now()).unwrap_or_default();
                    serde_json::json!({ "id": a.id, "issuer": a.issuer, "account": a.account, "seconds_remaining": remaining })
                })
                .collect();
            serde_json::json!({ "accounts": list, "total": total })
        }
        "code" => {
            let id = req.get("id").and_then(|v| v.as_str()).unwrap_or("");
            match vault.find(id) {
                Some(account) => match account.current_code(now()) {
                    Ok((code, remaining)) => {
                        let mut history = History::load(&history_path());
                        history.record(&account.id, now(), "popup-native");
                        let _ = history.save(&history_path());
                        audit("popup-native", &account.id, "code-issued");
                        let copied = copy_to_clipboard(&code);
                        serde_json::json!({ "code": code, "account_id": account.id, "issuer": account.issuer, "account": account.account, "seconds_remaining": remaining, "copied": copied })
                    }
                    Err(e) => serde_json::json!({ "error": e }),
                },
                None => serde_json::json!({ "error": "unknown account id" }),
            }
        }
        "display" => {
            // Show the selected account's current code in the popup list.
            // Display only: no history record, no audit entry, no clipboard,
            // so the popup can refresh it live without polluting frecency.
            let id = req.get("id").and_then(|v| v.as_str()).unwrap_or("");
            match vault.find(id) {
                Some(account) => match account.current_code(now()) {
                    Ok((code, remaining)) => serde_json::json!({ "code": code, "account_id": account.id, "seconds_remaining": remaining }),
                    Err(e) => serde_json::json!({ "error": e }),
                },
                None => serde_json::json!({ "error": "unknown account id" }),
            }
        }
        "save" => serve_save(vault, req),
        "remove" => {
            let id = req.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if vault.remove(id, now()) {
                match vault.save() {
                    Ok(()) => {
                        audit("popup-native", id, "account-removed");
                        serde_json::json!({ "ok": true })
                    }
                    Err(e) => serde_json::json!({ "error": e }),
                }
            } else {
                serde_json::json!({ "error": "unknown account id" })
            }
        }
        "peek" => {
            // Quick mode: generate a code for a pasted secret / otpauth URI
            // WITHOUT saving anything. Nothing is written to disk or history.
            let input = req.get("input").and_then(|v| v.as_str()).unwrap_or("").trim();
            let parsed = if input.starts_with("otpauth://") {
                otpauth::parse_otpauth(input)
            } else {
                Ok(Account::new("", "", input))
            };
            match parsed {
                Ok(account) => match account.current_code(now()) {
                    Ok((code, remaining)) => serde_json::json!({
                        "code": code,
                        "issuer": account.issuer,
                        "account": account.account,
                        "seconds_remaining": remaining
                    }),
                    Err(e) => serde_json::json!({ "error": e }),
                },
                Err(e) => serde_json::json!({ "error": e }),
            }
        }
        _ => serde_json::json!({ "error": format!("unknown cmd {cmd}") }),
    }
}

/// {"cmd":"save","id":null|"existing-id","issuer":"...","account":"...",
///  "secret":"..."} — create or update an account and persist the vault.
/// On update, an empty secret keeps the stored one. The secret field may
/// also hold a full otpauth:// URI (issuer/account are taken from it).
fn serve_save(vault: &mut Vault, req: &serde_json::Value) -> serde_json::Value {
    let id = req.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let issuer = req.get("issuer").and_then(|v| v.as_str()).unwrap_or("").trim();
    let account_name = req.get("account").and_then(|v| v.as_str()).unwrap_or("").trim();
    let secret = req.get("secret").and_then(|v| v.as_str()).unwrap_or("").trim();

    let mut account = if !id.is_empty() {
        match vault.find(id) {
            Some(existing) => existing.clone(),
            None => return serde_json::json!({ "error": "unknown account id" }),
        }
    } else if secret.starts_with("otpauth://") {
        match otpauth::parse_otpauth(secret) {
            Ok(a) => a,
            Err(e) => return serde_json::json!({ "error": e }),
        }
    } else {
        Account::new(issuer, account_name, secret)
    };

    if !id.is_empty() {
        if !issuer.is_empty() {
            account.issuer = issuer.to_string();
        }
        if !account_name.is_empty() {
            account.account = account_name.to_string();
        }
        if secret.starts_with("otpauth://") {
            match otpauth::parse_otpauth(secret) {
                Ok(parsed) => {
                    account.secret_base32 = parsed.secret_base32;
                    account.digits = parsed.digits;
                    account.period = parsed.period;
                    account.algorithm = parsed.algorithm;
                }
                Err(e) => return serde_json::json!({ "error": e }),
            }
        } else if !secret.is_empty() {
            account.secret_base32 = keypop_core::normalize_secret(secret);
        }
    }
    if account.issuer.is_empty() || account.account.is_empty() {
        return serde_json::json!({ "error": "issuer and account are required" });
    }
    // Validate the secret before persisting anything.
    if let Err(e) = account.current_code(now()) {
        return serde_json::json!({ "error": format!("invalid secret: {e}") });
    }
    account.updated_at = now();
    let saved_id = vault.upsert(account.clone());
    match vault.save() {
        Ok(()) => {
            audit("popup-native", &saved_id, "account-saved");
            serde_json::json!({ "ok": true, "id": saved_id, "issuer": account.issuer, "account": account.account })
        }
        Err(e) => serde_json::json!({ "error": e }),
    }
}

fn cmd_recent(args: &[String]) -> Result<(), String> {
    let limit: usize = arg_value(args, "--limit").and_then(|v| v.parse().ok()).unwrap_or(5);
    let vault = open_vault()?;
    let history = History::load(&history_path());
    let ranked = rank(&vault.accounts, &history, "", now());
    for a in ranked.iter().take(limit) {
        let (uses, last) = history
            .entries
            .get(&a.id)
            .map(|e| (e.use_count, e.last_used_at))
            .unwrap_or((0, 0));
        println!("{}\t{}\t{}\tuses={} last={}", a.id, a.issuer, a.account, uses, last);
    }
    Ok(())
}

/// `keypop sync status|icloud|off` — iCloud Drive sync of the encrypted
/// vault file. Only the ciphertext ever leaves the machine; the password
/// is not needed (and never asked) for these operations.
fn cmd_sync(args: &[String]) -> Result<(), String> {
    use keypop_core::paths;
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    let local = home_dir().join("vault.enc");
    let cloud = paths::icloud_vault_path();
    match sub {
        "status" => {
            println!("sync: {}", if paths::sync_enabled() { "icloud" } else { "off" });
            println!("active vault: {}", vault_path().display());
            println!("local vault: {} ({})", local.display(), if local.exists() { "exists" } else { "missing" });
            println!("icloud vault: {} ({})", cloud.display(), if cloud.exists() { "exists" } else { "missing" });
            Ok(())
        }
        "icloud" => {
            let dir = paths::icloud_drive_dir();
            if !dir.exists() {
                return Err(format!(
                    "iCloud Drive folder not found at {} — enable iCloud Drive first",
                    dir.display()
                ));
            }
            std::fs::create_dir_all(cloud.parent().unwrap()).map_err(|e| e.to_string())?;
            match (local.exists(), cloud.exists()) {
                (true, false) => {
                    copy_atomic(&local, &cloud)?;
                    println!("copied local vault to iCloud: {}", cloud.display());
                }
                (false, true) => println!("adopting the vault already in iCloud"),
                (true, true) => {
                    let same = std::fs::read(&local).ok() == std::fs::read(&cloud).ok();
                    if !same {
                        return Err(
                            "local and iCloud vaults differ — refusing to overwrite either. \
                             Back one up, delete it, and run `keypop sync icloud` again."
                                .to_string(),
                        );
                    }
                    println!("local and iCloud vaults are identical");
                }
                (false, false) => println!("no vault yet — the next `keypop init` creates it in iCloud"),
            }
            paths::set_sync(true)?;
            println!("sync enabled (sync = \"icloud\" in config.toml)");
            Ok(())
        }
        "off" => {
            // While sync was on, the iCloud copy is the live one and the
            // local file is a stale pre-sync snapshot. Always bring the
            // iCloud vault back (backing the stale local copy up first)
            // — otherwise deleted accounts would silently resurrect.
            if cloud.exists() {
                if local.exists()
                    && std::fs::read(&local).ok() != std::fs::read(&cloud).ok()
                {
                    let backup = home_dir().join("vault.local-backup.enc");
                    copy_atomic(&local, &backup)?;
                    println!("previous local vault backed up to {}", backup.display());
                }
                copy_atomic(&cloud, &local)?;
                println!("copied iCloud vault back to {}", local.display());
            }
            paths::set_sync(false)?;
            println!("sync disabled — using the local vault");
            Ok(())
        }
        _ => Err("usage: keypop sync status|icloud|off".to_string()),
    }
}

/// Copy via temp file + rename so iCloud never sees a partial vault.
fn copy_atomic(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = to.with_extension(format!("enc.tmp-{}", std::process::id()));
    std::fs::copy(from, &tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

fn cmd_import(args: &[String]) -> Result<(), String> {
    let file = args.first().ok_or(
        "usage: keypop import <file> — otpauth:// lines, Aegis JSON, 2FAS JSON, or Google Sheet CSV",
    )?;
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let outcome = keypop_core::import::parse_import(&text)?;
    let mut vault = open_vault()?;
    let mut count = 0;
    for mut account in outcome.accounts {
        account.updated_at = now();
        vault.upsert(account);
        count += 1;
    }
    vault.save()?;
    println!("imported {count} account(s) from {} ({})", file, outcome.format);
    for e in &outcome.errors {
        eprintln!("skipped: {e}");
    }
    if !outcome.errors.is_empty() {
        println!("skipped {} entr(ies) — see above", outcome.errors.len());
    }
    Ok(())
}

/// `keypop keychain enable|disable|status` — store the master password in
/// the macOS Keychain so MCP/popup never need it in a config file.
/// `enable` verifies the password against the vault before storing it.
fn cmd_keychain(args: &[String]) -> Result<(), String> {
    use keypop_core::keychain;
    let sub = args.first().map(|s| s.as_str()).unwrap_or("status");
    match sub {
        "status" => {
            println!(
                "keychain: {}",
                if keychain::is_enabled() {
                    "enabled (master password stored in the macOS Keychain)"
                } else {
                    "not enabled"
                }
            );
            Ok(())
        }
        "enable" => {
            // Ask explicitly (env or prompt), never silently reuse an
            // already-stored Keychain value, and verify before storing.
            let pw = if let Ok(p) = std::env::var("KEYPOP_PASSWORD") {
                if p.is_empty() {
                    prompt_password()?
                } else {
                    p
                }
            } else {
                prompt_password()?
            };
            let _vault = Vault::open(&vault_path(), &pw)
                .map_err(|e| format!("password does not open the vault: {e}"))?;
            keychain::store_password(&pw)?;
            println!("stored in the macOS Keychain — MCP and the popup no longer need KEYPOP_PASSWORD");
            Ok(())
        }
        "disable" => {
            if keychain::remove_password()? {
                println!("removed from the Keychain");
            } else {
                println!("nothing was stored in the Keychain");
            }
            Ok(())
        }
        _ => Err("usage: keypop keychain enable|disable|status".to_string()),
    }
}

/// Read the master password from the terminal with echo disabled, so it
/// never appears on screen (or in scrollback / screen recordings). When
/// stdin is not a TTY (scripts, pipes), rpassword falls back to reading a
/// plain line, keeping automation working.
fn prompt_password() -> Result<String, String> {
    let pw = rpassword::prompt_password("KeyPop master password: ")
        .map_err(|e| e.to_string())?;
    Ok(pw.trim().to_string())
}
