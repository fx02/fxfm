//! Ported from `ui/lib.mjs`: window and dialog geometry, the operations strip,
//! reorder keys and the statistics rows.

use crate::format::group_thousands;
use fxfm_core::config::{MacKey, Modifiers};

/// JS `Math.round`: halves go up.
fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// A rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A size in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

/// A dialog moved or resized inside the main window: `r` kept inside a `vw` x `vh` window and
/// no smaller than `min` (unless the window itself is smaller).
pub fn fit_window(r: Rect, vw: f64, vh: f64, min: Size) -> Rect {
    let w = js_round(vw.min(min.w.max(r.w)));
    let h = js_round(vh.min(min.h.max(r.h)));
    Rect {
        x: js_round(r.x.max(0.0).min(vw - w)),
        y: js_round(r.y.max(0.0).min(vh - h)),
        w,
        h,
    }
}

/// Smallest Find files window (logical pixels).
pub const FIND_FILES_MIN: Size = Size { w: 520.0, h: 380.0 };

/// A kept Find files window geometry as stored (any field may be missing or not finite).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SavedGeometry {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub maximized: bool,
}

/// A usable Find files window geometry (position only when complete).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindFilesGeometry {
    pub width: i64,
    pub height: i64,
    pub maximized: bool,
    pub pos: Option<(i64, i64)>,
}

/// The kept Find files window geometry for opening it: None without a usable size; the
/// position only when both coordinates are numbers. Native windows still need this.
pub fn find_files_geometry(saved: &SavedGeometry) -> Option<FindFilesGeometry> {
    let num = |v: Option<f64>| v.filter(|n| n.is_finite());
    let (width, height) = (num(saved.width)?, num(saved.height)?);
    if width < FIND_FILES_MIN.w || height < FIND_FILES_MIN.h {
        return None;
    }
    let pos = match (num(saved.x), num(saved.y)) {
        (Some(x), Some(y)) => Some((js_round(x) as i64, js_round(y) as i64)),
        _ => None,
    };
    Some(FindFilesGeometry {
        width: js_round(width) as i64,
        height: js_round(height) as i64,
        maximized: saved.maximized,
        pos,
    })
}

/// A key event as the list dialogs see it (physical modifier keys).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyEvent {
    pub key: String,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
    /// Fn held (macOS tracks it natively).
    pub fn_key: bool,
}

/// Moving a row in a list dialog (Connect to server, Directory hotlist, colors by file type):
/// -1 for Alt+Up, 1 for Alt+Down, else 0. Ctrl+Up/Down works too.
pub fn reorder_step(e: &KeyEvent, map: &Modifiers) -> i32 {
    if e.key != "ArrowUp" && e.key != "ArrowDown" {
        return 0;
    }
    // dup: tcModifiers (part A), only the Alt and Ctrl flags.
    let held = |k: MacKey| match k {
        MacKey::Control => e.ctrl,
        MacKey::Option => e.alt,
        MacKey::Command => e.meta,
        MacKey::Fn => e.fn_key,
    };
    if !held(map.alt) && !held(map.ctrl) {
        return 0;
    }
    if e.key == "ArrowUp" {
        -1
    } else {
        1
    }
}

/// Progress of a running job.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobProgress {
    pub current: Option<String>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
}

/// A running background job.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningJob {
    pub kind: String,
    pub progress: Option<JobProgress>,
}

/// The operations strip text and the first job's progress.
#[derive(Debug, Clone, PartialEq)]
pub struct JobsStrip {
    pub text: String,
    /// 0..1, of the first job's bytes, or of its files when it has no bytes.
    pub ratio: f64,
}

fn basename(p: &str) -> &str {
    &p[p.rfind('/').map_or(0, |i| i + 1)..]
}

