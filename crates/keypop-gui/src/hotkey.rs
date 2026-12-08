//! Hotkey parsing + popup interaction state (unit-tested, no GUI deps).

use keypop_core::{rank, Account, History};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// Parse "cmd+k", "shift+k", "cmd+shift+k", "ctrl+space", "alt+shift+1"…
pub fn parse_hotkey(s: &str) -> Result<Hotkey, String> {
    let mut hk = Hotkey { cmd: false, ctrl: false, alt: false, shift: false, key: String::new() };
    for part in s.to_lowercase().split('+').map(|p| p.trim().to_string()) {
        match part.as_str() {
            "cmd" | "command" | "super" | "meta" | "win" => hk.cmd = true,
            "ctrl" | "control" => hk.ctrl = true,
            "alt" | "option" => hk.alt = true,
            "shift" => hk.shift = true,
            "" => return Err(format!("empty part in hotkey '{s}'")),
            key => {
                if !hk.key.is_empty() {
                    return Err(format!("hotkey '{s}' has more than one key"));
                }
                hk.key = key.to_string();
            }
        }
    }
    if hk.key.is_empty() {
        return Err(format!("hotkey '{s}' has no key"));
    }
    Ok(hk)
}

#[derive(Clone, Debug)]
pub struct Config {
    pub hotkey: Hotkey,
    pub copy_on_enter: bool,
    pub clear_clipboard_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: parse_hotkey("cmd+k").unwrap(),
            copy_on_enter: true,
            clear_clipboard_seconds: 20,
        }
    }
}

pub fn load_config(path: &PathBuf) -> Config {
    let mut cfg = Config::default();
    let Ok(text) = std::fs::read_to_string(path) else { return cfg };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "hotkey" => {
                if let Ok(hk) = parse_hotkey(v) {
                    cfg.hotkey = hk;
                }
            }
            "copy_on_enter" => cfg.copy_on_enter = v == "true",
            "clear_clipboard_seconds" => {
                if let Ok(n) = v.parse() {
                    cfg.clear_clipboard_seconds = n;
                }
            }
            _ => {}
        }
    }
    cfg
}

/// Selection state for the popup list.
pub struct PopupState<'a> {
    pub query: String,
    pub visible: Vec<&'a Account>,
    pub selected: usize,
}

impl<'a> PopupState<'a> {
    pub fn new(accounts: &'a [Account], history: &History, now: u64) -> Self {
        Self { query: String::new(), visible: rank(accounts, history, "", now), selected: 0 }
    }

    pub fn set_query(&mut self, accounts: &'a [Account], history: &History, q: &str, now: u64) {
        self.query = q.to_string();
        self.visible = rank(accounts, history, q, now);
        self.selected = 0;
    }

    pub fn move_down(&mut self) {
        if !self.visible.is_empty() {
            self.selected = (self.selected + 1).min(self.visible.len() - 1);
        }
    }

    pub fn move_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn current(&self) -> Option<&'a Account> {
        self.visible.get(self.selected).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_variants() {
        let hk = parse_hotkey("cmd+k").unwrap();
        assert!(hk.cmd && hk.key == "k" && !hk.shift);
        let hk = parse_hotkey("shift+k").unwrap();
        assert!(hk.shift && hk.key == "k" && !hk.cmd);
        let hk = parse_hotkey("Cmd+Shift+K").unwrap();
        assert!(hk.cmd && hk.shift && hk.key == "k");
        assert!(parse_hotkey("cmd+").is_err());
        assert!(parse_hotkey("cmd+k+j").is_err());
    }

    #[test]
    fn popup_navigation_clamps() {
        let accounts = vec![
            Account::new("GitHub", "a@b.c", "JBSWY3DPEHPK3PXP"),
            Account::new("AWS", "a@b.c", "JBSWY3DPEHPK3PXP"),
        ];
        let history = History::default();
        let mut st = PopupState::new(&accounts, &history, 1_700_000_000);
        assert_eq!(st.visible.len(), 2);
        st.move_down();
        st.move_down();
        assert_eq!(st.selected, 1);
        st.move_up();
        assert_eq!(st.selected, 0);
        st.set_query(&accounts, &history, "git", 1_700_000_000);
        assert_eq!(st.visible.len(), 1);
        assert_eq!(st.current().unwrap().issuer, "GitHub");
    }
}
