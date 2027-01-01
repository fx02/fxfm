//! The main window's text fields (phase 6): the quick filter of each panel (TC Ctrl+S) and the
//! command line, as in `ui/panel.js` and `ui/app.js`.
//!
//! Quick filter: shows only the names matching the text; Escape clears it, Enter, Tab and
//! Up/Down give the keys back to the list (Up/Down also move the cursor). It is cleared when
//! the panel goes to another folder.
//!
//! Command line: Enter runs the text in Terminal in the active panel's folder (TC), Escape and
//! Tab give the keys back to the panels; F-keys, Ctrl/Alt commands and Up/Down keep working
//! while typing.

use crate::app::App;
use crate::keys::{self, SlintMods};
use fxfm_backend::api;
use fxfm_ui_model::keys::{cmdline_key_goes_to_panel, combo_from_event};
use slint::SharedString;

/// The text field that has the keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Field {
    #[default]
    None,
    /// The quick filter of side 0 or 1.
    Filter(usize),
    Cmdline,
    /// F2: the inline rename field of side 0 or 1.
    Rename(usize),
}

impl Field {
    /// Its `focus-target` in the window (see `main.slint`).
    pub fn target(self) -> Option<i32> {
        match self {
            Field::None => None,
            Field::Filter(i) => Some(5 + i as i32),
            Field::Cmdline => Some(7),
            Field::Rename(i) => Some(20 + i as i32),
        }
    }
}

impl App {
    /// Ctrl+S: the active panel's filter box, with its filter selected.
    pub(crate) fn open_filter(&mut self) {
        let a = self.active;
        self.quick_search_end();
        let text = self.panel_ref(a).filter.clone();
        if let Some(ui) = self.ui.upgrade() {
            let t = SharedString::from(text.as_str());
            if a == 0 {
                ui.set_left_filter_text(t);
            } else {
                ui.set_right_filter_text(t);
            }
        }
        self.set_field(Field::Filter(a));
    }

    /// Ctrl+Q-like focus on the command line (when it is shown).
    pub(crate) fn focus_cmdline(&mut self) {
        if self.settings.show_command_line {
            self.set_field(Field::Cmdline);
        }
    }

    pub(crate) fn set_field(&mut self, f: Field) {
        if self.field != f {
            self.field = f;
            self.focus_changed = true;
        }
    }

    /// The filter text of side `i` changed.
    pub fn filter_edited(&mut self, i: usize, text: &str) {
        let p = self.panel_mut(i);
        if p.filter != text {
            p.set_filter(text);
        }
    }

    /// A field got or lost the keyboard focus by a click (Slint moved it itself).
    pub fn field_focused(&mut self, f: Field, on: bool) {
        // A click elsewhere ends the inline rename without renaming (webview: blur).
        if !on && matches!(f, Field::Rename(_)) && self.field == f {
            self.rename_close();
            return;
        }
        if on {
            if let Field::Filter(i) = f {
                self.set_active(i);
            }
            self.field = f;
        } else if self.field == f {
            self.field = Field::None;
        }
    }

    /// A key in the filter box of side `i` (before the field sees it); true when used.
    pub fn filter_key(&mut self, i: usize, text: &str, m: SlintMods) -> bool {
        let code = keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        match code.as_deref() {
            Some("Escape") => {
                if let Some(ui) = self.ui.upgrade() {
                    if i == 0 {
                        ui.set_left_filter_text("".into());
                    } else {
                        ui.set_right_filter_text("".into());
                    }
                }
                self.panel_mut(i).set_filter("");
                self.set_field(Field::None);
            }
            Some("Enter") | Some("Tab") => self.set_field(Field::None),
            Some(k @ ("ArrowDown" | "ArrowUp")) => {
                self.set_field(Field::None);
                let p = self.panel_mut(i);
                let c = p.cursor as i64 + if k == "ArrowDown" { 1 } else { -1 };
                p.set_cursor(c);
            }
            _ => return false,
        }
        true
    }

    /// A key in the command line (before the field sees it); true when used.
    pub fn cmdline_key(&mut self, text: &str, m: SlintMods) -> bool {
        let physical = crate::physical::take_code();
        let fn_held = crate::physical::fn_held();
        let ev = keys::key_event(text, m, physical);
        let code = ev.as_ref().map(|e| e.code.clone());
        let combo = ev.and_then(|e| combo_from_event(&e, self.mods, fn_held));
        // Command+A/C/V/X/Z edit the text even while Command acts as Alt or Ctrl.
        let edit = fxfm_ui_model::pack::TextKey {
            meta: m.meta,
            code: code.as_deref().unwrap_or(""),
        };
        if fxfm_ui_model::pack::text_edit_key(&edit, &self.mods) {
            return false;
        }
        let plain = !(m.control || m.alt || m.meta || m.shift);
        match code.as_deref() {
            Some("Escape") if plain => {
                self.set_field(Field::None);
                return true;
            }
            Some("Enter") if plain => {
                // TC: after running, keys go to the panels again.
                if self.run_cmdline() {
                    self.set_field(Field::None);
                }
                return true;
            }
            _ => {}
        }
        if !cmdline_key_goes_to_panel(combo.as_deref()) {
            return false;
        }
        let combo = combo.unwrap_or_default();
        match self.keymap_command(&combo) {
            Some(id) => {
                // TC: Tab switches panels and leaves the command line.
                if id == "cm_switch_panel" {
                    self.set_field(Field::None);
                }
                self.command(&id);
            }
            None => {
                if combo == "Tab" {
                    self.set_field(Field::None);
                } else {
                    self.panel_combo(&combo);
                }
            }
        }
        true
    }

    /// Runs the command line's text in Terminal in the active panel's folder; false when empty.
    fn run_cmdline(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let command = ui.get_cmd_text().trim().to_string();
        if !self.settings.show_command_line || command.is_empty() {
            return false;
        }
        ui.set_cmd_text("".into());
        let dir = self.work_folder(self.active);
        match fxfm_ui_model::cmdline::cmdline_action(&command, &self.home, &dir) {
            fxfm_ui_model::cmdline::CmdAction::Cd(to) => {
                let a = self.active;
                self.resolve_location(to, move |app, to| {
                    if let Some(to) = to {
                        app.go(a, &to, None);
                    }
                });
                return true;
            }
            fxfm_ui_model::cmdline::CmdAction::Internal(id) => {
                match fxfm_core::keymap::COMMANDS.iter().find(|c| c.id == id) {
                    Some(c) if c.available => self.command(c.id),
                    Some(_) => self.show_error(format!("{id} is not available in this version")),
                    None => self.show_error(format!("Unknown command: {id}")),
                }
                return true;
            }
            fxfm_ui_model::cmdline::CmdAction::Shell => {}
        }
        let state = self.state.clone();
        std::thread::spawn(move || {
            if let Err(e) = api::run_in_terminal(&state, &dir, &command) {
                crate::app::later(move |app| app.show_error(format!("Command line: {e}")));
            }
        });
        true
    }

    /// Enter on the panels with text in the command line runs it (TC); true when it did.
    pub(crate) fn enter_runs_cmdline(&mut self) -> bool {
        self.run_cmdline()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_targets() {
        assert_eq!(Field::None.target(), None);
        assert_eq!(Field::Filter(0).target(), Some(5));
        assert_eq!(Field::Filter(1).target(), Some(6));
        assert_eq!(Field::Cmdline.target(), Some(7));
    }
}