/// The operations strip above the F-key bar: `running` background jobs and how many are
/// `queued`; None when there is nothing to show.
pub fn jobs_strip(running: &[RunningJob], queued: usize) -> Option<JobsStrip> {
    if running.is_empty() && queued == 0 {
        return None;
    }
    let mut parts = Vec::new();
    let mut ratio = 0.0;
    if let Some(first) = running.first() {
        let part = |d: u64, t: u64| {
            if t > 0 {
                (d as f64 / t as f64).min(1.0)
            } else {
                0.0
            }
        };
        let p = first.progress.as_ref();
        ratio = p.map_or(0.0, |p| {
            if p.total_bytes > 0 {
                part(p.done_bytes, p.total_bytes)
            } else {
                part(p.done_files, p.total_files)
            }
        });
        let name = match p
            .and_then(|p| p.current.as_deref())
            .filter(|c| !c.is_empty())
        {
            Some(c) => format!(" {}", basename(c)),
            None => "…".into(),
        };
        let verb = match first.kind.as_str() {
            "copy" => "Copying",
            "move" => "Moving",
            "delete" => "Deleting",
            "upload" => "Uploading",
            "pack" => "Packing",
            _ => "Working",
        };
        parts.push(format!("{verb}{name} {}%", (ratio * 100.0).floor()));
        if running.len() > 1 {
            parts.push(format!("{} more running", running.len() - 1));
        }
    } else {
        parts.push("Starting…".to_string());
    }
    if queued > 0 {
        parts.push(format!("{queued} queued"));
    }
    Some(JobsStrip {
        text: parts.join(" · "),
        ratio,
    })
}

/// The splitter keeps each panel at least this share of the width.
pub const SPLIT_MIN: f64 = 0.1;

/// The left panel's share of the width (dragged splitter, saved session): 10–90 %, 50 % for
/// junk (None or not finite).
pub fn clamp_split(r: Option<f64>) -> f64 {
    match r.filter(|n| n.is_finite()) {
        None => 0.5,
        Some(n) => js_round(n.clamp(SPLIT_MIN, 1.0 - SPLIT_MIN) * 1000.0) / 1000.0,
    }
}

/// One process of an `app_stats` sample.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcStat {
    pub label: String,
    pub pid: u32,
    pub memory: u64,
    pub cpu_ns: f64,
}

/// A sample of `app_stats`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsSample {
    pub procs: Vec<ProcStat>,
}

/// A row of Help → Statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsRow {
    pub label: String,
    /// None for the total.
    pub pid: Option<u32>,
    pub memory: u64,
    /// 100 % = one core fully busy; None while unknown ("…").
    pub cpu: Option<f64>,
}

/// Help → Statistics rows from two samples of `app_stats` taken `wall_ms` apart: per process
/// its memory and CPU %, then the total. Without a previous sample (or for a new process) the
/// CPU is None.
pub fn stats_rows(
    prev: Option<&StatsSample>,
    cur: Option<&StatsSample>,
    wall_ms: f64,
) -> Vec<StatsRow> {
    let cpu = |p: &ProcStat| {
        let was = prev?.procs.iter().find(|q| q.pid == p.pid)?.cpu_ns;
        if wall_ms.is_nan() || wall_ms <= 0.0 {
            return None;
        }
        Some((((p.cpu_ns - was) / (wall_ms * 1e6)) * 100.0).max(0.0))
    };
    let mut rows: Vec<StatsRow> = cur
        .map(|c| c.procs.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|p| StatsRow {
            label: p.label.clone(),
            pid: Some(p.pid),
            memory: p.memory,
            cpu: cpu(p),
        })
        .collect();
    let known: Vec<f64> = rows.iter().filter_map(|r| r.cpu).collect();
    let total_cpu = (!known.is_empty() && known.len() == rows.len()).then(|| known.iter().sum());
    rows.push(StatsRow {
        label: "Total".into(),
        pid: None,
        memory: rows.iter().map(|r| r.memory).sum(),
        cpu: total_cpu,
    });
    rows
}

/// A row source of the background operations list: a running job (`progress`) or a queued
/// transfer (`queued`, `paths`, `target`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Operation {
    pub kind: String,
    pub queued: bool,
    pub background: bool,
    pub paths: Vec<String>,
    pub target: String,
    pub progress: Option<JobProgress>,
}

/// One row of the background operations list.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationRow {
    pub what: String,
    pub detail: String,
    pub state: String,
}

