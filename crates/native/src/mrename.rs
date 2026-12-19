//! Multi-rename (Ctrl+M, phase 8), as the webview's `ui/multirename.js`: masks, search and
//! replace, case and counter, or names from a text file, with a live preview; presets in the
//! settings; Undo last rename. Works in local folders and in results lists.

use crate::app::{later, App};
use crate::keys::SlintMods;
use crate::{MrInfo, MrRow};
use fxfm_backend::api;
use fxfm_core::multirename::RenameItem;
use fxfm_ui_model::icons::is_local_folder;
use fxfm_ui_model::location::{is_search_location, join_location, last_component, parent_location};
use fxfm_ui_model::multirename::{
    multi_rename_plan, names_from_text, RenameCase, RenameEntry, RenameOptions, RenamePlan,
    MULTI_RENAME_HELP,
};
use fxfm_ui_model::operations::operation_sources;
use serde_json::{json, Value};
use slint::{ModelRc, SharedString, VecModel};
use std::collections::HashMap;

const CASES: [(RenameCase, &str); 5] = [
    (RenameCase::Same, "same"),
    (RenameCase::Lower, "lower"),
    (RenameCase::Upper, "upper"),
    (RenameCase::First, "first"),
    (RenameCase::Words, "words"),
];

/// The dialog's options as typed (kept for the session, as TC does, and in presets).
#[derive(Clone, Debug, PartialEq)]
pub struct MrFields {
    name: String,
    ext: String,
    search: String,
    replace: String,
    regex: bool,
    match_case: bool,
    case: RenameCase,
    start: String,
    step: String,
    digits: String,
    per_folder: bool,
}

impl Default for MrFields {
    fn default() -> Self {
        let d = RenameOptions::default();
        MrFields {
            name: d.name,
            ext: d.ext,
            search: d.search,
            replace: d.replace,
            regex: d.regex,
            match_case: d.match_case,
            case: d.case,
            start: d.start.to_string(),
            step: d.step.to_string(),
            digits: d.digits.to_string(),
            per_folder: d.per_folder,
        }
    }
}

/// A counter field as JS `Math.trunc(Number(s) || 0)` reads it.
fn number(s: &str, fallback: i64) -> i64 {
    match s.trim() {
        "" => fallback,
        t => t
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite() && *f != 0.0)
            .map_or(fallback, |f| f.trunc() as i64),
    }
}

impl MrFields {
    fn options(&self, names: Option<Vec<String>>) -> RenameOptions {
        RenameOptions {
            name: self.name.clone(),
            ext: self.ext.clone(),
            search: self.search.clone(),
            replace: self.replace.clone(),
            regex: self.regex,
            match_case: self.match_case,
            case: self.case,
            start: number(&self.start, 0),
            step: number(&self.step, 0),
            digits: number(&self.digits, 1),
            per_folder: self.per_folder,
            names,
        }
    }

    /// As the webview stores a preset (its field names).
    fn to_json(&self) -> Value {
        let case = CASES
            .iter()
            .find(|(c, _)| *c == self.case)
            .map_or("same", |(_, s)| s);
        json!({
            "name": self.name, "ext": self.ext, "search": self.search, "replace": self.replace,
            "regex": self.regex, "matchCase": self.match_case, "case": case,
            "start": self.start, "step": self.step, "digits": self.digits,
            "perFolder": self.per_folder,
        })
    }

    fn from_json(v: &Value) -> MrFields {
        let d = MrFields::default();
        let s = |k: &str, def: &str| match v.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => def.to_string(),
        };
        let b = |k: &str, def: bool| v.get(k).and_then(Value::as_bool).unwrap_or(def);
        let case = v
            .get("case")
            .and_then(Value::as_str)
            .and_then(|c| CASES.iter().find(|(_, s)| *s == c))
            .map_or(d.case, |(c, _)| *c);
        MrFields {
            name: s("name", &d.name),
            ext: s("ext", &d.ext),
            search: s("search", &d.search),
            replace: s("replace", &d.replace),
            regex: b("regex", d.regex),
            match_case: b("matchCase", d.match_case),
            case,
            start: s("start", &d.start),
            step: s("step", &d.step),
            digits: s("digits", &d.digits),
            per_folder: b("perFolder", d.per_folder),
        }
    }
}

/// An item to rename and its full path.
#[derive(Clone, Debug)]
struct MrItem {
    entry: RenameEntry,
    path: String,
}

