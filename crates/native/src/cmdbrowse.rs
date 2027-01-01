//! Command browser (TC's cm_CommandBrowser): every command with its menu, its cm_ name and its
//! keys; typing filters the list, Enter (or a double click) runs the chosen command.

use crate::app::App;
use crate::keys::SlintMods;
use crate::{CmdInfo, CmdRow};
use fxfm_core::keymap::{CommandDef, COMMANDS};
use slint::{ModelRc, VecModel};
use std::collections::BTreeMap;

const SELF_ID: &str = "cm_command_browser";

/// The open browser: the typed filter and the chosen row (in the filtered list).
#[derive(Default)]
pub struct CmdBrowser {
    filter: String,
    sel: usize,
    /// The field needs the filter set once when the browser opens.
    fresh: bool,
    /// The rows shown, and the filter they were made for (made again only when it changes).
    rows: std::rc::Rc<VecModel<CmdRow>>,
    rows_for: Option<String>,
}

/// The commands the browser lists for `filter`: every word must appear in the title, the
/// menu, the cm_ name or one of the keys (case-insensitive).
fn matching<'a>(
    commands: &'a [CommandDef],
    keys: &BTreeMap<String, Vec<String>>,
    filter: &str,
) -> Vec<&'a CommandDef> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    commands
        .iter()
        .filter(|c| c.available && c.id != SELF_ID)
        .filter(|c| {
            let mut hay = format!("{} {} {}", c.title, c.menu, c.id).to_lowercase();
            for k in keys.get(c.id).into_iter().flatten() {
                hay.push(' ');
                hay.push_str(&k.to_lowercase());
            }
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

impl App {
    pub(crate) fn show_command_browser(&mut self) {
        self.cmdb = Some(CmdBrowser {
            fresh: true,
            ..CmdBrowser::default()
        });
    }

    /// Each command's key labels, as the menus show them.
    fn command_keys(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (combo, id) in &self.keymap {
            let label = combo
                .parse::<fxfm_core::keymap::KeyCombo>()
                .map(|c| c.label(&self.mods))
                .unwrap_or_else(|_| combo.clone());
            out.entry(id.clone()).or_default().push(label);
        }
        for v in out.values_mut() {
            v.sort();
        }
        out
    }

    fn cmdb_list(&self) -> Vec<&'static CommandDef> {
        let filter = self.cmdb.as_ref().map_or("", |b| b.filter.as_str());
        matching(COMMANDS, &self.command_keys(), filter)
    }

    pub(crate) fn render_cmdb(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        if self.cmdb.is_none() {
            if ui.get_cmdb().open {
                ui.set_cmdb(CmdInfo::default());
            }
            return false;
        }
        let keys = self.command_keys();
        let list = self.cmdb_list();
        let b = self.cmdb.as_mut().expect("open");
        if b.fresh {
            b.fresh = false;
            ui.set_cmdb_filter(b.filter.clone().into());
        }
        b.sel = b.sel.min(list.len().saturating_sub(1));
        // Other renders (progress, pictures, timers) leave the rows and their scrolling alone.
        if b.rows_for.as_deref() != Some(b.filter.as_str()) {
            b.rows_for = Some(b.filter.clone());
            b.rows.set_vec(
                list.iter()
                    .map(|c| CmdRow {
                        title: c.title.into(),
                        menu: c.menu.into(),
                        id: c.id.into(),
                        keys: keys
                            .get(c.id)
                            .map_or(String::new(), |k| k.join(", "))
                            .into(),
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let total = matching(COMMANDS, &keys, "").len();
        let info = CmdInfo {
            open: true,
            count: format!("{} of {total}", list.len()).into(),
            sel: if list.is_empty() { -1 } else { b.sel as i32 },
            rows: ModelRc::from(b.rows.clone()),
        };
        if ui.get_cmdb() != info {
            ui.set_cmdb(info);
        }
        true
    }

    pub(crate) fn cmdb_edited(&mut self, text: &str) {
        if let Some(b) = self.cmdb.as_mut() {
            b.filter = text.to_string();
            b.sel = 0;
        }
    }

    pub(crate) fn cmdb_pick(&mut self, i: i32) {
        if let Some(b) = self.cmdb.as_mut() {
            b.sel = i.max(0) as usize;
        }
    }

    pub(crate) fn cmdb_act(&mut self, what: &str) {
        if what == "run" {
            let sel = self.cmdb.as_ref().map_or(0, |b| b.sel);
            let id = self.cmdb_list().get(sel).map(|c| c.id);
            self.cmdb = None;
            if let Some(id) = id {
                self.command(id);
            }
        } else {
            self.cmdb = None;
        }
    }

    pub(crate) fn cmdb_key(&mut self, text: &str, m: SlintMods) -> bool {
        let code = crate::keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        let n = self.cmdb_list().len();
        let Some(b) = self.cmdb.as_mut() else {
            return false;
        };
        let last = n.saturating_sub(1);
        match code.as_deref() {
            Some("Escape") => self.cmdb = None,
            // Nothing matches: Enter keeps the browser and the typed text.
            Some("Enter" | "NumpadEnter") if n == 0 => {}
            Some("Enter" | "NumpadEnter") => self.cmdb_act("run"),
            Some("ArrowUp") => b.sel = b.sel.saturating_sub(1),
            Some("ArrowDown") => b.sel = (b.sel + 1).min(last),
            Some("PageUp") => b.sel = b.sel.saturating_sub(13),
            Some("PageDown") => b.sel = (b.sel + 13).min(last),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_by_every_word() {
        let mut keys = BTreeMap::new();
        keys.insert("cm_copy".to_string(), vec!["F5".to_string()]);
        let all = matching(COMMANDS, &keys, "");
        assert!(all.iter().all(|c| c.available && c.id != SELF_ID));
        assert!(all.len() > 40);
        let ids =
            |f: &str| -> Vec<&str> { matching(COMMANDS, &keys, f).iter().map(|c| c.id).collect() };
        assert_eq!(ids("f5"), vec!["cm_copy"]);
        assert!(ids("CM_COPY").contains(&"cm_copy"));
        assert!(ids("folder tab").contains(&"cm_new_tab"));
        assert!(ids("zzzz-nothing").is_empty());
    }
}
