//! KeyPop core: TOTP/HOTP generation, otpauth:// parsing, encrypted vault,
//! and usage history with frecency ranking. No UI, no network.

pub mod history;
pub mod import;
pub mod keychain;
pub mod otp;
pub mod otpauth;
pub mod paths;
pub mod vault;

pub use history::{History, HistoryEntry};
pub use otp::{totp_at, Algorithm, OtpAccount};
pub use vault::{Tombstone, Vault};

use serde::{Deserialize, Serialize};

/// One stored 2FA account. `secret_base32` only ever exists inside the
/// encrypted vault (or in RAM while the vault is unlocked).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub issuer: String,
    pub account: String,
    pub secret_base32: String,
    #[serde(default = "default_digits")]
    pub digits: u32,
    #[serde(default = "default_period")]
    pub period: u64,
    #[serde(default)]
    pub algorithm: Algorithm,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Last modification time (unix seconds). Drives the iCloud sync
    /// merge: per account, the newest version wins. 0 in vaults written
    /// before sync existed.
    #[serde(default)]
    pub updated_at: u64,
}

fn default_digits() -> u32 {
    6
}
fn default_period() -> u64 {
    30
}

impl Account {
    pub fn new(issuer: &str, account: &str, secret_base32: &str) -> Self {
        Self {
            id: slugify(&format!("{issuer}-{account}")),
            issuer: issuer.to_string(),
            account: account.to_string(),
            secret_base32: normalize_secret(secret_base32),
            digits: default_digits(),
            period: default_period(),
            algorithm: Algorithm::Sha1,
            tags: Vec::new(),
            updated_at: 0,
        }
    }

    pub fn otp_account(&self) -> Result<OtpAccount, String> {
        OtpAccount::from_base32(&self.secret_base32, self.digits, self.period, self.algorithm)
    }

    /// Current code and seconds left in the current window.
    pub fn current_code(&self, now_unix: u64) -> Result<(String, u64), String> {
        let otp = self.otp_account()?;
        let code = totp_at(&otp, now_unix);
        let remaining = self.period - (now_unix % self.period);
        Ok((code, remaining))
    }

    /// Lowercase haystack used by fuzzy matching.
    pub fn haystack(&self) -> String {
        format!("{} {} {}", self.id, self.issuer, self.account).to_lowercase()
    }
}

pub fn normalize_secret(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_uppercase()
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Very small fuzzy matcher: every whitespace-separated token of `query`
/// must appear as a substring of the account haystack. Returns a score
/// (higher = better) or None when it does not match.
pub fn fuzzy_score(account: &Account, query: &str) -> Option<i64> {
    let hay = account.haystack();
    let q = query.to_lowercase();
    let mut score: i64 = 0;
    for token in q.split_whitespace() {
        if hay.contains(token) {
            score += 10;
            if account.issuer.to_lowercase().starts_with(token) {
                score += 5;
            }
        } else {
            return None;
        }
    }
    if q.trim().is_empty() {
        return Some(0);
    }
    Some(score)
}

/// Rank accounts for a query: fuzzy score first, then frecency from history.
pub fn rank<'a>(
    accounts: &'a [Account],
    history: &History,
    query: &str,
    now_unix: u64,
) -> Vec<&'a Account> {
    let mut scored: Vec<(i64, i64, &Account)> = accounts
        .iter()
        .filter_map(|a| {
            fuzzy_score(a, query).map(|s| (s, history.frecency(&a.id, now_unix), a))
        })
        .collect();
    scored.sort_by(|x, y| (y.0, y.1).cmp(&(x.0, x.1)));
    scored.into_iter().map(|(_, _, a)| a).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_and_secret_normalization() {
        assert_eq!(slugify("GitHub-kien@Example.com"), "github-kien-example-com");
        assert_eq!(normalize_secret("jbsw y3dp-eh"), "JBSWY3DPEH");
    }

    #[test]
    fn fuzzy_requires_all_tokens() {
        let a = Account::new("GitHub", "kien@example.com", "JBSWY3DPEHPK3PXP");
        assert!(fuzzy_score(&a, "git kien").is_some());
        assert!(fuzzy_score(&a, "git other").is_none());
        assert!(fuzzy_score(&a, "").is_some());
    }
}