/// The open Multi-rename dialog.
pub struct MrEdit {
    panel: usize,
    items: Vec<MrItem>,
    /// Names in each folder (None: unknown), for "already exists".
    names: HashMap<String, Option<Vec<String>>>,
    fields: MrFields,
    /// Names from a file instead of the masks.
    file_names: Option<Vec<String>>,
    file_note: String,
    preset: String,
    plan: RenamePlan,
    /// A message that replaces the preview's status line until the next change.
    note: Option<String>,
    busy: bool,
    /// The text fields must show `fields` (opened, a preset was picked).
    fields_stale: bool,
}

impl MrEdit {
    fn replan(&mut self) {
        let entries: Vec<RenameEntry> = self.items.iter().map(|i| i.entry.clone()).collect();
        let opts = self.fields.options(self.file_names.clone());
        let names = &self.names;
        self.plan = multi_rename_plan(&entries, &opts, &|f| names.get(f).cloned().flatten());
        self.note = None;
    }
}

/// Session memory: the last options, and the last finished rename for Undo
/// (path now, old name).
#[derive(Default)]
pub struct MrMemory {
    fields: Option<MrFields>,
    undo: Option<Vec<(String, String)>>,
}

impl App {
    /// Ctrl+M: the marked entries (or the one under the cursor).
    pub(crate) fn multi_rename(&mut self) {
        let a = self.active;
        let p = self.panel_ref(a);
        let src = operation_sources(&p.entries, &p.marked, p.cursor);
        if src.is_empty() {
            return;
        }
        let results = is_search_location(&p.location);
        if !results && !is_local_folder(&p.location) {
            self.message(
                "Multi-rename",
                "Multi-rename works in local folders and in search result lists.",
            );
            return;
        }
        let flags: HashMap<String, (bool, bool)> = self
            .results_of(a)
            .map(|r| {
                r.entries
                    .iter()
                    .map(|e| (e.name.clone(), (e.in_archive, e.mounted)))
                    .collect()
            })
            .unwrap_or_default();
        let blocked = src.iter().any(|e| {
            flags
                .get(&e.entry.name)
                .is_some_and(|(arc, mounted)| *arc || !*mounted)
        });
        if blocked {
            self.message(
                "Multi-rename",
                "Items inside archives or on unmounted volumes cannot be renamed.",
            );
            return;
        }
        let items: Vec<MrItem> = src
            .iter()
            .map(|e| {
                let path = e
                    .path
                    .clone()
                    .unwrap_or_else(|| join_location(&p.location, &e.entry.name));
                MrItem {
                    entry: RenameEntry {
                        name: if results {
                            last_component(&path)
                        } else {
                            e.entry.name.clone()
                        },
                        is_dir: e.entry.is_dir,
                        mtime: e.entry.mtime,
                        folder: parent_location(&path).unwrap_or_default(),
                    },
                    path,
                }
            })
            .collect();
        // Names in each folder: the panel's own listing, else listed once.
        let mut names: HashMap<String, Option<Vec<String>>> = HashMap::new();
        if !results {
            names.insert(
                p.location.clone(),
                Some(p.raw().iter().map(|e| e.entry.name.clone()).collect()),
            );
        }
        let folders: Vec<String> = items
            .iter()
            .map(|i| i.entry.folder.clone())
            .filter(|f| !names.contains_key(f))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let state = self.state.clone();
        std::thread::spawn(move || {
            for f in folders {
                let n = api::list_dir(&state, &f, true)
                    .ok()
                    .map(|l| l.into_iter().map(|e| e.name).collect());
                names.insert(f, n);
            }
            later(move |app| {
                let fields = app.mr_memory.fields.clone().unwrap_or_default();
                let mut edit = MrEdit {
                    panel: a,
                    items,
                    names,
                    fields,
                    file_names: None,
                    file_note: String::new(),
                    preset: String::new(),
                    plan: RenamePlan {
                        rows: vec![],
                        ok: false,
                        error: None,
                    },
                    note: None,
                    busy: false,
                    fields_stale: true,
                };
                edit.replan();
                app.mr = Some(edit);
            });
        });
    }

    fn preset_names(&self) -> Vec<String> {
        // BTreeMap keys: sorted.
        self.settings.rename_presets.keys().cloned().collect()
    }

