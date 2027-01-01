//! Find files (Alt+F7, phase 8), as the webview's `ui/search.js` and `ui/searchhost.js`: its own
//! window that searches names over the index (Everywhere) or the active panel's folder, or the
//! files there containing a text; Enter goes to a result, F3 views or plays it, Feed to listbox
//! (Ctrl+Enter) shows the results in the active panel. The first Alt+F7 asks about the index.

use crate::app::{later, with, App};
use crate::keys::{self, SlintMods};
use crate::results::Results;
use crate::{FindInfo, FindRow, FindWindow};
use fxfm_backend::api;
use fxfm_ui_model::audio::is_audio_name;
use fxfm_ui_model::history::HistoryItem;
use fxfm_ui_model::keys::combo_from_event;
use fxfm_ui_model::location::last_component;
use fxfm_ui_model::results::{
    feed_items, go_target, index_button, move_index, next_result_sort, result_click,
    result_entries, result_row, search_label, search_request, search_scopes, search_under,
    search_window_state, sort_results, status_text, Batch, ClickMods, IndexAction, IndexState,
    Item, MoveKey, ResultSort, SearchEvent, SearchRequestInput, SearchScope, SearchStatus,
    SearchWindow, StatusInput, RESULT_COLUMNS,
};
use fxfm_ui_model::volumes::{
    missing_action, stale_volume, volume_mounted, volume_name, volume_of, MissingAction,
};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::collections::HashSet;
use std::time::Duration;

/// Typing waits this long before a search starts.
const DEBOUNCE: Duration = Duration::from_millis(120);

const FIRST_RUN_TEXT: &str = "fxfm can index this Mac's disk in the background so search finds files instantly. With Full Disk Access the index is complete; without it macOS may ask about some folders, and refused folders are skipped.";

/// Kept for the session: the last query and options of the window.
#[derive(Clone, Debug)]
pub struct FindMemory {
    query: String,
    text: String,
    scope: SearchScope,
    archives: bool,
    case_sensitive: bool,
    whole_words: bool,
    utf16: bool,
    regex: bool,
    not_containing: bool,
}

impl Default for FindMemory {
    fn default() -> Self {
        FindMemory {
            query: String::new(),
            text: String::new(),
            scope: SearchScope::Everywhere,
            archives: false,
            case_sensitive: false,
            whole_words: false,
            utf16: false,
            regex: false,
            not_containing: false,
        }
    }
}

/// Find files across windows: the session memory, the last closed window's results (for
/// Feed to listbox) and whether the first-run question was answered.
#[derive(Default)]
pub struct FindHost {
    pub(crate) win: Option<FindWin>,
    memory: FindMemory,
    last: (Vec<Item>, String),
    asked: bool,
}

pub struct FindWin {
    ui: FindWindow,
    state: SearchWindow,
    status: SearchStatus,
    /// The rows as shown (sorted), `sel` an index into it.
    view: Vec<Item>,
    sel: i64,
    marked: HashSet<String>,
    anchor: Option<usize>,
    sort: Option<ResultSort>,
    under: Option<String>,
    archives_on: bool,
    /// The scope was set to Current folder by a text search (not by the user).
    text_forced: bool,
    message: Option<String>,
    seq: u64,
    timer: slint::Timer,
    confirm: bool,
    focus_seq: i32,
}

impl FindWin {
    fn scope(&self) -> SearchScope {
        if self.ui.get_info().scope == 0 {
            SearchScope::Everywhere
        } else {
            SearchScope::Folder
        }
    }

    /// The search's label: the name, or the text it looked for.
    fn label(&self, m: &FindMemory) -> String {
        search_label(&self.ui.get_name(), &self.ui.get_text(), m.not_containing)
    }
}

