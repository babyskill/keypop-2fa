//! Bulk import from other 2FA tools.
//!
//! Supported inputs, auto-detected from the file content:
//! - **otpauth text** — one `otpauth://` URI per line (the original format).
//! - **Aegis** — plain (unencrypted) JSON export: top-level `db.entries`.
//!   Encrypted Aegis vaults are rejected with guidance to export plain.
//! - **2FAS** — plain JSON backup: top-level `services` array.
//!   Password-protected backups (`servicesEncrypted`) are rejected.
//! - **Google Sheet CSV** — a CSV export of the old `2fa-sheet-tool`
//!   sheet: column B is the email/account, column E is the base32 secret
//!   (spaces between groups of 4 are fine). Rows without a plausible
//!   secret in column E are skipped.
//!
//! Bad entries never abort the import: valid accounts are returned and
//! every skipped entry is reported in `errors`.

use crate::otp::Algorithm;
use crate::otpauth;
use crate::Account;
use serde_json::Value;

#[derive(Debug, Default)]
pub struct ImportOutcome {
    pub accounts: Vec<Account>,
    pub errors: Vec<String>,
    pub format: &'static str,
}

fn algo_from_str(s: &str) -> Algorithm {
    match s.to_ascii_uppercase().as_str() {
        "SHA256" => Algorithm::Sha256,
        "SHA512" => Algorithm::Sha512,
        _ => Algorithm::Sha1,
    }
}

/// A secret is plausible when, spaces removed, it decodes as base32 and
/// yields at least 10 bytes (a real TOTP secret is 16+ bytes).
fn plausible_secret(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = base32::decode(
        base32::Alphabet::Rfc4648 { padding: false },
        &cleaned.to_ascii_uppercase(),
    )?;
    if decoded.len() >= 10 {
        Some(cleaned.to_ascii_uppercase())
    } else {
        None
    }
}

pub fn parse_import(text: &str) -> Result<ImportOutcome, String> {
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') {
        let v: Value = serde_json::from_str(text)
            .map_err(|e| format!("not a recognized JSON export: {e}"))?;
        if v.get("db").is_some() {
            return parse_aegis(&v);
        }
        if v.get("services").is_some() || v.get("servicesEncrypted").is_some() {
            return parse_2fas(&v);
        }
        return Err(
            "unrecognized JSON — expected an Aegis export (db.entries) or a 2FAS backup (services)"
                .to_string(),
        );
    }
    if trimmed.starts_with("otpauth://") {
        return Ok(parse_otpauth_lines(text));
    }
    // Anything else with commas is treated as the sheet CSV.
    Ok(parse_sheet_csv(text))
}

fn parse_otpauth_lines(text: &str) -> ImportOutcome {
    let mut out = ImportOutcome { format: "otpauth", ..Default::default() };
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with("otpauth://") {
            out.errors.push(format!("line {}: not an otpauth:// URI", i + 1));
            continue;
        }
        match otpauth::parse_otpauth(line) {
            Ok(a) => out.accounts.push(a),
            Err(e) => out.errors.push(format!("line {}: {e}", i + 1)),
        }
    }
    out
}

