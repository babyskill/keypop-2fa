//! KeyPop popup — egui window shell over the tested interaction core.
//!
//! Behaviour (docs/SPEC.md §2.1):
//! - Resident process, window starts hidden.
//! - Global hotkey (config, default Cmd+K) shows a small frameless window
//!   with ONE focused input and a frecency-ranked list.
//! - Enter copies the current code, records history, hides the window,
//!   and clears the clipboard after `clear_clipboard_seconds`.
//! - Esc or focus loss hides the window without issuing a code.

// On Windows this is a resident popup, not a console app: no console
// window behind it.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod hotkey;

use eframe::egui;
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use hotkey::{load_config, Config, Hotkey};
use keypop_core::{rank, History, Vault};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn home_dir() -> PathBuf {
    keypop_core::paths::keypop_home()
}

fn code_for_key(key: &str) -> Option<Code> {
    use Code::*;
    let upper = key.to_uppercase();
    let mut chars = upper.chars();
    match (chars.next(), chars.next()) {
        (Some(c @ 'A'..='Z'), None) => Some(match c {
            'A' => KeyA, 'B' => KeyB, 'C' => KeyC, 'D' => KeyD, 'E' => KeyE,
            'F' => KeyF, 'G' => KeyG, 'H' => KeyH, 'I' => KeyI, 'J' => KeyJ,
            'K' => KeyK, 'L' => KeyL, 'M' => KeyM, 'N' => KeyN, 'O' => KeyO,
            'P' => KeyP, 'Q' => KeyQ, 'R' => KeyR, 'S' => KeyS, 'T' => KeyT,
            'U' => KeyU, 'V' => KeyV, 'W' => KeyW, 'X' => KeyX, 'Y' => KeyY,
            _ => KeyZ,
        }),
        (Some(c @ '0'..='9'), None) => Some(match c {
            '0' => Digit0, '1' => Digit1, '2' => Digit2, '3' => Digit3,
            '4' => Digit4, '5' => Digit5, '6' => Digit6, '7' => Digit7,
            '8' => Digit8, _ => Digit9,
        }),
        _ => match upper.as_str() {
            "SPACE" => Some(Space),
            "ENTER" | "RETURN" => Some(Enter),
            "TAB" => Some(Tab),
            _ => None,
        },
    }
}

fn to_hotkey(hk: &Hotkey) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    if hk.cmd {
        mods |= Modifiers::SUPER;
    }
    if hk.ctrl {
        mods |= Modifiers::CONTROL;
    }
    if hk.alt {
        mods |= Modifiers::ALT;
    }
    if hk.shift {
        mods |= Modifiers::SHIFT;
    }
    let code = code_for_key(&hk.key)?;
    Some(HotKey::new(if mods.is_empty() { None } else { Some(mods) }, code))
}

struct KeyPopApp {
    config: Config,
    vault: Option<Vault>,
    history: History,
    password: String,
    unlock_error: String,
    query: String,
    selected: usize,
    visible: bool,
    booted: bool,
    just_shown: bool,
    has_focused: bool,
    shown_at: std::time::Instant,
    status: String,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    hotkey_id: Option<u32>,
}

impl KeyPopApp {
    fn new(config: Config) -> Self {
        let mut vault = None;
        let mut unlock_error = String::new();
        if let Ok(pw) = std::env::var("KEYPOP_PASSWORD") {
            if !pw.is_empty() {
                match Vault::open(&keypop_core::paths::vault_path(), &pw) {
                    Ok(v) => vault = Some(v),
                    Err(e) => unlock_error = e,
                }
            }
        }
        // Register the global hotkey.
        let (manager, id) = match to_hotkey(&config.hotkey) {
            Some(hk) => match GlobalHotKeyManager::new() {
                Ok(m) => {
                    let id = hk.id();
                    if m.register(hk).is_ok() {
                        (Some(m), Some(id))
                    } else {
                        (Some(m), None)
                    }
                }
                Err(_) => (None, None),
            },
            None => (None, None),
        };
        Self {
            history: History::load(&home_dir().join("history.json")),
            config,
            vault,
            password: String::new(),
            unlock_error,
            query: String::new(),
            selected: 0,
            visible: false,
            booted: false,
            just_shown: false,
            has_focused: false,
            shown_at: std::time::Instant::now(),
            status: String::new(),
            _hotkey_manager: manager,
            hotkey_id: id,
        }
    }

    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.just_shown = true;
        self.has_focused = false;
        self.shown_at = std::time::Instant::now();
        self.query.clear();
        self.selected = 0;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        // Nudge the window surface to redraw after being hidden: resending
        // the size forces a fresh frame on macOS (black-window workaround).
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(460.0, 264.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.visible = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn poll_hotkey(&mut self, ctx: &egui::Context) {
        if let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if Some(event.id) == self.hotkey_id && event.state == HotKeyState::Pressed {
                if self.visible {
                    self.hide(ctx);
                } else {
                    self.show(ctx);
                }
            }
        }
    }