impl App {
    /// Alt+F7: opens the window, or brings the open one forward (its Current folder becomes
    /// the active panel's).
    pub(crate) fn open_search(&mut self) {
        let loc = self.panel_ref(self.active).location.clone();
        if let Some(w) = self.find.win.as_mut() {
            // Not `show()` again: an open window stops repainting after that.
            use slint::winit_030::WinitWindowAccessor;
            w.ui.window().with_winit_window(|w| w.focus_window());
            w.focus_seq += 1;
            w.ui.set_focus_seq(w.focus_seq);
            self.find_set_location(&loc);
            return;
        }
        let state = self.state.clone();
        std::thread::spawn(move || {
            let status = serde_json::to_value(state.search.status())
                .ok()
                .and_then(|v| serde_json::from_value::<SearchStatus>(v).ok())
                .unwrap_or_default();
            later(move |app| app.search_status_ready(status));
        });
    }

    fn search_status_ready(&mut self, status: SearchStatus) {
        if self.find.win.is_some() {
            return;
        }
        if status.state != IndexState::NotAsked || self.find.asked {
            return self.show_find(status);
        }
        let spec = crate::dialog::Spec {
            default: 1,
            ..crate::dialog::Spec::new(
                "Find files",
                vec![FIRST_RUN_TEXT.to_string()],
                vec![
                    crate::dialog::Btn::new("Open Privacy settings", Some("privacy")),
                    crate::dialog::Btn::new("Build index", Some("build")),
                    crate::dialog::Btn::new("Not now", None),
                ],
            )
        };
        self.ask(spec, move |app, a| {
            let mut status = status;
            match a.value {
                Some("build") => {
                    if let Err(e) = fxfm_backend::search::commands::search_build(&app.state) {
                        app.show_error(format!("Cannot build the index: {e}"));
                        return;
                    }
                    app.settings.search.index = Some(true);
                    status.state = IndexState::Building;
                }
                other => {
                    app.find.asked = true;
                    if other == Some("privacy") {
                        if let Err(e) = api::open_fda_settings() {
                            app.show_error(e);
                        }
                    }
                }
            }
            app.show_find(status);
        });
    }

    fn show_find(&mut self, status: SearchStatus) {
        let ui = match FindWindow::new() {
            Ok(ui) => ui,
            Err(e) => return self.show_error(format!("Find files: {e}")),
        };
        crate::physical::hook(ui.window());
        crate::app::apply_window_geom(ui.window(), self.layouts.get("find"));
        let saved_sort = self.layouts.get("find").and_then(|l| {
            let by = l.get("sortBy")?.as_str()?;
            let by = RESULT_COLUMNS.iter().copied().find(|c| c.id() == by)?;
            let desc = l.get("sortDesc").and_then(serde_json::Value::as_bool) == Some(true);
            Some(ResultSort { by, desc })
        });
        self.state.search.acquire();
        let m = self.find.memory.clone();
        ui.set_chrome_font(self.settings.dialog_font_px());
        ui.set_dialog_family(
            crate::fontcheck::family_or_system(&self.settings.dialog_font_family).into(),
        );
        ui.set_name(m.query.as_str().into());
        ui.set_text(m.text.as_str().into());
        let cols = fxfm_ui_model::results::result_columns_json(
            self.layouts
                .get("find")
                .and_then(|l| l.get("columns"))
                .unwrap_or(&serde_json::Value::Null),
        );
        for c in &cols {
            let w = c.width as f32;
            match c.column {
                fxfm_ui_model::results::ResultColumn::Name => ui.set_name_w(w),
                fxfm_ui_model::results::ResultColumn::Folder => {
                    ui.set_folder_cw(w);
                    ui.set_folder_hidden(c.hidden);
                }
                fxfm_ui_model::results::ResultColumn::Size => {
                    ui.set_size_cw(w);
                    ui.set_size_hidden(c.hidden);
                }
                fxfm_ui_model::results::ResultColumn::Date => {
                    ui.set_date_cw(w);
                    ui.set_date_hidden(c.hidden);
                }
            }
        }
        ui.on_columns_changed(|| {
            with(|app| app.find_keep_columns());
        });
        ui.on_key(|t, c, a, s, m| {
            let m = SlintMods {
                control: c,
                alt: a,
                shift: s,
                meta: m,
            };
            with(|app| app.find_key(&t, m)).unwrap_or(false)
        });
        ui.on_edited(|| {
            with(|a| a.find_edited());
        });
        ui.on_set(|w, n| {
            with(|a| a.find_set(&w, n));
        });
        ui.on_act(|w| {
            with(|a| a.find_act(&w));
        });
        ui.on_click(|i, toggle, range| {
            with(|a| a.find_click(i, toggle, range));
        });
        ui.on_open(|i| {
            with(|a| a.find_go(i as usize));
        });
        ui.window().on_close_requested(|| {
            later(|app| app.find_finish());
            slint::CloseRequestResponse::HideWindow
        });
        let loc = self.panel_ref(self.active).location.clone();
        let w = FindWin {
            ui,
            state: search_window_state(None, SearchEvent::Clear),
            status,
            view: Vec::new(),
            sel: -1,
            marked: HashSet::new(),
            anchor: None,
            sort: saved_sort,
            under: search_under(&loc),
            archives_on: self.settings.search.archives,
            text_forced: false,
            message: None,
            seq: 0,
            timer: slint::Timer::default(),
            confirm: false,
            focus_seq: 1,
        };
        let mut info = FindInfo {
            archives: m.archives,
            case_sensitive: m.case_sensitive,
            whole_words: m.whole_words,
            utf16: m.utf16,
            regex: m.regex,
            not_containing: m.not_containing,
            sel: -1,
            sort_col: -1,
            ..Default::default()
        };
        info.scope = i32::from(m.scope == SearchScope::Folder);
        w.ui.set_info(info);
        if let Err(e) = w.ui.show() {
            self.state.search.release();
            return self.show_error(format!("Find files: {e}"));
        }
        w.ui.set_focus_seq(w.focus_seq);
        let run = !m.query.trim().is_empty() || !m.text.is_empty();
        self.find.win = Some(w);
        self.find_scopes(true);
        self.find_paint();
        if run {
            self.find_run();
        }
    }