fn parse_aegis(v: &Value) -> Result<ImportOutcome, String> {
    let db = v.get("db").cloned().unwrap_or(Value::Null);
    let entries = match db.get("entries").and_then(|e| e.as_array()) {
        Some(e) => e.clone(),
        None => {
            return Err(
                "this Aegis export is encrypted — in Aegis choose Export → plain JSON (unencrypted) and import that file"
                    .to_string(),
            )
        }
    };
    let mut out = ImportOutcome { format: "aegis", ..Default::default() };
    for (i, e) in entries.iter().enumerate() {
        let n = i + 1;
        let ty = e.get("type").and_then(|t| t.as_str()).unwrap_or("totp");
        if ty != "totp" {
            out.errors.push(format!("entry {n}: type {ty} is not supported (TOTP only)"));
            continue;
        }
        let info = e.get("info").cloned().unwrap_or(Value::Null);
        let secret = info.get("secret").and_then(|s| s.as_str()).unwrap_or("");
        let secret = match plausible_secret(secret) {
            Some(s) => s,
            None => {
                out.errors.push(format!("entry {n}: missing or invalid secret"));
                continue;
            }
        };
        let name = e.get("name").and_then(|s| s.as_str()).unwrap_or("").trim();
        let issuer = e
            .get("issuer")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .trim();
        let (issuer, account) = if issuer.is_empty() {
            (if name.is_empty() { "Aegis" } else { name }, name)
        } else {
            (issuer, if name.is_empty() { issuer } else { name })
        };
        if account.is_empty() {
            out.errors.push(format!("entry {n}: empty name"));
            continue;
        }
        let mut a = Account::new(issuer, account, &secret);
        if let Some(d) = info.get("digits").and_then(|d| d.as_u64()) {
            a.digits = d as u32;
        }
        if let Some(p) = info.get("period").and_then(|p| p.as_u64()) {
            a.period = p;
        }
        if let Some(al) = info.get("algo").and_then(|s| s.as_str()) {
            a.algorithm = algo_from_str(al);
        }
        out.accounts.push(a);
    }
    Ok(out)
}

fn parse_2fas(v: &Value) -> Result<ImportOutcome, String> {
    if v.get("servicesEncrypted").is_some() && v.get("services").is_none() {
        return Err(
            "this 2FAS backup is password-protected — export an unprotected backup (.2fas without a password) and import that file"
                .to_string(),
        );
    }
    let services = v
        .get("services")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = ImportOutcome { format: "2fas", ..Default::default() };
    for (i, s) in services.iter().enumerate() {
        let n = i + 1;
        let secret = s.get("secret").and_then(|x| x.as_str()).unwrap_or("");
        let secret = match plausible_secret(secret) {
            Some(x) => x,
            None => {
                out.errors.push(format!("service {n}: missing or invalid secret"));
                continue;
            }
        };
        let otp = s.get("otp").cloned().unwrap_or(Value::Null);
        let token_type = otp.get("tokenType").and_then(|t| t.as_str()).unwrap_or("TOTP");
        if !token_type.eq_ignore_ascii_case("TOTP") {
            out.errors
                .push(format!("service {n}: token type {token_type} is not supported (TOTP only)"));
            continue;
        }
        let name = s.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
        let issuer = otp.get("issuer").and_then(|x| x.as_str()).unwrap_or("").trim();
        let label = otp.get("label").and_then(|x| x.as_str()).unwrap_or("").trim();
        let (issuer, account) = if !issuer.is_empty() {
            (issuer, if label.is_empty() { name } else { label })
        } else {
            (if name.is_empty() { "2FAS" } else { name }, if label.is_empty() { name } else { label })
        };
        if account.is_empty() {
            out.errors.push(format!("service {n}: empty name/label"));
            continue;
        }
        let mut a = Account::new(issuer, account, &secret);
        if let Some(d) = otp.get("digits").and_then(|d| d.as_u64()) {
            a.digits = d as u32;
        }
        if let Some(p) = otp.get("period").and_then(|p| p.as_u64()) {
            a.period = p;
        }
        if let Some(al) = otp.get("algorithm").and_then(|x| x.as_str()) {
            a.algorithm = algo_from_str(al);
        }
        out.accounts.push(a);
    }
    Ok(out)
}

/// Minimal CSV row splitter: handles quoted fields, embedded commas and
/// doubled quotes. Good enough for spreadsheet exports.
fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '"' => in_quotes = true,
                ',' => {
                    fields.push(cur.trim().to_string());
                    cur = String::new();
                }
                _ => cur.push(c),
            }
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

