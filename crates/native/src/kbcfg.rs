//! Configuration > Keyboard (phase 6), as `configureKeyboard` in `ui/config.js`: every command
//! with its keys (remove one with ×, Add key… waits for a new one), which keys act as TC's Alt
//! and Ctrl, the quick search keys, and Reset to TC defaults. Changes are saved at once.

use crate::app::App;
use crate::keys::{self, is_modifier_key, SlintMods};
use crate::{KbInfo, KbKey, KbRow};
use fxfm_backend::api;
use fxfm_core::keymap::{KeyCombo, COMMANDS};
use fxfm_ui_model::dialogs::{conflict_message, key_rows};
use fxfm_ui_model::keys::{
    capture_refusal, combo_from_event, mac_keys, modifier_choice_error, modifier_map, IS_LINUX,
};
use fxfm_ui_model::quicksearch::{quick_search_mode, QUICK_SEARCH_KEYS};
use slint::{ModelRc, SharedString, VecModel};

#[derive(Default)]
pub struct KbEdit {
    /// Add key…: waiting for a key for this command (id, label).
    capture: Option<(String, String)>,
    /// Why the last key pressed while waiting gives no combo.
    note: String,
    /// The Alt/Ctrl choice that could not be saved.
    error: String,
    /// Bindings macOS takes first: (combo, command id).
    conflicts: Vec<(String, String)>,
}

