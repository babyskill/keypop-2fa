//! Where KeyPop keeps its files, and the iCloud sync switch.
//!
//! The vault is a single encrypted file. With sync on, that file lives in
//! the user's iCloud Drive folder (`<iCloud Drive>/KeyPop/vault.enc`);
//! iCloud only ever stores ciphertext — the master password and the
//! derived key never leave the device. History and the audit log always
//! stay local (per-machine metadata, and a leak-free design: they never
//! contain secrets or codes anyway).
//!
//! `KEYPOP_HOME` (tests, portable installs) always wins and disables the
//! sync path: a test home must never touch the real synced vault.
//! `KEYPOP_ICLOUD_DIR` overrides the iCloud Drive location (tests).

use std::path::PathBuf;

/// The user's home directory (`HOME`, or `USERPROFILE` on Windows).
fn real_home() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
}

/// The KeyPop home directory: `KEYPOP_HOME` or `~/.keypop`.
pub fn keypop_home() -> PathBuf {
    match std::env::var("KEYPOP_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => real_home().join(".keypop"),
    }
}

/// The iCloud Drive folder (macOS). May not exist when iCloud Drive is
/// off or the account has never enabled it.
pub fn icloud_drive_dir() -> PathBuf {
    if let Ok(d) = std::env::var("KEYPOP_ICLOUD_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    real_home().join("Library/Mobile Documents/com~apple~CloudDocs")
}

/// The folder inside iCloud Drive that holds the synced vault.
pub fn icloud_vault_path() -> PathBuf {
    icloud_drive_dir().join("KeyPop").join("vault.enc")
}

/// Read one `key = "value"` (or `key = value`) line from config.toml.
/// Deliberately a tiny line parser: the config file is hand-edited and
/// shared with the hotkey setting, so no TOML dependency is needed.
pub fn config_value(key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(keypop_home().join("config.toml")).ok()?;
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim();
                // Quoted value: take up to the closing quote. Bare value:
                // strip any trailing comment.
                let value = if let Some(quoted) = value.strip_prefix('"') {
                    quoted.split('"').next().unwrap_or("")
                } else {
                    value.split('#').next().unwrap_or("").trim()
                };
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

/// Sync is on when config.toml says `sync = "icloud"` and no test home
/// override is in play.
pub fn sync_enabled() -> bool {
    if std::env::var_os("KEYPOP_HOME").is_some() {
        return false;
    }
    config_value("sync").map(|v| v == "icloud").unwrap_or(false)
}

/// The vault file to open/create right now.
pub fn vault_path() -> PathBuf {
    if sync_enabled() {
        icloud_vault_path()
    } else {
        keypop_home().join("vault.enc")
    }
}

/// Write the `sync` setting into config.toml, preserving every other
/// line (hotkey etc.). Creates the file when missing.
pub fn set_sync(enabled: bool) -> Result<(), String> {
    let home = keypop_home();
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let path = home.join("config.toml");
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    let new_line = if enabled { "sync = \"icloud\"" } else { "sync = \"off\"" };
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("sync") && trimmed[4..].trim_start().starts_with('=') {
            if !replaced {
                out.push(new_line.to_string());
                replaced = true;
            }
            continue;
        }
        out.push(line.to_string());
    }
    if !replaced {
        out.push(new_line.to_string());
    }
    std::fs::write(&path, out.join("\n") + "\n").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parse_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("keypop-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("KEYPOP_HOME", &dir);
        assert_eq!(config_value("sync"), None);
        set_sync(true).unwrap();
        assert_eq!(config_value("sync").as_deref(), Some("icloud"));
        // Other settings survive a rewrite.
        let cfg = dir.join("config.toml");
        let mut raw = std::fs::read_to_string(&cfg).unwrap();
        raw.push_str("hotkey = \"cmd+k\"\n");
        std::fs::write(&cfg, raw).unwrap();
        set_sync(false).unwrap();
        assert_eq!(config_value("sync").as_deref(), Some("off"));
        assert_eq!(config_value("hotkey").as_deref(), Some("cmd+k"));
        std::env::remove_var("KEYPOP_HOME");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