    pub(crate) fn render_mr(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let presets = self.preset_names();
        let can_undo = self.mr_memory.undo.is_some();
        let Some(m) = self.mr.as_mut() else {
            ui.set_mr(MrInfo::default());
            return false;
        };
        if m.fields_stale {
            m.fields_stale = false;
            let f = &m.fields;
            ui.set_mr_name(f.name.as_str().into());
            ui.set_mr_ext(f.ext.as_str().into());
            ui.set_mr_search(f.search.as_str().into());
            ui.set_mr_replace(f.replace.as_str().into());
            ui.set_mr_start(f.start.as_str().into());
            ui.set_mr_step(f.step.as_str().into());
            ui.set_mr_digits(f.digits.as_str().into());
        }
        let rows: Vec<MrRow> = m
            .plan
            .rows
            .iter()
            .map(|r| MrRow {
                from: r.from.as_str().into(),
                to: match &r.error {
                    Some(e) => format!("{}  — {e}", r.to).into(),
                    None => r.to.as_str().into(),
                },
                state: if r.error.is_some() {
                    2
                } else {
                    i32::from(r.from != r.to)
                },
            })
            .collect();
        let changed = m.plan.rows.iter().filter(|r| r.from != r.to).count();
        let bad = m.plan.rows.iter().filter(|r| r.error.is_some()).count();
        let (status, status_bad) = match (&m.note, &m.plan.error) {
            (Some(n), _) => (n.clone(), true),
            (None, Some(e)) => (e.clone(), true),
            (None, None) if bad > 0 => (format!("{bad} name(s) cannot be used."), true),
            (None, None) => (
                format!("{changed} of {} will be renamed.", m.items.len()),
                false,
            ),
        };
        let mut list = vec![SharedString::from("(none)")];
        list.extend(presets.iter().map(|p| SharedString::from(p.as_str())));
        let preset = presets
            .iter()
            .position(|p| *p == m.preset)
            .map_or(0, |i| i as i32 + 1);
        let n = m.items.len();
        ui.set_mr(MrInfo {
            open: true,
            title: format!(
                "Multi-rename ({n} {})",
                if n == 1 { "item" } else { "items" }
            )
            .into(),
            presets: ModelRc::new(VecModel::from(list)),
            preset,
            from_file: m.file_names.is_some(),
            file_note: m.file_note.as_str().into(),
            regex: m.fields.regex,
            match_case: m.fields.match_case,
            case: CASES
                .iter()
                .position(|(c, _)| *c == m.fields.case)
                .unwrap_or(0) as i32,
            per_folder: m.fields.per_folder,
            rows: ModelRc::new(VecModel::from(rows)),
            status: status.into(),
            status_bad,
            can_start: !m.busy && m.plan.ok,
            can_undo,
            can_delete: !m.preset.is_empty(),
            help: MULTI_RENAME_HELP.into(),
        });
        true
    }

    /// Reads the text fields into the options and previews again.
    pub(crate) fn mr_changed(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(m) = self.mr.as_mut() else {
            return;
        };
        let f = &mut m.fields;
        f.name = ui.get_mr_name().into();
        f.ext = ui.get_mr_ext().into();
        f.search = ui.get_mr_search().into();
        f.replace = ui.get_mr_replace().into();
        f.start = ui.get_mr_start().into();
        f.step = ui.get_mr_step().into();
        f.digits = ui.get_mr_digits().into();
        self.mr_memory.fields = Some(m.fields.clone());
        m.replan();
    }

    pub(crate) fn mr_set(&mut self, what: &str, n: i32) {
        let presets = self.preset_names();
        let preset_values = self.settings.rename_presets.clone();
        let Some(m) = self.mr.as_mut() else {
            return;
        };
        match what {
            "regex" => m.fields.regex = n != 0,
            "match-case" => m.fields.match_case = n != 0,
            "per-folder" => m.fields.per_folder = n != 0,
            "case" => {
                m.fields.case = CASES
                    .get(n.max(0) as usize)
                    .map_or(RenameCase::Same, |c| c.0);
            }
            "preset" => {
                m.preset = if n <= 0 {
                    String::new()
                } else {
                    presets.get(n as usize - 1).cloned().unwrap_or_default()
                };
                if let Some(v) = preset_values.get(&m.preset) {
                    m.fields = MrFields::from_json(v);
                    m.fields_stale = true;
                }
            }
            _ => return,
        }
        self.mr_memory.fields = Some(m.fields.clone());
        m.replan();
    }

    pub(crate) fn mr_key(&mut self, text: &str, mods: SlintMods) -> bool {
        let code = crate::keys::key_event(text, mods, crate::physical::take_code()).map(|e| e.code);
        match code.as_deref() {
            Some("Escape") => self.mr_act("close"),
            Some("Enter" | "NumpadEnter") => self.mr_act("start"),
            _ => return false,
        }
        true
    }