/// The old Google Sheet layout (see `2fa-sheet-tool`): column B (index 1)
/// is the email/account, column E (index 4) is the base32 secret, often
/// written with a space every 4 characters.
fn parse_sheet_csv(text: &str) -> ImportOutcome {
    let mut out = ImportOutcome { format: "sheet-csv", ..Default::default() };
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        if cols.len() < 5 {
            continue;
        }
        let secret = match plausible_secret(&cols[4]) {
            Some(s) => s,
            None => continue, // header rows and rows without a 2FA secret
        };
        let account = cols[1].trim();
        if account.is_empty() || !account.contains('@') {
            out.errors.push(format!("row {}: secret found but column B is not an email", i + 1));
            continue;
        }
        out.accounts.push(Account::new("Google Sheet", account, &secret));
    }
    if out.accounts.is_empty() && out.errors.is_empty() {
        out.errors.push(
            "no rows matched the sheet layout (email in column B, base32 secret in column E)"
                .to_string(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aegis_plain_export() {
        let json = r#"{"version":1,"db":{"version":1,"entries":[
          {"type":"totp","name":"kien@example.com","issuer":"GitHub","info":{"secret":"JBSWY3DPEHPK3PXP","algo":"SHA1","digits":6,"period":30}},
          {"type":"hotp","name":"old","issuer":"X","info":{"secret":"JBSWY3DPEHPK3PXP","algo":"SHA1","digits":6,"counter":3}},
          {"type":"totp","name":"broken","issuer":"Y","info":{"secret":"!!","algo":"SHA1","digits":6,"period":30}}
        ]}}"#;
        let out = parse_import(json).unwrap();
        assert_eq!(out.format, "aegis");
        assert_eq!(out.accounts.len(), 1);
        assert_eq!(out.accounts[0].issuer, "GitHub");
        assert_eq!(out.accounts[0].account, "kien@example.com");
        assert_eq!(out.errors.len(), 2);
    }

    #[test]
    fn aegis_encrypted_rejected() {
        let json = r#"{"version":1,"header":{"slots":[],"params":{}},"db":"ciphertext..."}"#;
        assert!(parse_import(json).is_err());
    }

    #[test]
    fn twofas_plain_backup() {
        let json = r#"{"services":[
          {"name":"GitHub","secret":"JBSWY3DPEHPK3PXP","otp":{"label":"kien@example.com","issuer":"GitHub","digits":6,"period":30,"algorithm":"SHA1","tokenType":"TOTP"}},
          {"name":"Steam","secret":"JBSWY3DPEHPK3PXQ","otp":{"label":"kien","digits":8,"period":30,"algorithm":"SHA256","tokenType":"TOTP"}}
        ],"schemaVersion":3}"#;
        let out = parse_import(json).unwrap();
        assert_eq!(out.format, "2fas");
        assert_eq!(out.accounts.len(), 2);
        assert_eq!(out.accounts[0].issuer, "GitHub");
        assert_eq!(out.accounts[1].digits, 8);
        assert_eq!(out.accounts[1].algorithm, Algorithm::Sha256);
    }

    #[test]
    fn twofas_encrypted_rejected() {
        let json = r#"{"servicesEncrypted":"abc","schemaVersion":3}"#;
        assert!(parse_import(json).is_err());
    }

    #[test]
    fn sheet_csv_layout() {
        let csv = "STT,Email,Pass,Recovery,2fa\n\
                   1,kien@example.com,xxx,rec,JBSW Y3DP EHPK 3PXP\n\
                   2,other@mail.com,yyy,,not-a-secret\n\
                   3,dup@example.com,zzz,,JBSWY3DPEHPK3PXQ\n";
        let out = parse_import(csv).unwrap();
        assert_eq!(out.format, "sheet-csv");
        assert_eq!(out.accounts.len(), 2);
        assert_eq!(out.accounts[0].account, "kien@example.com");
        assert_eq!(out.accounts[0].secret_base32, "JBSWY3DPEHPK3PXP");
        assert_eq!(out.accounts[0].issuer, "Google Sheet");
    }

    #[test]
    fn otpauth_lines_collect_errors() {
        let text = "otpauth://totp/GitHub:kien@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub\nnot a uri\notpauth://totp/X?issuer=Y\n";
        let out = parse_import(text).unwrap();
        assert_eq!(out.format, "otpauth");
        assert_eq!(out.accounts.len(), 1);
        assert_eq!(out.errors.len(), 2);
    }
}