    /// A column was resized, shown or hidden: kept in the session (`layouts.find.columns`).
    fn find_keep_columns(&mut self) {
        let Some(w) = self.find.win.as_ref() else {
            return;
        };
        let ui = &w.ui;
        let col = |id: &str, width: f32, hidden: bool| serde_json::json!({ "id": id, "width": f64::from(width).round(), "hidden": hidden });
        let columns = serde_json::json!([
            col("name", ui.get_name_w(), false),
            col("folder", ui.get_folder_cw(), ui.get_folder_hidden()),
            col("size", ui.get_size_cw(), ui.get_size_hidden()),
            col("date", ui.get_date_cw(), ui.get_date_hidden()),
        ]);
        let l = self
            .layouts
            .entry("find".into())
            .or_insert_with(|| serde_json::json!({}));
        if !l.is_object() {
            *l = serde_json::json!({});
        }
        if let Some(m) = l.as_object_mut() {
            m.insert("columns".into(), columns);
        }
        self.schedule_save();
    }

    /// The window goes: the search stops; the results and options stay for the session.
    /// Keeps the window's place and size and its sort in the session.
    pub(crate) fn find_keep_layout(&mut self) {
        let Some(w) = self.find.win.as_ref() else {
            return;
        };
        let old = self.layouts.get("find").cloned();
        let mut l = crate::app::window_geom(w.ui.window())
            .or_else(|| old.clone())
            .unwrap_or_else(|| serde_json::json!({}));
        if let Some(m) = l.as_object_mut() {
            // The columns stay as they were kept.
            if let Some(c) = old.as_ref().and_then(|o| o.get("columns")) {
                m.insert("columns".into(), c.clone());
            }
            m.insert(
                "sortBy".into(),
                w.sort.map_or(serde_json::Value::Null, |s| s.by.id().into()),
            );
            m.insert("sortDesc".into(), w.sort.is_some_and(|s| s.desc).into());
        }
        self.layouts.insert("find".into(), l);
    }

    pub(crate) fn find_finish(&mut self) {
        self.find_keep_layout();
        self.schedule_save();
        let Some(w) = self.find.win.take() else {
            return;
        };
        w.timer.stop();
        self.find.memory.query = w.ui.get_name().into();
        self.find.memory.text = w.ui.get_text().into();
        if let (Some(id), false) = (w.state.id, w.state.done) {
            self.state.search.search_cancel(id);
        }
        let label = w.label(&self.find.memory);
        self.find.last = (w.state.rows.clone(), label);
        self.state.search.release();
        let _ = w.ui.hide();
    }

