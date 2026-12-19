//! Smaller windows of phase 8, as the webview's `ui/dialogs.js`:
//! - Help -> Statistics: memory and CPU of fxfm's processes (every second), the search index
//!   and the operations. Escape, Enter or OK closes it.
//! - Background operations: the running jobs and the queue; Show brings a job's progress
//!   window back, Cancel operation stops it, Remove / Up / Down edit the queue.
//! - Change attributes: the rwx boxes and the octal value, for local files and servers.

use crate::app::{later, App};
use crate::dialog::{Btn, Spec, Table};
use crate::keys::SlintMods;
use crate::{ChmodInfo, OpRow, OpsInfo};
use fxfm_backend::stats::{app_stats, Stats};
use fxfm_ui_model::format::{format_bytes, group_thousands};
use fxfm_ui_model::layout::{operation_row, Operation};
use fxfm_ui_model::layout::{stats_rows, ProcStat, StatsSample};
use fxfm_ui_model::location::parse_remote;
use fxfm_ui_model::operations::{operation_paths, operation_sources};
use fxfm_ui_model::remote::{
    chmod_start, chmod_summary, connection_lost, mode_bits, mode_octal, parse_mode_octal,
    with_mode_bit, ChmodResult, CHMOD_NOT_IN_ARCHIVE,
};
use slint::{ModelRc, VecModel};
use std::time::Instant;

const STATS_TITLE: &str = "Statistics";

/// The open Statistics window: the previous sample (CPU is the difference) and its timer.
pub struct StatsView {
    prev: Option<(StatsSample, Instant)>,
    timer: slint::Timer,
    /// Which opening the samples belong to.
    round: u64,
}

fn sample(s: &Stats) -> StatsSample {
    StatsSample {
        procs: s
            .procs
            .iter()
            .map(|p| ProcStat {
                label: p.label.clone(),
                pid: p.pid.max(0) as u32,
                memory: p.memory,
                cpu_ns: p.cpu_ns as f64,
            })
            .collect(),
    }
}

fn hms(s: u64) -> String {
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

impl App {
    /// Help -> Statistics.
    pub(crate) fn show_stats(&mut self) {
        let mut spec = Spec::new(STATS_TITLE, vec![], vec![Btn::new("OK", Some("ok"))]);
        spec.table = Some(Table {
            head: ["Process", "PID", "Memory", "CPU"]
                .map(str::to_string)
                .to_vec(),
            widths: vec![0.0, 6.0, 8.0, 6.0],
            rows: vec![],
        });
        let round = self.stats.as_ref().map_or(0, |s| s.round) + 1;
        self.ask(spec, |app, _| app.stats = None);
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || crate::app::with(|app| app.sample_stats(round)).unwrap_or(()),
        );
        self.stats = Some(StatsView {
            prev: None,
            timer,
            round,
        });
        self.sample_stats(round);
    }

    fn sample_stats(&mut self, round: u64) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let s = app_stats(&state);
            later(move |app| app.paint_stats(round, s));
        });
    }

    fn paint_stats(&mut self, round: u64, s: Stats) {
        let (running, background, queued) = self.ops.counts();
        let Some(view) = self.stats.as_mut().filter(|v| v.round == round) else {
            return;
        };
        let cur = sample(&s);
        let now = Instant::now();
        let rows = match &view.prev {
            Some((p, at)) => stats_rows(
                Some(p),
                Some(&cur),
                now.duration_since(*at).as_secs_f64() * 1000.0,
            ),
            None => stats_rows(None, Some(&cur), 0.0),
        };
        view.prev = Some((cur, now));
        let _ = &view.timer;
        let rows: Vec<Vec<String>> = rows
            .into_iter()
            .map(|r| {
                vec![
                    r.label,
                    r.pid.map_or(String::new(), |p| p.to_string()),
                    format_bytes(r.memory as f64),
                    r.cpu.map_or("…".into(), |c| format!("{c:.1} %")),
                ]
            })
            .collect();
        let lines = vec![
            format!(
                "Search index: {} entries, {} on disk",
                group_thousands(s.index_entries as i64),
                format_bytes(s.index_bytes as f64)
            ),
            format!(
                "Operations: {running} running ({background} in the background), {queued} queued"
            ),
            format!(
                "Running for {} · {} CPU cores (100 % = one core)",
                hms(s.uptime_secs),
                s.cores
            ),
        ];
        if let Some(spec) = self.dialogs.front_mut().filter(|d| d.title == STATS_TITLE) {
            spec.lines = lines;
            if let Some(t) = spec.table.as_mut() {
                t.rows = rows;
            }
        }
    }
}

// ------------------------------------------------------------------ background operations

/// A row of Background operations: a running job or a queued transfer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpKey {
    Job(u64),
    Queued(u64),
}