fn strings(v: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

impl App {
    pub(crate) fn configure_keyboard(&mut self) {
        let conflicts = self
            .state
            .keymap
            .lock()
            .map(|k| k.system_conflicts(&self.settings.modifiers))
            .unwrap_or_default();
        self.kbcfg = Some(KbEdit {
            conflicts,
            ..KbEdit::default()
        });
        self.focus_changed = true;
    }

    fn kb_label(&self, combo: &str) -> String {
        combo
            .parse::<KeyCombo>()
            .map(|c| c.label(&self.mods))
            .unwrap_or_else(|_| combo.to_string())
    }

    /// The keymap changed (saved): the menus show the new keys.
    fn kb_saved(
        &mut self,
        bindings: std::collections::BTreeMap<String, String>,
        conflicts: Vec<(String, String)>,
    ) {
        self.keymap = bindings;
        if let Some(k) = &mut self.kbcfg {
            k.conflicts = conflicts;
        }
        self.set_menus();
    }

    fn kb_save(&mut self, bindings: std::collections::BTreeMap<String, String>) {
        match api::save_keymap(&self.state, &bindings) {
            Ok(conflicts) => self.kb_saved(bindings, conflicts),
            Err(e) => self.message("Error", &format!("Cannot save keys: {e}")),
        }
    }

    /// × on a key chip: unbinds `combo`.
    pub fn kb_remove(&mut self, combo: &str) {
        let mut b = self.keymap.clone();
        b.remove(combo);
        self.kb_save(b);
    }

    /// Add key… on row `i`.
    pub fn kb_add(&mut self, i: usize) {
        let Some(c) = COMMANDS.get(i) else {
            return;
        };
        if let Some(k) = &mut self.kbcfg {
            k.capture = Some((c.id.to_string(), format!("{} › {}", c.menu, c.title)));
            k.note = "Escape cancels.".into();
        }
    }

    pub fn kb_button(&mut self, id: &str) {
        match id {
            "close" => {
                self.kbcfg = None;
                self.focus_changed = true;
            }
            "cancel-capture" => {
                if let Some(k) = &mut self.kbcfg {
                    k.capture = None;
                }
            }
            "open-settings" => {
                if let Err(e) = api::open_keyboard_settings() {
                    self.show_error(e);
                }
            }
            "reset" => {
                let mut spec = crate::dialog::Spec::new(
                    "Keyboard",
                    vec!["Reset all keys to the Total Commander defaults?".into()],
                    crate::dialog::yes_no(),
                );
                spec.default = 0;
                self.ask(spec, |app, a| {
                    if a.value.is_none() {
                        return;
                    }
                    match api::reset_keymap(&app.state) {
                        // The defaults avoid every key macOS reserves.
                        Ok(b) => app.kb_saved(b, vec![]),
                        Err(e) => app.message("Error", &format!("Cannot reset keys: {e}")),
                    }
                });
            }
            _ => {}
        }
    }

    /// The Alt, Ctrl or quick search choice changed (indexes into the lists shown).
    pub fn kb_mods_changed(&mut self, alt: usize, ctrl: usize, qs: usize) {
        let keys = mac_keys(IS_LINUX);
        let (Some((a, _)), Some((c, _))) = (keys.get(alt), keys.get(ctrl)) else {
            return;
        };
        let mut settings = self.settings.clone();
        if let Some((m, _)) = QUICK_SEARCH_KEYS.get(qs) {
            settings.quick_search = m.id().to_string();
        }
        let problem = modifier_choice_error(*a, *c, IS_LINUX);
        if let Some(k) = &mut self.kbcfg {
            k.error = problem
                .clone()
                .map(|p| format!("{p} Not saved."))
                .unwrap_or_default();
        }
        if problem.is_none() {
            settings.modifiers.alt = *a;
            settings.modifiers.ctrl = *c;
        }
        match api::save_settings(&self.state, settings.clone()) {
            Ok(conflicts) => {
                self.mods = modifier_map(&settings, IS_LINUX);
                self.qs_mode = quick_search_mode(&settings);
                self.settings = settings;
                if let Some(k) = &mut self.kbcfg {
                    k.conflicts = conflicts;
                }
                self.set_menus();
                if let Some(ui) = self.ui.upgrade() {
                    self.apply_settings(&ui);
                }
            }
            Err(e) => self.message("Error", &format!("Cannot save the keys: {e}")),
        }
    }

    /// A key in the dialog before the focused control sees it; true when used.
    pub fn kb_key(&mut self, text: &str, m: SlintMods) -> bool {
        if self.dialogs.is_open() {
            return false;
        }
        let fn_held = crate::physical::fn_held();
        let ev = keys::key_event(text, m, crate::physical::take_code());
        let capturing = self.kbcfg.as_ref().and_then(|k| k.capture.clone());
        let Some((id, _)) = capturing else {
            match ev.as_ref().map(|e| e.code.as_str()) {
                Some("Escape") => self.kb_button("close"),
                _ => return false,
            }
            return true;
        };
        // Waiting for the new key: every key is taken; a modifier alone waits.
        if is_modifier_key(text) {
            return true;
        }
        let Some(ev) = ev else {
            return true;
        };
        if ev.code == "Escape" {
            self.kb_button("cancel-capture");
            return true;
        }
        let Some(combo) = combo_from_event(&ev, self.mods, fn_held) else {
            let why = capture_refusal(&ev, self.mods, IS_LINUX, fn_held);
            if let (Some(k), Some(w)) = (&mut self.kbcfg, why) {
                k.note = w;
            }
            return true;
        };
        if combo.contains("Cmd+") {
            if let Some(k) = &mut self.kbcfg {
                k.note = if IS_LINUX {
                    "Super shortcuts belong to the desktop; use the keys chosen for Alt and Ctrl."
                } else {
                    "Command shortcuts belong to macOS; use the keys chosen for Alt and Ctrl."
                }
                .into();
            }
            return true;
        }
        if let Some(k) = &mut self.kbcfg {
            k.capture = None;
        }
        let owner = self.keymap.get(&combo).cloned();
        if owner.as_deref() == Some(id.as_str()) {
            return true;
        }
        let mut b = self.keymap.clone();
        b.insert(combo.clone(), id);
        match owner {
            None => self.kb_save(b),
            Some(o) => {
                let title = COMMANDS
                    .iter()
                    .find(|c| c.id == o)
                    .map_or(o.clone(), |c| c.title.to_string());
                let text = format!("{} is used by {title}. Reassign?", self.kb_label(&combo));
                self.ask(
                    crate::dialog::Spec::new("Keyboard", vec![text], crate::dialog::yes_no()),
                    move |app, a| {
                        if a.value.is_some() {
                            app.kb_save(b);
                        }
                    },
                );
            }
        }
        true
    }

    /// Puts the dialog on screen; true while it is open.
    pub(crate) fn render_kbcfg(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(k) = &self.kbcfg else {
            if ui.get_kbcfg().open {
                ui.set_kbcfg(KbInfo::default());
            }
            return false;
        };
        let keys = mac_keys(IS_LINUX);
        let pos = |m| keys.iter().position(|(k, _)| *k == m).unwrap_or(0) as i32;
        let saved = self.settings.modifiers;
        let qs = quick_search_mode(&self.settings);
        let rows: Vec<KbRow> = key_rows(COMMANDS, &self.keymap)
            .into_iter()
            .map(|r| KbRow {
                // The name the command line runs (TC's cm_ names).
                label: format!("{}  ({})", r.label, r.id).into(),
                keys: ModelRc::new(VecModel::from(
                    r.keys
                        .iter()
                        .map(|c| KbKey {
                            label: self.kb_label(c).into(),
                            combo: c.as_str().into(),
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        let fn_used = !IS_LINUX
            && (saved.alt == fxfm_core::config::MacKey::Fn
                || saved.ctrl == fxfm_core::config::MacKey::Fn);
        let info = KbInfo {
            open: true,
            key_names: strings(keys.iter().map(|(_, n)| n.to_string())),
            alt: pos(saved.alt),
            ctrl: pos(saved.ctrl),
            qs_names: strings(QUICK_SEARCH_KEYS.iter().map(|(_, n)| n.to_string())),
            qs: QUICK_SEARCH_KEYS
                .iter()
                .position(|(m, _)| *m == qs)
                .unwrap_or(0) as i32,
            fn_note: fn_used,
            error: k.error.as_str().into(),
            conflicts: strings(k.conflicts.iter().filter_map(|(c, _)| {
                c.parse::<KeyCombo>()
                    .ok()
                    .map(|c| conflict_message(&c, &self.mods))
            })),
            rows: ModelRc::new(VecModel::from(rows)),
            capture: k.capture.is_some(),
            capture_label: k
                .capture
                .as_ref()
                .map(|c| c.1.as_str())
                .unwrap_or("")
                .into(),
            capture_note: k.note.as_str().into(),
        };
        // Same rows: keep the model (the list keeps its scroll position).
        let now = ui.get_kbcfg();
        let same_rows = now.open && {
            use slint::Model;
            now.rows.row_count() == info.rows.row_count()
                && now.rows.iter().zip(info.rows.iter()).all(|(a, b)| {
                    a.keys.row_count() == b.keys.row_count()
                        && a.keys.iter().zip(b.keys.iter()).all(|(x, y)| x == y)
                })
        };
        if same_rows {
            ui.set_kbcfg(KbInfo {
                rows: now.rows,
                ..info
            });
        } else {
            ui.set_kbcfg(info);
        }
        true
    }
}