    pub(crate) fn mr_act(&mut self, what: &str) {
        match what {
            "close" => self.mr = None,
            "start" => self.mr_start(),
            "undo" => self.mr_undo(),
            "file" => self.mr_file(),
            "save" => self.mr_save_preset(),
            "delete" => self.mr_delete_preset(),
            _ => {}
        }
    }

    fn mr_file(&mut self) {
        let Some(m) = self.mr.as_mut() else {
            return;
        };
        if m.file_names.take().is_some() {
            m.file_note.clear();
            m.replan();
            return;
        }
        let start = m
            .items
            .first()
            .map(|i| i.entry.folder.clone())
            .unwrap_or_default();
        crate::pickers::file(&start, |app, path| {
            let p = path.clone();
            std::thread::spawn(move || {
                let c = api::view_content(&p);
                later(move |app| {
                    let Some(m) = app.mr.as_mut() else {
                        return;
                    };
                    let name = last_component(&path);
                    match c {
                        Ok(fxfm_core::viewer::ViewContent::Text { text, .. }) => {
                            let names = names_from_text(&text);
                            m.file_note = format!("{name}: {} name(s)", names.len());
                            m.file_names = Some(names);
                            m.replan();
                        }
                        Ok(_) => m.note = Some(format!("Cannot read {name}: not a text file")),
                        Err(e) => m.note = Some(format!("Cannot read {name}: {e}")),
                    }
                });
            });
            let _ = app;
        });
    }

    fn store_presets(&mut self, next: std::collections::BTreeMap<String, Value>) -> bool {
        let mut s = self.settings.clone();
        s.rename_presets = next;
        match api::save_settings(&self.state, s.clone()) {
            Ok(_) => {
                self.settings = s;
                true
            }
            Err(e) => {
                if let Some(m) = self.mr.as_mut() {
                    m.note = Some(format!("Cannot save the preset: {e}"));
                }
                false
            }
        }
    }

    fn mr_save_preset(&mut self) {
        let Some(m) = self.mr.as_ref() else {
            return;
        };
        let current = m.preset.clone();
        let len = current.len();
        self.prompt(
            "Save preset",
            Some("Name of the preset:".into()),
            &current,
            Some((0, len)),
            |app, value| {
                let Some(name) = value
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                else {
                    return;
                };
                let Some(fields) = app.mr.as_ref().map(|m| m.fields.clone()) else {
                    return;
                };
                let mut next = app.settings.rename_presets.clone();
                next.insert(name.clone(), fields.to_json());
                if app.store_presets(next) {
                    if let Some(m) = app.mr.as_mut() {
                        m.preset = name;
                    }
                }
            },
        );
    }

    fn mr_delete_preset(&mut self) {
        let Some(name) = self.mr.as_ref().map(|m| m.preset.clone()) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let mut spec = crate::dialog::Spec::new(
            "Delete",
            vec![format!("Delete the preset {name}?")],
            crate::dialog::yes_no(),
        );
        spec.default = 0;
        self.ask(spec, move |app, a| {
            if a.value.is_none() {
                return;
            }
            let mut next = app.settings.rename_presets.clone();
            next.remove(&name);
            if app.store_presets(next) {
                if let Some(m) = app.mr.as_mut() {
                    m.preset.clear();
                }
            }
        });
    }

    fn mr_start(&mut self) {
        self.mr_changed();
        let Some(m) = self.mr.as_mut() else {
            return;
        };
        if !m.plan.ok || m.busy {
            return;
        }
        m.busy = true;
        let batch: Vec<(String, String)> = m
            .plan
            .rows
            .iter()
            .zip(&m.items)
            .filter(|(r, _)| r.from != r.to)
            .map(|(r, it)| (it.path.clone(), r.to.clone()))
            .collect();
        let panel = m.panel;
        self.mr_apply(panel, batch, false);
    }

    fn mr_undo(&mut self) {
        let Some(batch) = self.mr_memory.undo.clone() else {
            return;
        };
        let Some(m) = self.mr.as_mut() else {
            return;
        };
        if m.busy {
            return;
        }
        m.busy = true;
        let panel = m.panel;
        self.mr_apply(panel, batch, true);
    }

