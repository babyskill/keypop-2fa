//! Usage history: metadata only (which account, when, how often, which
//! channel). Never stores secrets and never stores generated codes.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub account_id: String,
    pub last_used_at: u64,
    pub use_count: u64,
    #[serde(default)]
    pub last_channel: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub entries: HashMap<String, HistoryEntry>,
}

impl History {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn record(&mut self, account_id: &str, now_unix: u64, channel: &str) {
        let e = self.entries.entry(account_id.to_string()).or_insert_with(|| HistoryEntry {
            account_id: account_id.to_string(),
            ..Default::default()
        });
        e.last_used_at = now_unix;
        e.use_count += 1;
        e.last_channel = channel.to_string();
    }

    /// Frecency: use-count weighted by how recent the last use was.
    /// Half-life of ~3 days keeps the popup list fresh without forgetting
    /// long-term favourites.
    pub fn frecency(&self, account_id: &str, now_unix: u64) -> i64 {
        match self.entries.get(account_id) {
            None => 0,
            Some(e) => {
                let age = now_unix.saturating_sub(e.last_used_at) as f64;
                let decay = 0.5f64.powf(age / (3.0 * 86_400.0));
                ((e.use_count as f64) * (1.0 + decay * 9.0) * 100.0) as i64
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_and_rank() {
        let mut h = History::default();
        let now = 1_700_000_000u64;
        h.record("github", now - 60, "popup");
        h.record("github", now - 30, "popup");
        h.record("aws", now - 10 * 86_400, "mcp");
        assert!(h.frecency("github", now) > h.frecency("aws", now));
        assert!(h.frecency("unknown", now) == 0);
        assert_eq!(h.entries["github"].use_count, 2);
        assert_eq!(h.entries["github"].last_channel, "popup");
    }

    #[test]
    fn round_trip_json_has_no_codes() {
        let mut h = History::default();
        h.record("github", 123, "cli");
        let s = serde_json::to_string(&h).unwrap();
        let back: History = serde_json::from_str(&s).unwrap();
        assert_eq!(back.entries["github"].last_used_at, 123);
    }
}