/// The open Background operations window and its chosen row.
#[derive(Default)]
pub struct OpsView {
    sel: Option<OpKey>,
}

impl App {
    /// Background operations… (TC's background transfer manager).
    pub(crate) fn show_operations(&mut self) {
        self.opsdlg = Some(OpsView::default());
    }

    fn op_items(&self) -> Vec<(OpKey, Operation)> {
        let jobs = self.ops.order.iter().filter_map(|id| {
            let j = self.ops.jobs.get(id)?;
            Some((
                OpKey::Job(*id),
                Operation {
                    kind: j.kind.clone(),
                    queued: false,
                    background: j.background,
                    paths: vec![],
                    target: String::new(),
                    progress: j.progress.clone(),
                },
            ))
        });
        let queued = self.ops.queued.iter().map(|q| {
            (
                OpKey::Queued(q.seq),
                Operation {
                    kind: q.kind.clone(),
                    queued: true,
                    background: false,
                    paths: q.paths.clone(),
                    target: q.target.clone(),
                    progress: None,
                },
            )
        });
        jobs.chain(queued).collect()
    }

    fn queued_index(&self, key: Option<OpKey>) -> Option<usize> {
        match key? {
            OpKey::Queued(seq) => self.ops.queued.iter().position(|q| q.seq == seq),
            OpKey::Job(_) => None,
        }
    }

    pub(crate) fn render_opsdlg(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        if self.opsdlg.is_none() {
            ui.set_opsdlg(OpsInfo::default());
            return false;
        }
        let items = self.op_items();
        let view = self.opsdlg.as_mut().expect("open");
        if !items.iter().any(|(k, _)| Some(*k) == view.sel) {
            view.sel = items.first().map(|(k, _)| *k);
        }
        let sel = view.sel;
        let rows: Vec<OpRow> = items
            .iter()
            .map(|(_, op)| {
                let r = operation_row(op);
                OpRow {
                    what: r.what.into(),
                    detail: r.detail.into(),
                    state: r.state.into(),
                }
            })
            .collect();
        let at = items.iter().position(|(k, _)| Some(*k) == sel);
        let qi = self.queued_index(sel);
        let job = matches!(sel, Some(OpKey::Job(_)));
        ui.set_opsdlg(OpsInfo {
            open: true,
            rows: ModelRc::new(VecModel::from(rows)),
            sel: at.map_or(-1, |i| i as i32),
            can_show: job,
            can_cancel: job,
            can_remove: qi.is_some(),
            can_up: qi.is_some_and(|i| i > 0),
            can_down: qi.is_some_and(|i| i + 1 < self.ops.queued.len()),
        });
        true
    }

    pub(crate) fn ops_pick(&mut self, i: i32) {
        let items = self.op_items();
        if let (Some(v), Some((k, _))) = (self.opsdlg.as_mut(), items.get(i.max(0) as usize)) {
            v.sel = Some(*k);
        }
    }