    fn find_close(&mut self) {
        self.find_finish();
    }

    /// Enables the "In" choices for the index state (see the webview's `applyScopes`).
    /// Returns true when the checked choice changed.
    fn find_scopes(&mut self, initial: bool) -> bool {
        let memory_scope = self.find.memory.scope;
        let Some(w) = self.find.win.as_mut() else {
            return false;
        };
        let s = search_scopes(w.status.state);
        let mut info = w.ui.get_info();
        let was = if info.scope == 0 {
            SearchScope::Everywhere
        } else {
            SearchScope::Folder
        };
        let by_text = !w.ui.get_text().is_empty();
        info.everywhere_enabled = s.everywhere && !by_text;
        info.folder_enabled = w.under.is_some();
        let mut pick = if initial || (w.text_forced && !by_text) {
            memory_scope
        } else {
            was
        };
        w.text_forced = by_text;
        if by_text {
            pick = SearchScope::Folder;
        }
        if pick == SearchScope::Everywhere && !s.everywhere {
            pick = SearchScope::Folder;
        }
        if pick == SearchScope::Folder && w.under.is_none() && s.everywhere {
            pick = SearchScope::Everywhere;
        }
        info.scope = i32::from(pick == SearchScope::Folder);
        info.everywhere_shown = w.status.state != IndexState::Off;
        let note = if by_text {
            Some(if w.under.is_some() {
                "A text search reads the files of the current folder (Everywhere is for names)."
            } else {
                "A text search needs a folder: the active panel shows a server or the results list."
            })
        } else {
            s.note.or((w.under.is_none() && !s.everywhere).then_some(
                "The active panel's folder cannot be searched (a server or the results list).",
            ))
        };
        info.note = note.unwrap_or("").into();
        info.fda = w.status.fda_needed;
        let b = index_button(w.status.state);
        info.index_label = b.label.into();
        info.index_enabled = !b.disabled;
        info.archives_shown = w.archives_on;
        w.ui.set_info(info);
        !initial && pick != was
    }

    /// Rows, selection and the status line.
    fn find_paint(&mut self) {
        let utc = false;
        let home = self.home.clone();
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        let many = w.marked.len() > 1;
        let rows: Vec<FindRow> = w
            .view
            .iter()
            .map(|it| {
                let r = result_row(it, &home, utc);
                FindRow {
                    name: r.name.into(),
                    folder: r.folder.into(),
                    size: r.size.into(),
                    date: r.date.into(),
                    dir: it.is_dir,
                    stale: !it.mounted,
                    marked: many && w.marked.contains(&it.path),
                    path: it.path.clone().into(),
                }
            })
            .collect();
        w.ui.set_rows(ModelRc::new(VecModel::from(rows)));
        let mut info = w.ui.get_info();
        info.sel = w.sel as i32;
        info.sort_col = w.sort.map_or(-1, |s| {
            RESULT_COLUMNS.iter().position(|c| *c == s.by).unwrap_or(0) as i32
        });
        info.sort_desc = w.sort.is_some_and(|s| s.desc);
        info.feed_label = if many {
            format!("Feed {} to listbox", w.marked.len()).into()
        } else {
            "Feed to listbox".into()
        };
        info.confirm = w.confirm;
        if let Some(m) = &w.message {
            info.status = m.as_str().into();
            info.status_bad = true;
        } else {
            let name = w.ui.get_name();
            let text = w.ui.get_text();
            let searching = w.state.id.is_some() || w.state.pending || !w.state.rows.is_empty();
            let folder = info.scope == 1;
            info.status = status_text(&StatusInput {
                total: ((!name.trim().is_empty() || !text.is_empty()) && searching)
                    .then_some(w.state.total),
                shown: Some(w.state.rows.len() as u64),
                state: Some(w.status.state),
                walking: (w.state.pending || !w.state.done) && (folder || !text.is_empty()),
                entries: Some(w.status.entries),
                stale: stale_volume(Some(&w.status), utc),
            })
            .into();
            info.status_bad = false;
        }
        w.ui.set_info(info);
    }

