//! Synchronize dirs (phase 8), as the webview's `ui/syncwin.js` and `ui/sync.js`: its own
//! window compares the two panels' folders (`fxfm_backend::dirsync`), proposes a direction per
//! row from the mode, lets the user change rows, and after a confirmation runs the copies and
//! Trash moves as normal jobs in the main window ("File exists" answered Overwrite all), then
//! compares again.

use crate::app::{later, with, App};
use crate::keys::{self, SlintMods};
use crate::{SyncInfo, SyncRow, SyncWindow};
use fxfm_backend::jobs::JobRequest;
use fxfm_core::sync::{Item, Row, State};
use fxfm_ui_model::archives::display_location;
use fxfm_ui_model::dialogs::job_succeeded;
use fxfm_ui_model::format::group_thousands;
use fxfm_ui_model::keys::combo_from_event;
use fxfm_ui_model::listing::{format_date, local_utc_offset};
use fxfm_ui_model::location::{home_display, is_search_location};
use fxfm_ui_model::sync::{
    sync_action_allowed, sync_counts, sync_mode_action, sync_plan, sync_show_kind, sync_sort,
    sync_symbol, SyncAction, SyncColumn, SyncJob, SyncMode, SyncShowKind, SYNC_COLUMNS, SYNC_MODES,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::BTreeSet;

/// The window's options, kept with the session (`layouts.sync`).
#[derive(Clone, Debug)]
pub struct SyncOpts {
    mode: SyncMode,
    subdirs: bool,
    by_content: bool,
    ignore_dates: bool,
    show: [bool; 4],
    sort: Option<SyncColumn>,
    desc: bool,
}

impl Default for SyncOpts {
    fn default() -> Self {
        SyncOpts {
            mode: SyncMode::TwoWay,
            subdirs: true,
            by_content: false,
            ignore_dates: false,
            // →, ←, ≠, = (equal rows hidden, as the webview's first start).
            show: [true, true, true, false],
            sort: None,
            desc: false,
        }
    }
}

#[derive(Default)]
pub struct SyncHost {
    pub(crate) win: Option<SyncWin>,
    opts: SyncOpts,
    /// The options were read from the saved layout.
    loaded: bool,
}

pub struct SyncWin {
    ui: SyncWindow,
    left: String,
    right: String,
    rows: Vec<Row>,
    actions: Vec<SyncAction>,
    /// Indexes into `rows` as shown (filtered, sorted); `sel` indexes this.
    shown: Vec<usize>,
    sel: usize,
    picked: BTreeSet<usize>,
    anchor: usize,
    busy: bool,
    /// The synchronize job running now, and whether Stop was pressed while the jobs ran.
    job: Option<u64>,
    stopping: bool,
    /// A comparison ran (Press Compare. before).
    compared: bool,
    status: String,
    status_bad: bool,
    confirm: Vec<String>,
    danger: bool,
    /// Incremented per comparison: an old one's answer is ignored.
    seq: u64,
    /// Put before the summary after the next comparison ("Stopped after 1 of 2 job(s).").
    after_note: Option<String>,
    /// The directions the shown Synchronize question was written for: anything else asks again.
    asked: Vec<SyncAction>,
}

fn size_text(i: &Option<Item>) -> String {
    match i {
        None => String::new(),
        Some(i) if i.is_dir => "<DIR>".into(),
        Some(i) => group_thousands(i.size as i64),
    }
}

fn date_text(i: &Option<Item>) -> String {
    i.as_ref()
        .map(|i| format_date(i.mtime, local_utc_offset(i.mtime)))
        .unwrap_or_default()
}

fn action_index(a: SyncAction) -> i32 {
    match a {
        SyncAction::Right => 0,
        SyncAction::Left => 1,
        SyncAction::DelRight => 2,
        SyncAction::DelLeft => 3,
        SyncAction::None => 4,
    }
}

fn kind_index(k: SyncShowKind) -> usize {
    match k {
        SyncShowKind::Right => 0,
        SyncShowKind::Left => 1,
        SyncShowKind::Diff => 2,
        SyncShowKind::Equal => 3,
    }
}

impl SyncWin {
    fn summary(&self) -> String {
        let c = sync_counts(&self.rows, &self.actions);
        let mut parts = vec![
            format!(
                "→ {} item(s), {} bytes",
                c.right,
                group_thousands(c.right_bytes as i64)
            ),
            format!(
                "← {} item(s), {} bytes",
                c.left,
                group_thousands(c.left_bytes as i64)
            ),
        ];
        if c.del_right > 0 || c.del_left > 0 {
            parts.push(format!(
                "to the Trash: {} left, {} right",
                c.del_left, c.del_right
            ));
        }
        let not = self
            .rows
            .iter()
            .zip(&self.actions)
            .filter(|(r, a)| r.state != State::Equal && **a == SyncAction::None)
            .count();
        parts.push(format!("not copied: {not}"));
        parts.join(" · ")
    }

    fn set_status(&mut self, text: String, bad: bool) {
        self.status = text;
        self.status_bad = bad;
    }

    /// The picked rows, else the cursor row.
    fn targets(&self) -> Vec<usize> {
        if self.picked.is_empty() {
            self.shown.get(self.sel).copied().into_iter().collect()
        } else {
            self.picked.iter().copied().collect()
        }
    }
}

impl App {
    /// Commands → Synchronize dirs: the window for the left and right panel's folders.
    pub(crate) fn sync_dirs(&mut self) {
        let left = self.panel_ref(0).location.clone();
        let right = self.panel_ref(1).location.clone();
        if [&left, &right]
            .iter()
            .any(|l| l.is_empty() || is_search_location(l))
        {
            return self.show_message("Synchronize dirs needs a folder in both panels".into());
        }
        if left == right {
            return self.show_message("Both panels show the same folder".into());
        }
        if let Some(w) = self.sync.win.as_mut() {
            w.left = left;
            w.right = right;
            // A running comparison is replaced (the backend stops it; its answer is ignored).
            w.busy = false;
            use slint::winit_030::WinitWindowAccessor;
            w.ui.window().with_winit_window(|w| w.focus_window());
            return self.sync_compare();
        }
        let ui = match SyncWindow::new() {
            Ok(ui) => ui,
            Err(e) => return self.show_error(format!("Synchronize dirs: {e}")),
        };
        crate::physical::hook(ui.window());
        self.sync_load_layout();
        crate::app::apply_window_geom(ui.window(), self.layouts.get("sync"));
        ui.set_chrome_font(self.settings.dialog_font_px());
        ui.set_dialog_family(
            crate::fontcheck::family_or_system(&self.settings.dialog_font_family).into(),
        );
        let modes: Vec<SharedString> = SYNC_MODES.iter().map(|(_, l)| (*l).into()).collect();
        ui.set_modes(ModelRc::new(VecModel::from(modes)));
        ui.on_key(|t, c, a, s, m| {
            let m = SlintMods {
                control: c,
                alt: a,
                shift: s,
                meta: m,
            };
            with(|app| app.sync_key(&t, m)).unwrap_or(false)
        });
        ui.on_set(|w, n| {
            with(|a| a.sync_set(&w, n));
        });
        ui.on_act(|w| {
            with(|a| a.sync_act(&w));
        });
        ui.on_click(|k, toggle, range| {
            with(|a| a.sync_click(k.max(0) as usize, toggle, range));
        });
        ui.on_cycle(|k| {
            with(|a| a.sync_cycle(k.max(0) as usize));
        });
        ui.window().on_close_requested(|| {
            later(|app| app.sync_close());
            slint::CloseRequestResponse::HideWindow
        });
        let w = SyncWin {
            job: None,
            stopping: false,
            ui,
            left,
            right,
            rows: Vec::new(),
            actions: Vec::new(),
            shown: Vec::new(),
            sel: 0,
            picked: BTreeSet::new(),
            anchor: 0,
            busy: false,
            compared: false,
            status: String::new(),
            status_bad: false,
            confirm: Vec::new(),
            danger: false,
            seq: 0,
            after_note: None,
            asked: Vec::new(),
        };
        if let Err(e) = w.ui.show() {
            return self.show_error(format!("Synchronize dirs: {e}"));
        }
        self.sync.win = Some(w);
        self.sync_compare();
    }

    /// The saved options, once per run.
    fn sync_load_layout(&mut self) {
        if std::mem::replace(&mut self.sync.loaded, true) {
            return;
        }
        let Some(l) = self.layouts.get("sync") else {
            return;
        };
        let o = &mut self.sync.opts;
        let flag = |k: &str, d: bool| l.get(k).and_then(serde_json::Value::as_bool).unwrap_or(d);
        if let Some(m) = l.get("mode").and_then(serde_json::Value::as_str) {
            o.mode = SyncMode::from_id(m);
        }
        o.subdirs = flag("subdirs", o.subdirs);
        o.by_content = flag("byContent", o.by_content);
        o.ignore_dates = flag("ignoreDates", o.ignore_dates);
        if let Some(show) = l.get("show").and_then(serde_json::Value::as_array) {
            for (k, v) in show.iter().take(4).enumerate() {
                o.show[k] = v.as_bool().unwrap_or(o.show[k]);
            }
        }
        o.sort = l
            .get("sortCol")
            .and_then(serde_json::Value::as_u64)
            .and_then(|k| SYNC_COLUMNS.get(k as usize).copied());
        o.desc = flag("sortDesc", false);
    }

    /// Keeps the window's place and size and the options in the session.
    pub(crate) fn sync_keep_layout(&mut self) {
        let Some(w) = self.sync.win.as_ref() else {
            return;
        };
        let o = &self.sync.opts;
        let mut l = crate::app::window_geom(w.ui.window())
            .or_else(|| self.layouts.get("sync").cloned())
            .unwrap_or_else(|| serde_json::json!({}));
        if let Some(m) = l.as_object_mut() {
            m.insert("mode".into(), o.mode.id().into());
            m.insert("subdirs".into(), o.subdirs.into());
            m.insert("byContent".into(), o.by_content.into());
            m.insert("ignoreDates".into(), o.ignore_dates.into());
            m.insert("show".into(), serde_json::json!(o.show));
            m.insert(
                "sortCol".into(),
                o.sort
                    .and_then(|c| SYNC_COLUMNS.iter().position(|x| *x == c))
                    .map_or(serde_json::Value::Null, |k| k.into()),
            );
            m.insert("sortDesc".into(), o.desc.into());
        }
        self.layouts.insert("sync".into(), l);
    }

    fn sync_close(&mut self) {
        self.sync_keep_layout();
        self.schedule_save();
        if let Some(w) = self.sync.win.take() {
            if w.busy {
                fxfm_backend::dirsync::sync_cancel();
            }
            let _ = w.ui.hide();
        }
    }

    /// Filters and sorts the rows, then puts everything on screen.
    fn sync_render(&mut self) {
        let opts = self.sync.opts.clone();
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        let visible: Vec<usize> = (0..w.rows.len())
            .filter(|&i| opts.show[kind_index(sync_show_kind(&w.rows[i], w.actions[i]))])
            .collect();
        w.shown = sync_sort(&w.rows, &w.actions, &visible, opts.sort, opts.desc);
        let seen: BTreeSet<usize> = w.shown.iter().copied().collect();
        w.picked.retain(|i| seen.contains(i));
        w.sel = w.sel.min(w.shown.len().saturating_sub(1));
        w.anchor = w.anchor.min(w.shown.len().saturating_sub(1));
        if w.actions != w.asked {
            w.confirm.clear();
        }
        self.sync_paint();
    }

    fn sync_paint(&mut self) {
        let opts = self.sync.opts.clone();
        let archives = &self.archives;
        let home = self.home.clone();
        let font = self.settings.dialog_font_px();
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        // The end of a long path matters most (the webview cuts it on the left too).
        let width = w.ui.window().size().width as f32 / w.ui.window().scale_factor();
        let fits = (((width - 100.0) / 2.0) / (font * 0.62)).max(10.0) as usize;
        let side = |loc: &str| {
            let t = home_display(&display_location(loc, archives, None), &home);
            let n = t.chars().count();
            if n <= fits {
                t
            } else {
                format!("…{}", t.chars().skip(n - fits + 1).collect::<String>())
            }
        };
        let rows: Vec<SyncRow> = w
            .shown
            .iter()
            .map(|&i| {
                let r = &w.rows[i];
                let a = w.actions[i];
                SyncRow {
                    lname: if r.left.is_some() {
                        r.rel.as_str().into()
                    } else {
                        "".into()
                    },
                    lsize: size_text(&r.left).into(),
                    ldate: date_text(&r.left).into(),
                    sym: sync_symbol(a, r.state).into(),
                    act: action_index(a),
                    rdate: date_text(&r.right).into(),
                    rsize: size_text(&r.right).into(),
                    rname: if r.right.is_some() {
                        r.rel.as_str().into()
                    } else {
                        "".into()
                    },
                    equal: r.state == State::Equal,
                    bad: matches!(r.state, State::TypeMismatch | State::NameClash)
                        || (r.state == State::Differs && a == SyncAction::None),
                    picked: w.picked.contains(&i),
                    tip: r.rel.as_str().into(),
                }
            })
            .collect();
        w.ui.set_rows(ModelRc::new(VecModel::from(rows)));
        let empty = if w.rows.is_empty() {
            if w.busy {
                "Comparing…"
            } else if w.compared {
                ""
            } else {
                "Press Compare."
            }
        } else if w.shown.is_empty() {
            "Nothing to show (see Show)."
        } else {
            ""
        };
        if !w.rows.is_empty() && !w.busy && !w.status_bad && w.confirm.is_empty() {
            w.status = w.summary();
        }
        let confirm: Vec<SharedString> = w.confirm.iter().map(|l| l.as_str().into()).collect();
        w.ui.set_info(SyncInfo {
            left: side(&w.left).into(),
            right: side(&w.right).into(),
            mode: SYNC_MODES
                .iter()
                .position(|(m, _)| *m == opts.mode)
                .unwrap_or(0) as i32,
            subdirs: opts.subdirs,
            by_content: opts.by_content,
            ignore_dates: opts.ignore_dates,
            show_right: opts.show[0],
            show_left: opts.show[1],
            show_diff: opts.show[2],
            show_equal: opts.show[3],
            sel: if w.shown.is_empty() { -1 } else { w.sel as i32 },
            sort_col: opts
                .sort
                .and_then(|c| SYNC_COLUMNS.iter().position(|x| *x == c))
                .map_or(-1, |p| p as i32),
            sort_desc: opts.desc,
            empty: empty.into(),
            status: w.status.as_str().into(),
            status_bad: w.status_bad,
            busy: w.busy,
            can_sync: !w.busy && !w.rows.is_empty(),
            confirm: ModelRc::new(VecModel::from(confirm)),
            danger: w.danger,
        });
    }

    fn sync_reveal(&mut self) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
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

    /// Compare (or Stop while one runs).
    fn sync_compare(&mut self) {
        let opts = self.sync.opts.clone();
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if w.busy {
            // While the jobs run, Stop ends the current one and starts no more.
            // (No job id yet while a server connection is asked for: none starts after it.)
            w.stopping = true;
            if let Some(id) = w.job {
                self.cancel_job(id);
            } else {
                fxfm_backend::dirsync::sync_cancel();
            }
            return;
        }
        w.busy = true;
        w.seq += 1;
        let mine = w.seq;
        w.rows.clear();
        w.actions.clear();
        w.picked.clear();
        w.confirm.clear();
        w.set_status("Comparing…".into(), false);
        let (left, right) = (w.left.clone(), w.right.clone());
        self.sync_render();
        let state = self.state.clone();
        std::thread::spawn(move || {
            let got = fxfm_backend::dirsync::sync_compare(
                &state,
                left,
                right,
                opts.subdirs,
                opts.ignore_dates,
                opts.by_content,
            );
            later(move |app| {
                let mode = app.sync.opts.mode;
                let Some(w) = app.sync.win.as_mut() else {
                    return;
                };
                if w.seq != mine {
                    return;
                }
                w.busy = false;
                w.compared = true;
                match got {
                    Ok(rows) => {
                        w.actions = rows.iter().map(|r| sync_mode_action(mode, r)).collect();
                        w.rows = rows;
                        w.sel = 0;
                        w.status_bad = false;
                        w.ui.set_vy(0.0);
                        if let Some(note) = w.after_note.take() {
                            let s = format!("{note} {}", w.summary());
                            w.set_status(s, true);
                        }
                    }
                    Err(e) => {
                        let stopped = e == "cancelled";
                        w.set_status(
                            if stopped {
                                "Stopped.".into()
                            } else {
                                format!("Cannot compare: {e}")
                            },
                            !stopped,
                        );
                    }
                }
                app.sync_render();
            });
        });
    }

    fn sync_apply_mode(&mut self, only_picked: bool) {
        let mode = self.sync.opts.mode;
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if only_picked && !w.picked.is_empty() {
            for &i in &w.picked {
                w.actions[i] = sync_mode_action(mode, &w.rows[i]);
            }
        } else {
            w.actions = w.rows.iter().map(|r| sync_mode_action(mode, r)).collect();
        }
        w.status_bad = false;
        self.sync_render();
    }

    pub(crate) fn sync_set(&mut self, what: &str, n: i32) {
        let on = n != 0;
        let o = &mut self.sync.opts;
        match what {
            "mode" => {
                o.mode = SYNC_MODES
                    .get(n.max(0) as usize)
                    .map_or(SyncMode::TwoWay, |m| m.0);
                return self.sync_apply_mode(false);
            }
            // The compare options apply at the next Compare, as in the webview.
            "subdirs" => o.subdirs = on,
            "content" => o.by_content = on,
            "dates" => o.ignore_dates = on,
            "right" => o.show[0] = on,
            "left" => o.show[1] = on,
            "diff" => o.show[2] = on,
            "equal" => o.show[3] = on,
            "sort" => {
                let Some(col) = SYNC_COLUMNS.get(n.max(0) as usize).copied() else {
                    return;
                };
                if o.sort != Some(col) {
                    (o.sort, o.desc) = (Some(col), false);
                } else if !o.desc {
                    o.desc = true;
                } else {
                    (o.sort, o.desc) = (None, false);
                }
                let keep = self
                    .sync
                    .win
                    .as_ref()
                    .and_then(|w| w.shown.get(w.sel).copied());
                self.sync_render();
                if let Some(w) = self.sync.win.as_mut() {
                    if let Some(k) = keep.and_then(|i| w.shown.iter().position(|&x| x == i)) {
                        w.sel = k;
                    }
                }
                self.sync_paint();
                return self.sync_reveal();
            }
            _ => return,
        }
        self.sync_render();
    }

    pub(crate) fn sync_act(&mut self, what: &str) {
        match what {
            "compare" => self.sync_compare(),
            "sync" => self.sync_ask(),
            "reset" => self.sync_apply_mode(true),
            "skip" => {
                if let Some(w) = self.sync.win.as_mut() {
                    if w.picked.is_empty() {
                        w.actions.iter_mut().for_each(|a| *a = SyncAction::None);
                    } else {
                        for &i in &w.picked {
                            w.actions[i] = SyncAction::None;
                        }
                    }
                    w.status_bad = false;
                }
                self.sync_render();
            }
            "close" => self.sync_close(),
            "yes" => self.sync_run(),
            "no" => {
                if let Some(w) = self.sync.win.as_mut() {
                    w.confirm.clear();
                }
                self.sync_paint();
            }
            _ => {}
        }
    }

    pub(crate) fn sync_click(&mut self, k: usize, toggle: bool, range: bool) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if k >= w.shown.len() {
            return;
        }
        if range {
            let anchor = w.anchor.min(w.shown.len() - 1);
            let (a, b) = if anchor <= k {
                (anchor, k)
            } else {
                (k, anchor)
            };
            w.picked = w.shown[a..=b].iter().copied().collect();
        } else if toggle {
            let i = w.shown[k];
            if !w.picked.remove(&i) {
                w.picked.insert(i);
            }
            w.anchor = k;
        } else {
            w.picked.clear();
            w.anchor = k;
        }
        w.sel = k;
        self.sync_paint();
    }

    /// A click on a row's symbol: its next allowed direction.
    pub(crate) fn sync_cycle(&mut self, k: usize) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        let Some(&i) = w.shown.get(k) else {
            return;
        };
        const ORDER: [SyncAction; 5] = [
            SyncAction::Right,
            SyncAction::Left,
            SyncAction::DelRight,
            SyncAction::DelLeft,
            SyncAction::None,
        ];
        let mut a = w.actions[i];
        for _ in 0..ORDER.len() {
            let at = ORDER.iter().position(|x| *x == a).unwrap_or(4);
            a = ORDER[(at + 1) % ORDER.len()];
            if sync_action_allowed(&w.rows[i], a) {
                break;
            }
        }
        w.actions[i] = a;
        w.sel = k;
        w.status_bad = false;
        if w.actions != w.asked {
            w.confirm.clear();
        }
        self.sync_paint();
    }

    /// → ← Shift+→ Shift+← Space: the picked rows (or the cursor row) get that direction.
    fn sync_set_action(&mut self, a: SyncAction) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        for i in w.targets() {
            if sync_action_allowed(&w.rows[i], a) {
                w.actions[i] = a;
            }
        }
        w.status_bad = false;
        if w.actions != w.asked {
            w.confirm.clear();
        }
        self.sync_paint();
    }

    fn sync_move(&mut self, to: i64, extend: bool) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if w.shown.is_empty() {
            return;
        }
        let k = to.clamp(0, w.shown.len() as i64 - 1) as usize;
        if extend {
            if w.picked.is_empty() {
                w.anchor = w.sel;
            }
            let anchor = w.anchor.min(w.shown.len() - 1);
            let (a, b) = if anchor <= k {
                (anchor, k)
            } else {
                (k, anchor)
            };
            w.picked = w.shown[a..=b].iter().copied().collect();
        }
        w.sel = k;
        self.sync_paint();
        self.sync_reveal();
    }

    pub(crate) fn sync_key(&mut self, text: &str, m: SlintMods) -> bool {
        let physical = crate::physical::take_code();
        let Some(e) = keys::key_event(text, m, physical) else {
            return false;
        };
        let Some(combo) = combo_from_event(&e, self.mods, crate::physical::fn_held()) else {
            return false;
        };
        let Some(w) = self.sync.win.as_ref() else {
            return false;
        };
        let confirm = !w.confirm.is_empty();
        let sel = w.sel as i64;
        let page = ((w.ui.get_list_h() / w.ui.get_row_h()).floor() as i64 - 1).max(1);
        let last = w.shown.len() as i64 - 1;
        let shift = combo.starts_with("Shift+");
        let key = combo.trim_start_matches("Shift+");
        match (combo.as_str(), key) {
            ("Escape", _) if confirm => self.sync_act("no"),
            ("Enter" | "NumpadEnter", _) if confirm => self.sync_act("yes"),
            // The question is answered first: other keys would change what it says.
            _ if confirm => {}
            ("Escape" | "Ctrl+W", _) => self.sync_close(),
            ("Enter" | "NumpadEnter", _) => self.sync_compare(),
            (_, "Up") => self.sync_move(sel - 1, shift),
            (_, "Down") => self.sync_move(sel + 1, shift),
            (_, "PageUp") => self.sync_move(sel - page, shift),
            (_, "PageDown") => self.sync_move(sel + page, shift),
            (_, "Home") => self.sync_move(0, shift),
            (_, "End") => self.sync_move(last, shift),
            ("Right", _) => self.sync_set_action(SyncAction::Right),
            ("Left", _) => self.sync_set_action(SyncAction::Left),
            ("Shift+Right", _) => self.sync_set_action(SyncAction::DelRight),
            ("Shift+Left", _) => self.sync_set_action(SyncAction::DelLeft),
            ("Space", _) => self.sync_set_action(SyncAction::None),
            _ => return false,
        }
        true
    }

    /// Synchronize: says what will happen and waits for the answer (in the window).
    fn sync_ask(&mut self) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if w.busy || w.rows.is_empty() {
            return;
        }
        w.asked = w.actions.clone();
        let c = sync_counts(&w.rows, &w.actions);
        if c.right == 0 && c.left == 0 && c.del_right == 0 && c.del_left == 0 {
            w.set_status("Nothing is set to copy or delete.".into(), true);
            return self.sync_paint();
        }
        let mut text = Vec::new();
        if c.right > 0 {
            text.push(format!(
                "Copy {} item(s) to the right ({} bytes).",
                c.right,
                group_thousands(c.right_bytes as i64)
            ));
        }
        if c.left > 0 {
            text.push(format!(
                "Copy {} item(s) to the left ({} bytes).",
                c.left,
                group_thousands(c.left_bytes as i64)
            ));
        }
        if c.del_right > 0 {
            text.push(format!(
                "Move {} item(s) on the right to the Trash.",
                c.del_right
            ));
        }
        if c.del_left > 0 {
            text.push(format!(
                "Move {} item(s) on the left to the Trash.",
                c.del_left
            ));
        }
        let deletes = c.del_right > 0 || c.del_left > 0;
        if deletes {
            text.push("On a server, a network share or inside an archive deleting is permanent (there is no Trash).".into());
        }
        if c.right > 0 || c.left > 0 {
            text.push("Existing files in the chosen direction are overwritten.".into());
        }
        w.confirm = text;
        w.danger = deletes;
        self.sync_paint();
    }

    /// Runs the plan's jobs one after another in the main window, then compares again.
    fn sync_run(&mut self) {
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        if w.confirm.is_empty() || w.busy {
            return;
        }
        w.confirm.clear();
        if w.actions != w.asked {
            // Something changed after the question: ask again with the new counts.
            return self.sync_ask();
        }
        let jobs: Vec<JobRequest> = sync_plan(&w.rows, &w.actions)
            .into_iter()
            .map(|j| match j {
                SyncJob::Copy { sources, dest, cwd } => JobRequest::Copy { sources, dest, cwd },
                SyncJob::Delete { paths, to_trash } => JobRequest::Delete { paths, to_trash },
            })
            .collect();
        w.busy = true;
        w.stopping = false;
        w.set_status("Synchronizing in the main window…".into(), false);
        self.sync_paint();
        self.focus_window();
        let n = jobs.len();
        self.sync_next_job(jobs, 0, n);
    }

    fn sync_next_job(&mut self, mut jobs: Vec<JobRequest>, ok: usize, n: usize) {
        let stopping = self.sync.win.as_ref().is_some_and(|w| w.stopping);
        if jobs.is_empty() || stopping {
            return self.sync_jobs_done(ok, n);
        }
        let req = jobs.remove(0);
        let before = self.ops.order.last().copied();
        self.run_job_overwrite(req, move |app, done| {
            if let Some(w) = app.sync.win.as_mut() {
                w.job = None;
            }
            if job_succeeded(done) {
                app.sync_next_job(jobs, ok + 1, n);
            } else {
                app.sync_jobs_done(ok, n);
            }
        });
        // None while a server connection is asked for first.
        let started = self
            .ops
            .order
            .last()
            .copied()
            .filter(|id| Some(*id) != before);
        if let Some(w) = self.sync.win.as_mut() {
            w.job = started;
        }
    }

    fn sync_jobs_done(&mut self, ok: usize, n: usize) {
        self.refresh_all();
        let Some(w) = self.sync.win.as_mut() else {
            return;
        };
        w.busy = false;
        w.job = None;
        w.stopping = false;
        w.after_note = (ok < n).then(|| format!("Stopped after {ok} of {n} job(s)."));
        use slint::winit_030::WinitWindowAccessor;
        w.ui.window().with_winit_window(|w| w.focus_window());
        self.sync_compare();
    }
}