    pub(crate) fn ops_act(&mut self, what: &str) {
        let sel = self.opsdlg.as_ref().and_then(|v| v.sel);
        match (what, sel) {
            ("close", _) => self.opsdlg = None,
            ("show", Some(OpKey::Job(id))) => {
                self.opsdlg = None;
                if let Some(j) = self.ops.jobs.get_mut(&id) {
                    j.background = false;
                    j.view = true;
                }
            }
            ("cancel", Some(OpKey::Job(id))) => self.cancel_job(id),
            ("remove", _) => {
                if let Some(i) = self.queued_index(sel) {
                    self.ops.queued.remove(i);
                }
            }
            ("up" | "down", _) => {
                if let Some(i) = self.queued_index(sel) {
                    let j = if what == "up" {
                        i.checked_sub(1)
                    } else {
                        Some(i + 1)
                    };
                    if let Some(j) = j.filter(|j| *j < self.ops.queued.len()) {
                        self.ops.queued.swap(i, j);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn ops_key(&mut self, text: &str, m: SlintMods) -> bool {
        let code = crate::keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        match code.as_deref() {
            Some("Escape") => self.ops_act("close"),
            Some("ArrowUp" | "ArrowDown") => {
                let items = self.op_items();
                let at = items
                    .iter()
                    .position(|(k, _)| Some(*k) == self.opsdlg.as_ref().and_then(|v| v.sel));
                let d: isize = if code.as_deref() == Some("ArrowUp") {
                    -1
                } else {
                    1
                };
                let i = at.map_or(0, |a| (a as isize + d).clamp(0, items.len() as isize - 1));
                self.ops_pick(i as i32);
            }
            Some("Enter" | "NumpadEnter") => self.ops_act("show"),
            Some("Delete" | "Backspace") => {
                if matches!(
                    self.opsdlg.as_ref().and_then(|v| v.sel),
                    Some(OpKey::Job(_))
                ) {
                    self.ops_act("cancel");
                } else {
                    self.ops_act("remove");
                }
            }
            _ => return false,
        }
        true
    }
}

// ------------------------------------------------------------------ change attributes

/// The open Change attributes dialog.
pub struct ChmodEdit {
    panel: usize,
    names: Vec<String>,
    paths: Vec<String>,
    dirs: bool,
    mode: u32,
    error: String,
    /// The octal field must show `mode` (a box was clicked).
    octal_stale: bool,
}

impl App {
    /// Change attributes… of the marked entries (or the one under the cursor).
    pub(crate) fn chmod_dialog(&mut self) {
        let a = self.active;
        let p = self.panel_ref(a);
        let src = operation_sources(&p.entries, &p.marked, p.cursor);
        if src.is_empty() {
            return;
        }
        let op = operation_paths(&p.location, &src);
        let under = p.cursor_entry().filter(|e| !e.up).unwrap_or(src[0]);
        let mode = chmod_start(Some(&under.entry));
        self.chmod = Some(ChmodEdit {
            panel: a,
            names: src.iter().map(|e| e.entry.name.clone()).collect(),
            paths: op.paths,
            dirs: src.iter().any(|e| e.entry.is_dir),
            mode,
            error: String::new(),
            octal_stale: true,
        });
    }

    pub(crate) fn render_chmod(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(c) = self.chmod.as_mut() else {
            ui.set_chmod(ChmodInfo::default());
            return false;
        };
        if c.octal_stale {
            c.octal_stale = false;
            ui.set_chmod_octal(mode_octal(c.mode).into());
        }
        let what = if c.names.len() == 1 {
            format!("\"{}\"", c.names[0])
        } else {
            format!("{} file(s)/dir(s)", c.names.len())
        };
        ui.set_chmod(ChmodInfo {
            open: true,
            what: what.into(),
            bits: ModelRc::new(VecModel::from(mode_bits(c.mode).to_vec())),
            dirs: c.dirs,
            error: c.error.as_str().into(),
        });
        true
    }

    pub(crate) fn chmod_toggle(&mut self, i: i32, on: bool) {
        if let Some(c) = self.chmod.as_mut() {
            c.mode = with_mode_bit(c.mode, i.max(0) as usize, on);
            c.octal_stale = true;
        }
    }

    pub(crate) fn chmod_edited(&mut self, text: &str) {
        if let (Some(c), Some(m)) = (self.chmod.as_mut(), parse_mode_octal(text)) {
            c.mode = m;
        }
    }

    pub(crate) fn chmod_key(&mut self, text: &str, m: SlintMods) -> bool {
        let code = crate::keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        match code.as_deref() {
            Some("Escape") => self.chmod_act("cancel"),
            Some("Enter" | "NumpadEnter") => self.chmod_act("ok"),
            _ => return false,
        }
        true
    }

    pub(crate) fn chmod_act(&mut self, what: &str) {
        if what != "ok" {
            self.chmod = None;
            return;
        }
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(c) = self.chmod.as_mut() else {
            return;
        };
        let Some(mode) = parse_mode_octal(&ui.get_chmod_octal()) else {
            c.error = "Enter 1 to 4 octal digits (0–7)".into();
            return;
        };
        let Some(c) = self.chmod.take() else {
            return;
        };
        let state = self.state.clone();
        std::thread::spawn(move || {
            // Every entry is tried; only a lost connection stops (the rest would fail the
            // same way).
            let mut results = Vec::new();
            let mut lost = None;
            let mut in_archive = false;
            for (name, location) in c.names.iter().zip(&c.paths) {
                match fxfm_backend::remote::chmod(&state, location, mode) {
                    Ok(()) => results.push(ChmodResult {
                        name: name.clone(),
                        error: None,
                    }),
                    Err(e) if e == CHMOD_NOT_IN_ARCHIVE => {
                        in_archive = true;
                        break;
                    }
                    Err(e) => {
                        if connection_lost(&e) {
                            lost = parse_remote(location).map(|r| r.server);
                            if lost.is_some() {
                                break;
                            }
                        }
                        results.push(ChmodResult {
                            name: name.clone(),
                            error: Some(e),
                        });
                    }
                }
            }
            later(move |app| {
                if in_archive {
                    app.message("Change attributes", CHMOD_NOT_IN_ARCHIVE);
                    return;
                }
                // Entries that changed are unmarked; failed (or not tried) ones stay marked.
                for r in results.iter().filter(|r| r.error.is_none()) {
                    app.panel_mut(c.panel).marked.remove(&r.name);
                }
                app.refresh_all();
                if let Some(server) = lost {
                    app.servers_lost(&[server]);
                    return;
                }
                match chmod_summary(&results) {
                    Some(lines) => app.message("Change attributes", &lines.join("\n")),
                    None => app.show_message(format!("Attributes set to {}", mode_octal(mode))),
                }
            });
        });
    }
}