    fn issue_code(&mut self, ctx: &egui::Context, account_idx: usize) {
        let Some(vault) = &self.vault else { return };
        let Some(account) = vault.accounts.get(account_idx) else { return };
        let account = account.clone();
        match account.current_code(now()) {
            Ok((code, _)) => {
                if self.config.copy_on_enter {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(code.clone());
                    }
                    let secs = self.config.clear_clipboard_seconds;
                    if secs > 0 {
                        let expected = code.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(secs));
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                if cb.get_text().map(|t| t == expected).unwrap_or(false) {
                                    let _ = cb.clear();
                                }
                            }
                        });
                    }
                }
                self.history.record(&account.id, now(), "popup");
                let _ = self.history.save(&home_dir().join("history.json"));
                self.status = format!("copied code for {}", account.issuer);
            }
            Err(e) => self.status = e,
        }
        self.hide(ctx);
    }
}

impl eframe::App for KeyPopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_hotkey(ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        // Boot frame: the window is created visible (starting hidden renders
        // black on macOS with eframe 0.29), rendered once, then hidden.
        if !self.booted {
            self.booted = true;
            if !self.visible {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("KeyPop");
                });
                self.hide(ctx);
                return;
            }
        }
        if !self.visible {
            return;
        }

        // Click-away to dismiss: hide on focus loss, but only after the
        // window has actually gained focus once and a short grace period
        // has passed (prevents the popup vanishing the instant it opens).
        match ctx.input(|i| i.viewport().focused) {
            Some(true) => self.has_focused = true,
            Some(false)
                if self.has_focused && self.shown_at.elapsed().as_millis() > 400 =>
            {
                self.hide(ctx);
                return;
            }
            _ => {}
        }

        // Liquid Glass card: translucent dark glass, 20px corners, hairline
        // light stroke, soft drop shadow, transparent window around it.
        let glass = egui::Frame {
            fill: egui::Color32::from_rgba_unmultiplied(26, 26, 32, 218),
            rounding: egui::Rounding::same(20.0),
            stroke: egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 48),
            ),
            shadow: egui::epaint::Shadow {
                offset: egui::vec2(0.0, 10.0),
                blur: 28.0,
                spread: 0.0,
                color: egui::Color32::from_rgba_unmultiplied(0, 0, 0, 110),
            },
            outer_margin: egui::Margin::same(12.0),
            inner_margin: egui::Margin::same(16.0),
            ..Default::default()
        };
        let panel = egui::CentralPanel::default().frame(glass);
        panel.show(ctx, |ui| {
            // macOS-flavoured accents inside the card.
            let style = ui.style_mut();
            style.visuals.selection.bg_fill = egui::Color32::from_rgb(10, 132, 255);
            style.visuals.selection.stroke =
                egui::Stroke::new(0.0, egui::Color32::TRANSPARENT);
            style.visuals.widgets.inactive.rounding = egui::Rounding::same(10.0);
            style.visuals.widgets.hovered.rounding = egui::Rounding::same(10.0);
            style.visuals.widgets.active.rounding = egui::Rounding::same(10.0);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            if self.vault.is_none() {
                ui.label("🔐 KeyPop — unlock vault");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .hint_text("master password")
                        .desired_width(f32::INFINITY),
                );
                if self.just_shown {
                    resp.request_focus();
                    self.just_shown = false;
                }
                let try_unlock = ui.button("Unlock").clicked()
                    || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if !self.unlock_error.is_empty() {
                    ui.colored_label(egui::Color32::RED, &self.unlock_error);
                }
                if try_unlock {
                    match Vault::open(&keypop_core::paths::vault_path(), &self.password) {
                        Ok(v) => {
                            self.vault = Some(v);
                            self.unlock_error.clear();
                            self.password.clear();
                            self.just_shown = true;
                        }
                        Err(e) => self.unlock_error = e,
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.hide(ctx);
                }
                return;
            }

            // Unlocked: ONE input + ranked list.
            let vault = self.vault.as_ref().unwrap();
            let ranked = rank(&vault.accounts, &self.history, &self.query, now());
            let ranked_idx: Vec<usize> = ranked
                .iter()
                .map(|a| vault.accounts.iter().position(|x| x.id == a.id).unwrap())
                .collect();
            if self.selected >= ranked_idx.len() {
                self.selected = 0;
            }

            let resp = egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22))
                .rounding(egui::Rounding::same(12.0))
                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .frame(false)
                            .font(egui::FontId::proportional(19.0))
                            .hint_text("Search accounts…  Enter copies the code")
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner;
            if self.just_shown {
                resp.request_focus();
                self.just_shown = false;
            }
            if resp.changed() {
                self.selected = 0;
            }

            if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                if !ranked_idx.is_empty() {
                    self.selected = (self.selected + 1).min(ranked_idx.len() - 1);
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                self.selected = self.selected.saturating_sub(1);
            }

            ui.add_space(4.0);
            for (row, &idx) in ranked_idx.iter().take(6).enumerate() {
                let a = &vault.accounts[idx];
                let (_, remaining) = a.current_code(now()).unwrap_or_default();
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
                if row == self.selected {
                    ui.painter().rect_filled(
                        rect,
                        egui::Rounding::same(10.0),
                        egui::Color32::from_rgb(10, 132, 255),
                    );
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        egui::Rounding::same(10.0),
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                    );
                }
                let text_color = if row == self.selected {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_rgb(235, 235, 240)
                };
                let sub_color = if row == self.selected {
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 190)
                } else {
                    egui::Color32::from_rgb(150, 150, 160)
                };
                ui.painter().text(
                    rect.left_top() + egui::vec2(12.0, 8.0),
                    egui::Align2::LEFT_TOP,
                    format!("{}  ", a.issuer),
                    egui::FontId::proportional(15.0),
                    text_color,
                );
                let issuer_w = ui.painter()
                    .layout_no_wrap(
                        a.issuer.clone(),
                        egui::FontId::proportional(15.0),
                        text_color,
                    )
                    .size()
                    .x;
                ui.painter().text(
                    rect.left_top() + egui::vec2(12.0 + issuer_w + 6.0, 9.0),
                    egui::Align2::LEFT_TOP,
                    a.account.clone(),
                    egui::FontId::proportional(13.5),
                    sub_color,
                );
                ui.painter().text(
                    rect.right_top() + egui::vec2(-12.0, 9.0),
                    egui::Align2::RIGHT_TOP,
                    format!("{remaining}s"),
                    egui::FontId::proportional(13.0),
                    sub_color,
                );
                if resp.clicked() {
                    self.selected = row;
                }
                if resp.double_clicked() {
                    self.issue_code(ctx, idx);
                    return;
                }
            }
            if ranked_idx.is_empty() {
                ui.weak("no account matches");
            }

            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(&idx) = ranked_idx.get(self.selected) {
                    self.issue_code(ctx, idx);
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.hide(ctx);
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let config = load_config(&home_dir().join("config.toml"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("KeyPop")
            .with_inner_size([460.0, 264.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_position([480.0, 160.0]),
        ..Default::default()
    };
    eframe::run_native(
        "KeyPop",
        options,
        Box::new(|_cc| Ok(Box::new(KeyPopApp::new(config)))),
    )
}