    /// Keeps the selected row on screen.
    fn find_reveal(&mut self) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        if w.sel < 0 {
            return;
        }
        let rh = w.ui.get_row_h();
        let view_h = w.ui.get_list_h();
        let top = -w.ui.get_vy();
        let y = w.sel as f32 * rh;
        if y < top {
            w.ui.set_vy(-y);
        } else if y + rh > top + view_h {
            w.ui.set_vy(-(y + rh - view_h));
        }
    }

    /// A results event: rows re-sorted, the selection kept on its row.
    fn find_dispatch(&mut self, event: SearchEvent) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        let started = matches!(event, SearchEvent::Started { .. });
        let before_fresh = w.state.fresh;
        let before = w.state.clone();
        w.state = search_window_state(Some(w.state.clone()), event);
        if w.state == before {
            return;
        }
        if w.state.rows != before.rows {
            let keep = w.view.get(w.sel.max(0) as usize).map(|r| r.path.clone());
            w.view = sort_results(&w.state.rows, w.sort);
            if before_fresh || started {
                w.sel = if w.view.is_empty() { -1 } else { 0 };
                w.marked.clear();
                w.anchor = None;
                w.ui.set_vy(0.0);
            } else if let Some(k) = keep {
                w.sel = w
                    .view
                    .iter()
                    .position(|r| r.path == k)
                    .map_or(-1, |p| p as i64);
            }
            let paths: HashSet<&String> = w.view.iter().map(|r| &r.path).collect();
            w.marked.retain(|p| paths.contains(p));
            if w.sel >= w.view.len() as i64 {
                w.sel = w.view.len() as i64 - 1;
            }
            if w.sel < 0 && !w.view.is_empty() {
                w.sel = 0;
            }
            if w.marked.is_empty() && w.sel >= 0 {
                let r = result_click(
                    &w.view,
                    &w.marked,
                    w.anchor,
                    w.sel as usize,
                    ClickMods::default(),
                );
                w.marked = r.marked;
                w.anchor = r.anchor;
            }
        }
        self.find_paint();
    }

    pub(crate) fn find_event(&mut self, event: &str, payload: serde_json::Value) {
        if self.find.win.is_none() {
            return;
        }
        match event {
            "search://batch" => {
                if let Ok(b) = serde_json::from_value::<Batch>(payload) {
                    self.find_dispatch(SearchEvent::Batch(b));
                }
            }
            "search://status" => {
                if let Ok(s) = serde_json::from_value::<SearchStatus>(payload) {
                    self.find_set_status(s);
                }
            }
            _ => {}
        }
    }

    fn find_set_status(&mut self, s: SearchStatus) {
        if let Some(w) = self.find.win.as_mut() {
            w.status = s;
        }
        if self.find_scopes(false) {
            self.find_run();
        } else {
            self.find_paint();
        }
    }

    fn find_reload_status(&mut self) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let status = serde_json::to_value(state.search.status())
                .ok()
                .and_then(|v| serde_json::from_value::<SearchStatus>(v).ok());
            if let Some(s) = status {
                later(move |app| app.find_set_status(s));
            }
        });
    }

    /// The active panel's folder becomes "Current folder" (Alt+F7 again).
    fn find_set_location(&mut self, location: &str) {
        let next = search_under(location);
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        if next == w.under {
            return;
        }
        w.under = next;
        let folder = w.ui.get_info().scope == 1;
        if self.find_scopes(false) || folder {
            self.find_run();
        } else {
            self.find_paint();
        }
    }

    /// Starts the search for the fields now (an empty query clears the list).
    fn find_run(&mut self) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        w.timer.stop();
        w.message = None;
        let info = w.ui.get_info();
        let scope = w.scope();
        let req = search_request(&SearchRequestInput {
            query: w.ui.get_name().into(),
            text: w.ui.get_text().into(),
            case_sensitive: info.case_sensitive,
            whole_words: info.whole_words,
            utf16: info.utf16,
            regex: info.regex,
            not_containing: info.not_containing,
            scope,
            location: w.under.clone(),
            archives: info.archives_shown && info.archives,
        });
        w.seq += 1;
        let mine = w.seq;
        let req = match req {
            Some(r)
                if !(r.under.is_none()
                    && (scope == SearchScope::Folder || !info.everywhere_enabled)) =>
            {
                r
            }
            _ => {
                if let Some(id) = w.state.id {
                    self.state.search.search_cancel(id);
                }
                self.find_dispatch(SearchEvent::Clear);
                self.find_paint();
                return;
            }
        };
        self.find_dispatch(SearchEvent::Start);
        self.find_paint();
        // On this thread, as the backend expects: a start cancels the one before it, so
        // starts from several threads could arrive out of order.
        let res = serde_json::to_value(&req)
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .ok_or_else(|| "bad request".to_string())
            .and_then(|r| self.state.search.search_start(r));
        if self.find.win.as_ref().map(|w| w.seq) != Some(mine) {
            return;
        }
        match res {
            Ok(id) => self.find_dispatch(SearchEvent::Started { id }),
            Err(e) => {
                self.find_dispatch(SearchEvent::Failed);
                let msg = if e == "no index" {
                    "The index is not ready yet; Current folder searches work now.".to_string()
                } else {
                    format!("Search: {e}")
                };
                self.find_say(msg);
            }
        }
    }

    fn find_say(&mut self, msg: String) {
        if let Some(w) = self.find.win.as_mut() {
            w.message = Some(msg);
        }
        self.find_paint();
    }

    /// A field changed: the search starts after a short pause.
    pub(crate) fn find_edited(&mut self) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        self.find.memory.query = w.ui.get_name().into();
        self.find.memory.text = w.ui.get_text().into();
        let by_text = !w.ui.get_text().is_empty();
        if by_text != w.text_forced {
            self.find_scopes(false);
        }
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        w.timer.start(slint::TimerMode::SingleShot, DEBOUNCE, || {
            with(|a| a.find_run());
        });
    }

    pub(crate) fn find_set(&mut self, what: &str, n: i32) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        let mut info = w.ui.get_info();
        let on = n != 0;
        let m = &mut self.find.memory;
        match what {
            "case" => (info.case_sensitive, m.case_sensitive) = (on, on),
            "words" => (info.whole_words, m.whole_words) = (on, on),
            "utf16" => (info.utf16, m.utf16) = (on, on),
            "regex" => (info.regex, m.regex) = (on, on),
            "not" => (info.not_containing, m.not_containing) = (on, on),
            "archives" => (info.archives, m.archives) = (on, on),
            "scope" => {
                let enabled = if n == 0 {
                    info.everywhere_enabled
                } else {
                    info.folder_enabled
                };
                if enabled {
                    info.scope = n;
                    m.scope = if n == 0 {
                        SearchScope::Everywhere
                    } else {
                        SearchScope::Folder
                    };
                }
            }
            "sort" => {
                let Some(by) = RESULT_COLUMNS.get(n.max(0) as usize).copied() else {
                    return;
                };
                w.sort = next_result_sort(w.sort, by);
                let keep = w.view.get(w.sel.max(0) as usize).map(|r| r.path.clone());
                w.view = sort_results(&w.state.rows, w.sort);
                w.sel = keep
                    .and_then(|k| w.view.iter().position(|r| r.path == k))
                    .map_or(w.sel, |p| p as i64);
                w.anchor = None;
                self.find_paint();
                self.find_reveal();
                return;
            }
            _ => return,
        }
        w.ui.set_info(info);
        let text = !w.ui.get_text().is_empty();
        let rerun = match what {
            "case" | "words" | "utf16" | "regex" | "not" => text,
            _ => true,
        };
        // Keep the typing in the Name field.
        w.focus_seq += 1;
        w.ui.set_focus_seq(w.focus_seq);
        if rerun {
            self.find_run();
        } else {
            self.find_paint();
        }
    }

    pub(crate) fn find_act(&mut self, what: &str) {
        match what {
            "close" => self.find_close(),
            "feed" => self.find_feed(false),
            "privacy" => {
                if let Err(e) = api::open_fda_settings() {
                    self.find_say(e);
                }
            }
            "index" => {
                let Some(w) = self.find.win.as_mut() else {
                    return;
                };
                match index_button(w.status.state).action {
                    Some(IndexAction::Build) => {
                        if let Err(e) = fxfm_backend::search::commands::search_build(&self.state) {
                            return self.find_say(format!("Cannot build the index: {e}"));
                        }
                        self.settings.search.index = Some(true);
                        if let Some(w) = self.find.win.as_mut() {
                            w.message = None;
                        }
                        self.find_reload_status();
                    }
                    Some(IndexAction::Rebuild) => {
                        w.confirm = true;
                        self.find_paint();
                    }
                    None => {}
                }
            }
            "rebuild" | "no-rebuild" => {
                if let Some(w) = self.find.win.as_mut() {
                    w.confirm = false;
                    w.message = None;
                }
                if what == "rebuild" {
                    self.state.search.rebuild(None);
                    self.find_reload_status();
                }
                self.find_paint();
            }
            _ => {}
        }
    }

    pub(crate) fn find_click(&mut self, i: i32, toggle: bool, range: bool) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        if i < 0 || i as usize >= w.view.len() {
            return;
        }
        let r = result_click(
            &w.view,
            &w.marked,
            w.anchor,
            i as usize,
            ClickMods { toggle, range },
        );
        w.marked = r.marked;
        w.anchor = r.anchor;
        w.sel = i as i64;
        self.find_paint();
    }

    /// Up/Down/PgUp/PgDn; Shift extends the selection from the anchor.
    fn find_move(&mut self, key: MoveKey, extend: bool) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        let page = ((w.ui.get_list_h() / w.ui.get_row_h()).floor() as usize).max(2) - 1;
        let i = move_index(w.sel, key, w.view.len(), page);
        if i < 0 {
            return;
        }
        let r = result_click(
            &w.view,
            &w.marked,
            w.anchor,
            i as usize,
            ClickMods {
                toggle: false,
                range: extend,
            },
        );
        w.marked = r.marked;
        w.anchor = r.anchor;
        w.sel = i;
        self.find_paint();
        self.find_reveal();
    }

    pub(crate) fn find_key(&mut self, text: &str, m: SlintMods) -> bool {
        let physical = crate::physical::take_code();
        let Some(e) = keys::key_event(text, m, physical) else {
            return false;
        };
        let Some(combo) = combo_from_event(&e, self.mods, crate::physical::fn_held()) else {
            return false;
        };
        let confirm = self.find.win.as_ref().is_some_and(|w| w.confirm);
        match combo.as_str() {
            "Escape" if confirm => self.find_act("no-rebuild"),
            "Enter" | "NumpadEnter" if confirm => self.find_act("rebuild"),
            "Escape" | "Ctrl+W" => self.find_close(),
            "Ctrl+Enter" | "Ctrl+NumpadEnter" => self.find_feed(false),
            "Enter" | "NumpadEnter" => {
                let sel = self.find.win.as_ref().map_or(-1, |w| w.sel);
                if sel >= 0 {
                    self.find_go(sel as usize);
                }
            }
            "F3" => self.find_view(),
            "Up" | "Shift+Up" => self.find_move(MoveKey::Up, combo.starts_with("Shift")),
            "Down" | "Shift+Down" => self.find_move(MoveKey::Down, combo.starts_with("Shift")),
            "PageUp" | "Shift+PageUp" => {
                self.find_move(MoveKey::PageUp, combo.starts_with("Shift"))
            }
            "PageDown" | "Shift+PageDown" => {
                self.find_move(MoveKey::PageDown, combo.starts_with("Shift"))
            }
            _ => return false,
        }
        true
    }

    /// Enter: the result must still exist; then the active panel opens its folder at it.
    pub(crate) fn find_go(&mut self, i: usize) {
        let Some(w) = self.find.win.as_ref() else {
            return;
        };
        let Some(it) = w.view.get(i).cloned() else {
            return;
        };
        if !it.mounted {
            let name = volume_name(&it.path, volume_of(&it.path, &w.status.volumes));
            return self.find_say(format!("Volume {name} is not mounted."));
        }
        let target = go_target(&it);
        let state = self.state.clone();
        std::thread::spawn(move || {
            let listed = api::list_dir(&state, &target.folder, true);
            let (list_ok, found, error) = match &listed {
                Ok(l) => (true, l.iter().any(|e| e.name == target.name), None),
                Err(e) => {
                    let s = e.to_string();
                    let gone = s.contains("notFound") || s.contains("notADirectory");
                    (false, false, (!gone).then_some(s))
                }
            };
            let status = (!found).then(|| {
                serde_json::to_value(state.search.status())
                    .ok()
                    .and_then(|v| serde_json::from_value::<SearchStatus>(v).ok())
            });
            later(move |app| {
                if app.find.win.is_none() {
                    return;
                }
                if let Some(e) = error {
                    return app.find_say(format!("Cannot read {}: {e}", target.folder));
                }
                let mut mounted_now = true;
                if let Some(s) = status {
                    let Some(s) = s else {
                        return app.find_say(format!("Cannot check the volume of {}.", it.name));
                    };
                    mounted_now = volume_mounted(&it.path, &s.volumes);
                    if let Some(w) = app.find.win.as_mut() {
                        w.status = s;
                    }
                }
                match missing_action(list_ok, found, mounted_now) {
                    MissingAction::Forget => {
                        app.state.search.forget(&it.path);
                        app.find_dispatch(SearchEvent::Remove {
                            path: it.path.clone(),
                        });
                        app.find_say(format!("{} no longer exists.", it.name));
                    }
                    MissingAction::Mount => {
                        let vols = app
                            .find
                            .win
                            .as_ref()
                            .map(|w| w.status.volumes.clone())
                            .unwrap_or_default();
                        let name = volume_name(&it.path, volume_of(&it.path, &vols));
                        app.find_say(format!("Volume {name} is not mounted."));
                    }
                    MissingAction::Go => {
                        let a = app.active;
                        app.go(a, &target.folder, Some(target.name.clone()));
                        app.find_close();
                        app.focus_window();
                    }
                }
            });
        });
    }

    /// F3: view or play the result like F3 in a panel; the window stays open.
    fn find_view(&mut self) {
        let Some(w) = self.find.win.as_mut() else {
            return;
        };
        let Some(it) = w.view.get(w.sel.max(0) as usize).cloned() else {
            return;
        };
        if it.is_dir {
            return;
        }
        if !it.mounted {
            let name = volume_name(&it.path, volume_of(&it.path, &w.status.volumes));
            return self.find_say(format!("Volume {name} is not mounted."));
        }
        w.message = None;
        self.find_paint();
        let name = last_component(&it.path);
        if is_audio_name(&name) {
            self.play(it.path.clone(), name);
        } else {
            self.open_viewer(it.path.clone());
        }
    }

    /// Feed to listbox: the selected rows (else all; `all`: every row) go to the active panel.
    fn find_feed(&mut self, all: bool) {
        let Some(w) = self.find.win.as_ref() else {
            return;
        };
        let items = if all {
            w.view.clone()
        } else {
            feed_items(&w.view, &w.marked)
        };
        if items.is_empty() {
            return;
        }
        let label = w.label(&self.find.memory);
        self.feed_results(items, label);
        self.find_close();
        self.focus_window();
    }

    /// Shows `items` as the active panel's results list.
    fn feed_results(&mut self, items: Vec<Item>, query: String) {
        let a = self.active;
        let back = self.results_back(a).unwrap_or_else(|| {
            let p = self.panel_ref(a);
            HistoryItem {
                location: p.location.clone(),
                cursor_name: p.cursor_entry().map(|e| e.entry.name.clone()),
            }
        });
        let entries = result_entries(&items, &self.home);
        self.show_results(
            a,
            Results {
                entries,
                query,
                title: None,
                back,
                branch: false,
            },
        );
    }

    /// Commands → Feed search results to listbox: the open window's rows, else the last
    /// closed window's, else the window itself.
    pub(crate) fn feed_listbox(&mut self) {
        if self.find.win.is_some() {
            return self.find_feed(true);
        }
        let (items, query) = self.find.last.clone();
        if items.is_empty() {
            self.open_search();
        } else {
            self.feed_results(items, query);
        }
    }
}