    /// Renames `batch` ((path, new name)), then refreshes the panels and reports.
    fn mr_apply(&mut self, panel: usize, batch: Vec<(String, String)>, undo: bool) {
        std::thread::spawn(move || {
            let items: Vec<RenameItem> = batch
                .iter()
                .map(|(p, n)| RenameItem {
                    path: p.into(),
                    new_name: n.clone(),
                })
                .collect();
            let res = api::multi_rename(&items);
            later(move |app| {
                let res = match res {
                    Ok(r) => r,
                    Err(e) => {
                        if let Some(m) = app.mr.as_mut() {
                            m.busy = false;
                            let what = if undo { "Undo" } else { "Multi-rename" };
                            m.note = Some(format!("{what}: {e}"));
                        }
                        return;
                    }
                };
                let moved: HashMap<String, String> = batch
                    .iter()
                    .zip(&res)
                    .filter_map(|((old, _), r)| {
                        r.path
                            .clone()
                            .filter(|p| p != old)
                            .map(|p| (old.clone(), p))
                    })
                    .collect();
                if !moved.is_empty() {
                    app.mr_moved(panel, &moved);
                }
                let failed: Vec<String> = batch
                    .iter()
                    .zip(&res)
                    .filter_map(|((p, _), r)| {
                        r.error
                            .as_ref()
                            .map(|e| format!("{}: {e}", last_component(p)))
                    })
                    .collect();
                let done = res.iter().filter(|r| r.path.is_some()).count();
                if undo {
                    app.mr_memory.undo = None;
                    app.mr = None;
                    app.show_message(if failed.is_empty() {
                        format!("Undo: {done} item(s) have their old names again.")
                    } else {
                        format!("Undo: {done} back; failed: {}", failed.join("; "))
                    });
                    return;
                }
                let back: Vec<(String, String)> = batch
                    .iter()
                    .filter_map(|(old, _)| {
                        moved.get(old).map(|now| (now.clone(), last_component(old)))
                    })
                    .collect();
                app.mr_memory.undo = (!back.is_empty()).then_some(back);
                if failed.is_empty() {
                    app.mr = None;
                    app.show_message(format!("Renamed {done} item(s)."));
                } else if let Some(m) = app.mr.as_mut() {
                    m.busy = false;
                    m.note = Some(format!(
                        "Renamed {done}; not renamed: {}",
                        failed.join("; ")
                    ));
                }
            });
        });
    }

    /// After a rename: results lists follow the moved paths, the cursor follows its item, and
    /// the panels are listed again.
    fn mr_moved(&mut self, panel: usize, moved: &HashMap<String, String>) {
        for i in 0..2 {
            if let Some(r) = self.results[i].as_mut() {
                for e in r.entries.iter_mut() {
                    if let Some(now) = moved.get(&e.path) {
                        let new_last = last_component(now);
                        e.name = match e.name.rfind('/') {
                            Some(k) => format!("{}/{new_last}", &e.name[..k]),
                            None => new_last,
                        };
                        e.path = now.clone();
                    }
                }
            }
        }
        let p = self.panel_ref(panel);
        let cur = p.cursor_entry().filter(|e| !e.up).map(|e| {
            e.path
                .clone()
                .unwrap_or_else(|| join_location(&p.location, &e.entry.name))
        });
        let now = cur.and_then(|c| moved.get(&c).cloned());
        let here = p.location.clone();
        self.panel_mut(panel).clear_marks();
        match now {
            Some(now) if !is_search_location(&here) => {
                self.refresh_with_cursor(panel, &here, Some(last_component(&now)));
                self.refresh_all_but(panel);
            }
            _ => self.refresh_all(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_fields_read_as_numbers() {
        assert_eq!(number("5", 0), 5);
        assert_eq!(number(" 2.9 ", 0), 2);
        assert_eq!(number("x", 0), 0);
        assert_eq!(number("", 1), 1);
        assert_eq!(number("0", 1), 1);
        assert_eq!(number("-3", 0), -3);
    }

    #[test]
    fn presets_keep_the_webview_field_names() {
        let f = MrFields {
            name: "[N]_[C]".into(),
            case: RenameCase::Upper,
            per_folder: true,
            ..Default::default()
        };
        let v = f.to_json();
        assert_eq!(v["case"], "upper");
        assert_eq!(v["perFolder"], true);
        assert_eq!(MrFields::from_json(&v), f);
        let old = json!({"name": "x", "start": 3, "case": "words"});
        let g = MrFields::from_json(&old);
        assert_eq!(
            (g.name.as_str(), g.start.as_str(), g.case),
            ("x", "3", RenameCase::Words)
        );
        assert_eq!(g.ext, "[E]");
    }
}