/// One row of the background operations list (TC's background transfer manager).
pub fn operation_row(op: &Operation) -> OperationRow {
    let verb = match op.kind.as_str() {
        "copy" => "Copy",
        "move" => "Move",
        "delete" => "Delete",
        "upload" => "Upload",
        "pack" => "Pack",
        other => other,
    };
    let name = |p: &str| {
        let b = basename(p);
        if b.is_empty() {
            p.to_string()
        } else {
            b.to_string()
        }
    };
    if op.queued {
        let n = op.paths.len();
        let what = if n == 1 {
            name(&op.paths[0])
        } else {
            format!("{n} items")
        };
        return OperationRow {
            what: format!("{verb} {what} → {}", op.target),
            detail: String::new(),
            state: "queued".into(),
        };
    }
    let p = op.progress.as_ref();
    let part = |d: u64, t: u64| {
        if t > 0 {
            ((d as f64 / t as f64) * 100.0).floor().min(100.0)
        } else {
            0.0
        }
    };
    let pct = p.map_or(0.0, |p| {
        if p.total_bytes > 0 {
            part(p.done_bytes, p.total_bytes)
        } else {
            part(p.done_files, p.total_files)
        }
    });
    OperationRow {
        what: format!(
            "{verb}{}",
            p.map_or(String::new(), |p| format!(
                " {} / {} file(s)",
                group_thousands(p.done_files as i64),
                group_thousands(p.total_files as i64)
            ))
        ),
        detail: p
            .and_then(|p| p.current.as_deref())
            .filter(|c| !c.is_empty())
            .map_or(String::new(), name),
        state: format!("{pct} %{}", if op.background { "" } else { " (window)" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn fit_window_cases() {
        let min = Size { w: 400.0, h: 300.0 };
        assert_eq!(
            fit_window(r(10.0, 20.0, 600.0, 400.0), 1200.0, 800.0, min),
            r(10.0, 20.0, 600.0, 400.0)
        );
        assert_eq!(
            fit_window(r(900.0, 700.0, 600.0, 400.0), 1200.0, 800.0, min),
            r(600.0, 400.0, 600.0, 400.0)
        );
        assert_eq!(
            fit_window(r(-50.0, -5.0, 100.0, 100.0), 1200.0, 800.0, min),
            r(0.0, 0.0, 400.0, 300.0)
        );
        assert_eq!(
            fit_window(r(0.0, 0.0, 5000.0, 5000.0), 1200.0, 800.0, min),
            r(0.0, 0.0, 1200.0, 800.0)
        );
        // A window smaller than the minimum: the dialog fills it.
        assert_eq!(
            fit_window(r(30.0, 30.0, 600.0, 400.0), 350.0, 250.0, min),
            r(0.0, 0.0, 350.0, 250.0)
        );
    }

    #[test]
    fn find_files_geometry_cases() {
        let g = |x, y, w, h, maximized| SavedGeometry {
            x,
            y,
            width: w,
            height: h,
            maximized,
        };
        assert_eq!(find_files_geometry(&SavedGeometry::default()), None);
        assert_eq!(
            find_files_geometry(&g(None, None, Some(300.0), Some(600.0), false)),
            None
        );
        assert_eq!(
            find_files_geometry(&g(None, None, Some(900.4), Some(600.0), false)),
            Some(FindFilesGeometry {
                width: 900,
                height: 600,
                maximized: false,
                pos: None
            })
        );
        assert_eq!(
            find_files_geometry(&g(
                Some(-1200.2),
                Some(40.0),
                Some(900.0),
                Some(600.0),
                true
            )),
            Some(FindFilesGeometry {
                width: 900,
                height: 600,
                maximized: true,
                pos: Some((-1200, 40))
            })
        );
        assert_eq!(
            find_files_geometry(&g(Some(10.0), None, Some(900.0), Some(600.0), false)),
            Some(FindFilesGeometry {
                width: 900,
                height: 600,
                maximized: false,
                pos: None
            })
        );
    }

    #[test]
    fn reorder_step_cases() {
        let map = Modifiers::default();
        let k = |key: &str, alt, ctrl, meta| KeyEvent {
            key: key.into(),
            alt,
            ctrl,
            meta,
            ..Default::default()
        };
        assert_eq!(reorder_step(&k("ArrowUp", true, false, false), &map), -1);
        assert_eq!(reorder_step(&k("ArrowDown", true, false, false), &map), 1);
        assert_eq!(reorder_step(&k("ArrowDown", false, true, false), &map), 1);
        assert_eq!(reorder_step(&k("ArrowUp", false, false, false), &map), 0);
        assert_eq!(reorder_step(&k("ArrowLeft", true, false, false), &map), 0);
        // Command as Alt: Option alone does nothing then.
        let cmd = Modifiers {
            alt: MacKey::Command,
            ctrl: MacKey::Control,
        };
        assert_eq!(reorder_step(&k("ArrowUp", false, false, true), &cmd), -1);
        assert_eq!(reorder_step(&k("ArrowUp", true, false, false), &cmd), 0);
    }

    fn prog(current: &str, db: u64, tb: u64, df: u64, tf: u64) -> JobProgress {
        JobProgress {
            current: Some(current.into()),
            done_bytes: db,
            total_bytes: tb,
            done_files: df,
            total_files: tf,
        }
    }
    fn job(kind: &str, progress: Option<JobProgress>) -> RunningJob {
        RunningJob {
            kind: kind.into(),
            progress,
        }
    }

    #[test]
    fn jobs_strip_cases() {
        assert_eq!(jobs_strip(&[], 0), None);
        assert_eq!(
            jobs_strip(&[], 2),
            Some(JobsStrip {
                text: "Starting… · 2 queued".into(),
                ratio: 0.0
            })
        );
        let p = prog("/Volumes/nas/big.iso", 50, 200, 0, 1);
        assert_eq!(
            jobs_strip(&[job("copy", Some(p.clone()))], 0),
            Some(JobsStrip {
                text: "Copying big.iso 25%".into(),
                ratio: 0.25
            })
        );
        assert_eq!(
            jobs_strip(&[job("move", None), job("copy", Some(p))], 3)
                .unwrap()
                .text,
            "Moving… 0% · 1 more running · 3 queued"
        );
        // Deleting has no bytes: files count instead.
        let d = prog("/x/a", 0, 0, 3, 4);
        assert_eq!(
            jobs_strip(&[job("delete", Some(d))], 0).unwrap().text,
            "Deleting a 75%"
        );
    }

    #[test]
    fn clamp_split_cases() {
        assert_eq!(clamp_split(Some(0.2)), 0.2);
        assert_eq!(clamp_split(Some(0.33333)), 0.333);
        assert_eq!(clamp_split(Some(0.01)), 0.1);
        assert_eq!(clamp_split(Some(1.5)), 0.9);
        assert_eq!(clamp_split(None), 0.5);
        assert_eq!(clamp_split(Some(f64::NAN)), 0.5);
    }

    #[test]
    fn stats_rows_cases() {
        let p = |label: &str, pid, memory, cpu_ns| ProcStat {
            label: label.into(),
            pid,
            memory,
            cpu_ns,
        };
        let a = StatsSample {
            procs: vec![p("fxfm", 1, 100, 1e9), p("GPU", 2, 50, 0.0)],
        };
        let b = StatsSample {
            procs: vec![p("fxfm", 1, 120, 1.5e9), p("GPU", 2, 50, 1e8)],
        };
        let rows = stats_rows(Some(&a), Some(&b), 1000.0);
        let got: Vec<(&str, u64, Option<f64>)> = rows
            .iter()
            .map(|r| (r.label.as_str(), r.memory, r.cpu.map(f64::round)))
            .collect();
        assert_eq!(
            got,
            [
                ("fxfm", 120, Some(50.0)),
                ("GPU", 50, Some(10.0)),
                ("Total", 170, Some(60.0))
            ]
        );
        // First sample: no CPU yet.
        assert!(stats_rows(None, Some(&b), 0.0)
            .iter()
            .all(|r| r.cpu.is_none()));
    }

    #[test]
    fn operation_row_cases() {
        let run = operation_row(&Operation {
            kind: "copy".into(),
            background: true,
            progress: Some(prog("/a/big.iso", 25, 100, 1, 3)),
            ..Default::default()
        });
        assert_eq!(
            run,
            OperationRow {
                what: "Copy 1 / 3 file(s)".into(),
                detail: "big.iso".into(),
                state: "25 %".into()
            }
        );
        let w = operation_row(&Operation {
            kind: "move".into(),
            ..Default::default()
        });
        assert_eq!(w.state, "0 % (window)");
        let q = operation_row(&Operation {
            queued: true,
            kind: "move".into(),
            paths: vec!["/x/a.txt".into()],
            target: "/Volumes/nas".into(),
            ..Default::default()
        });
        assert_eq!(
            q,
            OperationRow {
                what: "Move a.txt → /Volumes/nas".into(),
                detail: String::new(),
                state: "queued".into()
            }
        );
        let q2 = operation_row(&Operation {
            queued: true,
            kind: "copy".into(),
            paths: vec!["/a".into(), "/b".into()],
            target: "/t".into(),
            ..Default::default()
        });
        assert_eq!(q2.what, "Copy 2 items → /t");
    }
}
