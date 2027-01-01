//! File operations (phase 5): F5/F6 copy and move (with the F2 queue), F8 delete, F7 new
//! folder, Shift+F4 new file, rename, F4 edit, undo, the clipboard and marking by mask; the
//! background jobs with their progress window, conflict and error questions, and the strip
//! above the F-keys. Same flow and texts as `ui/dialogs.js`.

use crate::app::App;
use crate::dialog::{ok_cancel, yes_no, Btn, Spec};
use crate::keys::{self, SlintMods};
use crate::{ProgressInfo, StripInfo};
use fxfm_backend::api;
use fxfm_backend::clipboard;
use fxfm_backend::jobs::JobRequest;
use fxfm_core::ops::{ConflictAnswer, ErrorAnswer};
use fxfm_core::undo::UndoPlan;
use fxfm_ui_model::archives::{display_location, real_location};
use fxfm_ui_model::dialogs::{
    first_component, job_succeeded, new_name_error, permanent_confirm_text, rename_decision,
    JobDone, JobSummary, RenameDecision,
};
use fxfm_ui_model::format::{format_k, group_thousands};
use fxfm_ui_model::icons::is_local_folder;
use fxfm_ui_model::layout::{jobs_strip, JobProgress, RunningJob};
use fxfm_ui_model::listing::{format_date, local_utc_offset};
use fxfm_ui_model::location::{
    is_remote, join_location, last_component, parent_location, parse_remote,
};
use fxfm_ui_model::operations::{
    copy_name, copy_target_default, operation_paths, operation_sources, rename_selection,
    suggest_rename, ALREADY_HERE,
};
use fxfm_ui_model::paste::{paste_source, Clip, NOTHING_TO_PASTE};
use fxfm_ui_model::remote::{
    delete_confirm_text, job_error_box, job_servers, DeleteOptions, JobError,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

/// After a job: what the caller does with its result.
pub(crate) type AfterJob = Box<dyn FnOnce(&mut App, &JobDone)>;

pub(crate) struct Job {
    pub(crate) kind: String,
    /// Delete jobs: the paths (a failed Trash move offers to delete the rest permanently).
    paths: Vec<String>,
    to_trash: bool,
    pub(crate) progress: Option<JobProgress>,
    pub(crate) background: bool,
    /// The progress window may show (300 ms after the start).
    pub(crate) view: bool,
    cancelling: bool,
    /// The panel whose marks go when the job ran to the end, and the folder it showed then
    /// (marks of another folder it shows by then stay).
    source: Option<usize>,
    source_at: Option<String>,
    follow_up: Option<Vec<String>>,
    /// "File exists" is answered Overwrite all without asking (Synchronize dirs confirmed it).
    overwrite: bool,
    then: Option<AfterJob>,
    /// The request, to run it again after a password or an "already exists" answer.
    req: Option<JobRequest>,
}

/// A transfer waiting in the F2 queue.
pub(crate) struct Queued {
    pub(crate) kind: String,
    pub(crate) paths: Vec<String>,
    cwd: String,
    pub(crate) target: String,
    /// Tells queued operations apart (Background operations keeps the chosen one).
    pub(crate) seq: u64,
}

/// The last undoable local operation.
struct Undo {
    what: String,
    plan: UndoPlan,
}

/// F2's inline rename: the entry being renamed.
pub(crate) struct InlineRename {
    pub(crate) side: usize,
    pub(crate) dir: String,
    pub(crate) name: String,
}

#[derive(Default)]
pub(crate) struct Ops {
    /// The open inline rename field.
    pub(crate) rename: Option<InlineRename>,
    pub(crate) jobs: HashMap<u64, Job>,
    /// Jobs in start order (the progress window shows the first foreground one).
    pub(crate) order: Vec<u64>,
    pub(crate) queued: VecDeque<Queued>,
    next_seq: u64,
    queue_busy: bool,
    last_undo: Option<Undo>,
    /// Bumped whenever `last_undo` is set, so a question asked about one undo cannot run a newer one.
    undo_seq: u64,
    clip: Option<Clip>,
    last_mask: Option<String>,
    /// When Quit asked last: a second Quit within a few seconds quits without asking.
    quit_asked: Option<std::time::Instant>,
}

impl Ops {
    pub fn running(&self) -> usize {
        self.jobs.len()
    }

    /// Jobs running, those of them in the background, and the operations queued.
    pub fn counts(&self) -> (usize, usize, usize) {
        let bg = self.jobs.values().filter(|j| j.background).count();
        (self.jobs.len(), bg, self.queued.len())
    }
}

fn progress_of(v: &Value) -> Option<JobProgress> {
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    Some(JobProgress {
        current: v.get("current").and_then(Value::as_str).map(str::to_string),
        done_bytes: n("doneBytes"),
        total_bytes: n("totalBytes"),
        done_files: n("doneFiles"),
        total_files: n("totalFiles"),
    })
}

/// A `job://done` payload: the summary, the error, and the undo pairs.
fn done_of(p: &Value) -> (JobDone, Option<JobError>, Vec<(String, String)>) {
    let summary = p.get("summary").map(|s| JobSummary {
        done: s.get("done").and_then(Value::as_u64).unwrap_or(0),
        skipped: s.get("skipped").and_then(Value::as_u64).unwrap_or(0),
        cancelled: s.get("cancelled").and_then(Value::as_bool).unwrap_or(false),
    });
    let undo = p
        .get("summary")
        .and_then(|s| s.get("undo"))
        .and_then(|u| serde_json::from_value(u.clone()).ok())
        .unwrap_or_default();
    let error = p.get("error").map(|e| JobError {
        kind: e
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        message: e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    });
    let done = JobDone {
        summary,
        error: error.as_ref().map(|e| e.message.clone()),
    };
    (done, error, undo)
}

/// The entry called `name` in the panel's listing.
fn entry_named<'a>(
    p: &'a fxfm_ui_model::panel::Panel,
    name: &str,
) -> Option<&'a fxfm_core::listing::Entry> {
    p.raw()
        .iter()
        .find(|e| !e.up && e.entry.name == name)
        .map(|e| &e.entry)
}

fn count_text(names: &[String]) -> String {
    if names.len() == 1 {
        format!("\"{}\"", names[0])
    } else {
        format!("{} file(s)", names.len())
    }
}

fn title_of(kind: &str) -> &'static str {
    match kind {
        "copy" => "Copying",
        "move" => "Moving",
        "delete" => "Deleting",
        "upload" => "Uploading",
        _ => "Packing",
    }
}

fn ratio(done: u64, total: u64) -> f32 {
    if total > 0 {
        (done as f64 / total as f64).min(1.0) as f32
    } else {
        0.0
    }
}

impl App {
    // ------------------------------------------------------------------ jobs

    /// Starts `req`; `then` runs after it ended (marks, refresh and messages are done here).
    fn run_job(
        &mut self,
        req: JobRequest,
        source: Option<usize>,
        background: bool,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        self.run_job_with(req, source, background, false, then);
    }

    fn run_job_with(
        &mut self,
        req: JobRequest,
        source: Option<usize>,
        background: bool,
        overwrite: bool,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        let (kind, paths, to_trash, locs): (&str, Vec<String>, bool, Vec<String>) = match &req {
            JobRequest::Copy { sources, dest, cwd } | JobRequest::Move { sources, dest, cwd } => {
                let kind = if matches!(req, JobRequest::Copy { .. }) {
                    "copy"
                } else {
                    "move"
                };
                let mut l = sources.clone();
                l.push(dest.clone());
                l.push(cwd.clone());
                (kind, sources.clone(), false, l)
            }
            JobRequest::Delete { paths, to_trash } => {
                ("delete", paths.clone(), *to_trash, paths.clone())
            }
            JobRequest::Upload { target, .. } => ("upload", vec![], false, vec![target.clone()]),
            JobRequest::Pack { target, .. } => ("pack", vec![], false, vec![target.clone()]),
        };
        let refs: Vec<Option<&str>> = locs.iter().map(|l| Some(l.as_str())).collect();
        let servers = job_servers(&refs);
        let open: Vec<String> = fxfm_backend::remote::list_connections(&self.state)
            .into_iter()
            .map(|c| c.name)
            .collect();
        if servers.iter().any(|s| !open.contains(s)) {
            // Connect first; the job must not start when that was cancelled or failed.
            return self.connect_servers(servers, move |app, ok| {
                if ok {
                    app.run_job_with(req, source, background, overwrite, then);
                } else {
                    // Callers waiting on `then` (the F2 queue, Synchronize dirs) go on.
                    let done = JobDone {
                        summary: None,
                        error: Some("not connected".into()),
                    };
                    then(app, &done);
                }
            });
        }
        let again = req.clone();
        let id = api::start_job(&self.state, req);
        self.ops.jobs.insert(
            id,
            Job {
                kind: kind.into(),
                paths,
                to_trash,
                progress: None,
                background,
                view: false,
                cancelling: false,
                source,
                source_at: source.map(|s| self.panel_ref(s).location.clone()),
                follow_up: None,
                overwrite,
                then: Some(Box::new(then)),
                req: Some(again),
            },
        );
        self.ops.order.push(id);
        if !background {
            slint::Timer::single_shot(Duration::from_millis(300), move || {
                crate::app::with(|a| {
                    if let Some(j) = a.ops.jobs.get_mut(&id) {
                        j.view = true;
                    }
                });
            });
        }
    }

    /// Runs `req` answering "File exists" with Overwrite all (Synchronize dirs).
    pub(crate) fn run_job_overwrite(
        &mut self,
        req: JobRequest,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        self.run_job_with(req, None, false, true, then);
    }

    pub(crate) fn run_job_pub(
        &mut self,
        req: JobRequest,
        source: Option<usize>,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        self.run_job(req, source, false, then);
    }

    /// Follows a job the backend started itself (upload back), as `run_job` does.
    pub(crate) fn track_job(
        &mut self,
        id: u64,
        kind: &str,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        self.ops.jobs.insert(
            id,
            Job {
                kind: kind.into(),
                paths: Vec::new(),
                to_trash: false,
                progress: None,
                background: false,
                view: false,
                cancelling: false,
                source: None,
                source_at: None,
                follow_up: None,
                overwrite: false,
                then: Some(Box::new(then)),
                req: None,
            },
        );
        self.ops.order.push(id);
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            crate::app::with(|a| {
                if let Some(j) = a.ops.jobs.get_mut(&id) {
                    j.view = true;
                }
            });
        });
    }

    /// A `job://…` event from the backend.
    pub(crate) fn job_event(&mut self, event: &str, p: Value) {
        let Some(id) = p.get("job").and_then(Value::as_u64) else {
            return;
        };
        if !self.ops.jobs.contains_key(&id) {
            return;
        }
        match event {
            "job://progress" => {
                if let (Some(j), Some(pr)) = (self.ops.jobs.get_mut(&id), p.get("progress")) {
                    j.progress = progress_of(pr);
                }
            }
            "job://conflict" => {
                if let Some(info) = p.get("info").cloned() {
                    if self.ops.jobs.get(&id).is_some_and(|j| j.overwrite) {
                        api::answer_conflict(&self.state, id, ConflictAnswer::OverwriteAll);
                    } else {
                        self.ask_conflict(id, info);
                    }
                }
            }
            "job://error" => {
                let path = p
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let msg = p
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.ask_error(id, path, msg);
            }
            "job://done" => self.job_done(id, &p),
            _ => {}
        }
    }

    fn job_done(&mut self, id: u64, p: &Value) {
        let Some(mut job) = self.ops.jobs.remove(&id) else {
            return;
        };
        self.ops.order.retain(|j| *j != id);
        self.close_job_dialogs(id);
        let (done, error, undo) = done_of(p);
        // Local moves and Trash deletes can be undone.
        if !undo.is_empty() {
            let what = if job.kind == "delete" {
                "move to the Trash"
            } else {
                "move"
            };
            self.ops.undo_seq += 1;
            self.ops.last_undo = Some(Undo {
                what: what.into(),
                plan: UndoPlan {
                    moves: undo,
                    remove_dirs: Vec::new(),
                },
            });
        }
        if job_succeeded(&done) {
            if let Some(s) = job.source {
                if job.source_at.as_deref() == Some(self.panel_ref(s).location.as_str()) {
                    self.panel_mut(s).clear_marks();
                }
            }
        }
        self.refresh_all();
        if let (Some(e), Some(req)) = (&error, job.req.take()) {
            // Password needed (or wrong): ask and run the same request again.
            if fxfm_ui_model::archives::password_archive(Some(&e.message)).is_some() {
                let then = job.then.take();
                let (source, background, overwrite) = (job.source, job.background, job.overwrite);
                let msg = e.message.clone();
                let failed = done.clone();
                let shown = msg.clone();
                self.ask_password(&shown, move |app, ok| {
                    if ok {
                        app.run_job_with(req, source, background, overwrite, move |a, d| {
                            if let Some(t) = then {
                                t(a, d);
                            }
                        });
                    } else {
                        app.message("Error", &msg);
                        if let Some(t) = then {
                            t(app, &failed);
                        }
                    }
                });
                return;
            }
            // Packing never replaces an archive without asking; it can also add to it.
            if e.kind == "exists" && job.kind == "pack" {
                let then = job.then.take();
                self.pack_exists(&req, job.source, then);
                return;
            }
        }
        if job_error_box(error.as_ref(), &[], &[]) {
            let e = error.as_ref().expect("an error");
            let text = if e.kind == "intoItself" {
                if job.kind == "move" {
                    "Cannot move a folder into itself".to_string()
                } else {
                    "Cannot copy a folder into itself".to_string()
                }
            } else {
                e.message.clone()
            };
            self.message("Error", &text);
        }
        if let Some(rest) = job.follow_up.take() {
            let source = job.source;
            let mut spec = Spec::new("Delete", vec![permanent_confirm_text(&rest)], yes_no());
            spec.danger = true;
            self.ask(spec, move |app, a| {
                if a.value == Some("yes") {
                    app.run_job(
                        JobRequest::Delete {
                            paths: rest,
                            to_trash: false,
                        },
                        source,
                        false,
                        |_, _| {},
                    );
                }
            });
        }
        if let Some(then) = job.then.take() {
            then(self, &done);
        }
    }

    fn ask_conflict(&mut self, id: u64, info: Value) {
        let s = |k: &str| {
            info.get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let n = |k: &str| info.get(k).and_then(Value::as_i64).unwrap_or(0);
        let line = |label: &str, size: i64, mtime: i64| {
            format!(
                "{label}: {} bytes, {}",
                group_thousands(size),
                format_date(mtime, local_utc_offset(mtime))
            )
        };
        let target = s("target");
        let source = s("source");
        let mut lines = vec![
            target.clone(),
            line("Source", n("sourceSize"), n("sourceMtime")),
            line("Target", n("targetSize"), n("targetMtime")),
        ];
        let compared = s("compare");
        if !compared.is_empty() {
            lines.push(compared);
        }
        // TC's Compare: only for two local files, and once.
        let comparable = s("compare").is_empty()
            && [&source, &target]
                .iter()
                .all(|p| !is_remote(p) && std::path::Path::new(p.as_str()).is_file());
        let mut buttons = vec![
            Btn::new("Overwrite", Some("overwrite")),
            Btn::new("Overwrite all", Some("overwriteAll")),
            Btn::new("Skip", Some("skip")),
            Btn::new("Skip all", Some("skipAll")),
            Btn::new("Overwrite older", Some("overwriteAllOlder")),
            Btn::new("Rename", Some("rename")),
        ];
        if comparable {
            buttons.push(Btn::new("Compare", Some("compare")));
        }
        buttons.push(Btn::new("Cancel", Some("cancel")));
        let mut spec = Spec::new("File exists", lines, buttons);
        spec.job = Some(id);
        self.ask(spec, move |app, a| {
            if !app.ops.jobs.contains_key(&id) {
                return;
            }
            let answer = match a.value {
                Some("rename") => return app.ask_rename(id, target, info),
                Some("compare") => return app.compare_conflict(id, source, target, info),
                Some("overwrite") => ConflictAnswer::Overwrite,
                Some("overwriteAll") => ConflictAnswer::OverwriteAll,
                Some("skip") => ConflictAnswer::Skip,
                Some("skipAll") => ConflictAnswer::SkipAll,
                Some("overwriteAllOlder") => ConflictAnswer::OverwriteAllOlder,
                _ => ConflictAnswer::Cancel,
            };
            api::answer_conflict(&app.state, id, answer);
        });
    }

    /// Compares the two files byte by byte off the UI thread, then asks again with the
    /// result as a line of the question.
    fn compare_conflict(&mut self, id: u64, source: String, target: String, mut info: Value) {
        self.show_message(format!("Comparing {}…", last_component(&target)));
        std::thread::spawn(move || {
            let text = match first_difference(&source, &target) {
                Ok(None) => "Contents: identical".to_string(),
                Ok(Some(at)) => format!(
                    "Contents: differ (first at byte {})",
                    group_thousands(at as i64)
                ),
                Err(e) => format!("Contents: cannot compare ({e})"),
            };
            info["compare"] = Value::String(text);
            crate::app::later(move |app| {
                if app.ops.jobs.contains_key(&id) {
                    app.ask_conflict(id, info);
                }
            });
        });
    }

    /// New name for the conflicting target, suggested as "name (2).ext"; cancelled: the
    /// conflict question again.
    fn ask_rename(&mut self, id: u64, target: String, info: Value) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let parent = parent_location(&target).unwrap_or_default();
            let names: HashSet<String> = api::list_dir(&state, &parent, true)
                .map(|v| v.into_iter().map(|e| e.name).collect())
                .unwrap_or_default();
            crate::app::later(move |app| {
                let name = last_component(&target);
                let mut taken = names;
                taken.insert(name.clone());
                let suggestion = suggest_rename(&name, &taken);
                let select = rename_selection(&suggestion, false);
                let mut spec = Spec::new("Rename", vec!["New name:".into()], ok_cancel());
                spec.input = Some(suggestion);
                spec.select = Some(select);
                spec.job = Some(id);
                app.ask(spec, move |app, a| {
                    if !app.ops.jobs.contains_key(&id) {
                        return;
                    }
                    let t = a.text.trim().to_string();
                    if a.value.is_none() || t.is_empty() {
                        app.ask_conflict(id, info);
                    } else {
                        api::answer_conflict(
                            &app.state,
                            id,
                            ConflictAnswer::Rename { new_name: t },
                        );
                    }
                });
            });
        });
    }

    fn ask_error(&mut self, id: u64, path: String, msg: String) {
        let Some(job) = self.ops.jobs.get(&id) else {
            return;
        };
        let trash = job.kind == "delete" && job.to_trash && msg == "Cannot move to Trash";
        let mut buttons = vec![
            Btn::new("Retry", Some("retry")),
            Btn::new("Skip", Some("skip")),
            Btn::new("Skip all", Some("skipAll")),
            Btn::new("Cancel", Some("cancel")),
        ];
        if trash {
            buttons.insert(3, Btn::new("Delete permanently", Some("permanent")));
        }
        let mut spec = Spec::new("Error", vec![msg, path.clone()], buttons);
        spec.job = Some(id);
        self.ask(spec, move |app, a| {
            let Some(job) = app.ops.jobs.get_mut(&id) else {
                return;
            };
            let answer = match a.value {
                Some("retry") => ErrorAnswer::Retry,
                Some("skip") => ErrorAnswer::Skip,
                Some("skipAll") => ErrorAnswer::SkipAll,
                Some("permanent") => {
                    // Stop this job; the items from the failed one on go in a new job.
                    let at = job.paths.iter().position(|p| *p == path);
                    job.follow_up = Some(match at {
                        Some(i) => job.paths[i..].to_vec(),
                        None => vec![path],
                    });
                    ErrorAnswer::Cancel
                }
                _ => ErrorAnswer::Cancel,
            };
            api::answer_error(&app.state, id, answer);
        });
    }

    /// The job whose progress window shows: the first one in the foreground.
    fn foreground_job(&self) -> Option<u64> {
        self.ops.order.iter().copied().find(|id| {
            self.ops
                .jobs
                .get(id)
                .is_some_and(|j| j.view && !j.background)
        })
    }

    pub(crate) fn cancel_job(&mut self, id: u64) {
        if let Some(j) = self.ops.jobs.get_mut(&id) {
            if !j.cancelling {
                j.cancelling = true;
                api::cancel_job(&self.state, id);
            }
        }
    }

    pub fn progress_cancel(&mut self) {
        if let Some(id) = self.foreground_job() {
            self.cancel_job(id);
        }
    }

    /// F2 Background: the window goes, the job runs on (the strip shows it).
    pub fn progress_background(&mut self) {
        if let Some(id) = self.foreground_job() {
            if let Some(j) = self.ops.jobs.get_mut(&id) {
                j.background = true;
            }
        }
    }

    pub fn progress_key(&mut self, text: &str, m: SlintMods) -> bool {
        let code = keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        let plain = !(m.control || m.alt || m.meta || m.shift);
        match code.as_deref() {
            Some("Escape") | Some("Enter") => self.progress_cancel(),
            Some("F2") if plain => self.progress_background(),
            _ => return false,
        }
        true
    }

    /// A click on the strip: the list of operations (Background operations).
    pub fn strip_clicked(&mut self) {
        self.show_operations();
    }

    /// × on the strip: drops the operations still waiting (the running one goes on).
    pub fn strip_clear(&mut self) {
        let n = self.ops.queued.len();
        if n == 0 {
            return;
        }
        let text = format!("Remove the {n} queued operation(s)? The running one goes on.");
        self.ask(Spec::new("Queue", vec![text], yes_no()), |app, a| {
            if a.value == Some("yes") {
                app.ops.queued.clear();
            }
        });
    }

    /// Progress window and strip; true when the progress window is shown.
    pub(crate) fn render_ops(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let fg = self.foreground_job();
        match fg.and_then(|id| self.ops.jobs.get(&id)) {
            Some(j) => {
                let p = j.progress.clone().unwrap_or_default();
                ui.set_progress(ProgressInfo {
                    open: true,
                    title: title_of(&j.kind).into(),
                    current: p.current.unwrap_or_default().into(),
                    files: format!(
                        "{} / {} file(s)",
                        group_thousands(p.done_files as i64),
                        group_thousands(p.total_files as i64)
                    )
                    .into(),
                    files_ratio: ratio(p.done_files, p.total_files),
                    bytes: format!("{} / {}", format_k(p.done_bytes), format_k(p.total_bytes))
                        .into(),
                    bytes_ratio: ratio(p.done_bytes, p.total_bytes),
                    cancelling: j.cancelling,
                });
            }
            None => ui.set_progress(ProgressInfo::default()),
        }
        let running: Vec<RunningJob> = self
            .ops
            .order
            .iter()
            .filter_map(|id| self.ops.jobs.get(id))
            .filter(|j| j.background)
            .map(|j| RunningJob {
                kind: j.kind.clone(),
                progress: j.progress.clone(),
            })
            .collect();
        ui.set_strip(match jobs_strip(&running, self.ops.queued.len()) {
            Some(s) => StripInfo {
                open: true,
                text: s.text.into(),
                ratio: s.ratio as f32,
                queued: !self.ops.queued.is_empty(),
            },
            None => StripInfo::default(),
        });
        fg.is_some()
    }

    // ------------------------------------------------------------------ F5 / F6

    /// The active panel's marked entries (or the cursor one): (cwd, paths, names).
    pub(crate) fn sources(&self) -> Option<(String, Vec<String>, Vec<String>)> {
        let p = self.panel_ref(self.active);
        let src = operation_sources(&p.entries, &p.marked, p.cursor);
        if src.is_empty() {
            return None;
        }
        let names = src.iter().map(|e| e.entry.name.clone()).collect();
        let op = operation_paths(&p.location, &src);
        Some((op.cwd, op.paths, names))
    }

    pub(crate) fn copy_move(&mut self, kind: &'static str) {
        let Some((cwd, paths, names)) = self.sources() else {
            return;
        };
        let a = self.active;
        // A results list is no folder to copy into.
        if fxfm_ui_model::location::is_search_location(&self.panel_ref(1 - a).location) {
            self.show_message(fxfm_ui_model::results::CHOOSE_FOLDER.into());
            return;
        }
        let op = if kind == "copy" {
            fxfm_ui_model::results::ResultOp::Copy
        } else {
            fxfm_ui_model::results::ResultOp::Move
        };
        if self.refused_in_results(a, &names, op) {
            return;
        }
        let src = self.panel_ref(a);
        let sel: Vec<_> = operation_sources(&src.entries, &src.marked, src.cursor)
            .into_iter()
            .cloned()
            .collect();
        let dest = copy_target_default(&self.panel_ref(1 - a).location, &sel);
        self.copy_move_to(kind, paths, cwd, names, dest, Some(a), false);
    }

    /// The F5/F6 question for `paths` with `dest` filled in (F5/F6, a drop); `source`: the
    /// panel whose marks go when it ran to the end.
    /// `switchable` adds "Move instead" / "Copy instead" (drops: Shift may be missed).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn copy_move_to(
        &mut self,
        kind: &'static str,
        paths: Vec<String>,
        cwd: String,
        names: Vec<String>,
        dest: String,
        source: Option<usize>,
        switchable: bool,
    ) {
        let verb = if kind == "copy" { "Copy" } else { "Move" };
        let other: &'static str = if kind == "copy" { "move" } else { "copy" };
        let mut buttons = vec![
            Btn::new("OK", Some("ok")),
            Btn {
                label: "F2 Queue".into(),
                value: Some("queue"),
                key: Some("F2"),
            },
        ];
        if switchable {
            let other_verb = if kind == "copy" { "Move" } else { "Copy" };
            buttons.push(Btn::new(&format!("{other_verb} instead"), Some("switch")));
        }
        buttons.push(Btn::new("Cancel", None));
        let mut spec = Spec::new(
            verb,
            vec![format!("{verb} {} to:", count_text(&names))],
            buttons,
        );
        spec.input = Some(display_location(&dest, &self.archives, None));
        self.ask(spec, move |app, ans| {
            let t = ans.text.trim();
            if ans.value.is_none() || t.is_empty() {
                return;
            }
            let target = real_location(t, &app.archives);
            if ans.value == Some("queue") {
                if let Some(a) = source {
                    app.panel_mut(a).clear_marks();
                }
                app.ops.next_seq += 1;
                let seq = app.ops.next_seq;
                app.ops.queued.push_back(Queued {
                    kind: kind.into(),
                    paths,
                    cwd,
                    target,
                    seq,
                });
                if !app.ops.queue_busy {
                    app.run_queue();
                }
                return;
            }
            let kind = if ans.value == Some("switch") {
                other
            } else {
                kind
            };
            app.transfer(kind, paths, cwd, target, source, false, |_, _| {});
        });
    }

    /// Copies or moves `paths` into `target` (no dialog).
    #[allow(clippy::too_many_arguments)]
    fn transfer(
        &mut self,
        kind: &str,
        paths: Vec<String>,
        cwd: String,
        target: String,
        source: Option<usize>,
        background: bool,
        then: impl FnOnce(&mut App, &JobDone) + 'static,
    ) {
        let req = if kind == "move" {
            JobRequest::Move {
                sources: paths,
                dest: target,
                cwd,
            }
        } else {
            JobRequest::Copy {
                sources: paths,
                dest: target,
                cwd,
            }
        };
        self.run_job(req, source, background, then);
    }

    /// The F2 queue: one transfer after the other, in the background.
    fn run_queue(&mut self) {
        let Some(q) = self.ops.queued.pop_front() else {
            self.ops.queue_busy = false;
            return;
        };
        self.ops.queue_busy = true;
        let kind = q.kind.clone();
        // The next item starts from `then`, also when a server connection is asked for first
        // and refused (`run_job_with`).
        self.transfer(&kind, q.paths, q.cwd, q.target, None, true, |app, _| {
            app.run_queue();
        });
    }

    // ------------------------------------------------------------------ F8

    pub(crate) fn delete_items(&mut self, to_trash: bool) {
        let Some((_, paths, names)) = self.sources() else {
            return;
        };
        let a = self.active;
        if self.refused_in_results(a, &names, fxfm_ui_model::results::ResultOp::Del) {
            return;
        }
        let location = self.panel_ref(a).location.clone();
        let remote = parse_remote(&location).is_some();
        let state = self.state.clone();
        std::thread::spawn(move || {
            // The backend always deletes permanently inside archives and on servers; the
            // question says so (and that a network share has no Trash).
            let in_archive = !remote && api::location_in_archive(&location);
            let on_network = if to_trash && !in_archive && !remote {
                api::count_on_network(&paths)
            } else {
                0
            };
            drop(state);
            crate::app::later(move |app| {
                let text = delete_confirm_text(
                    &location,
                    names.len(),
                    &DeleteOptions {
                        in_archive,
                        to_trash,
                        name: names.first().cloned(),
                        on_network,
                    },
                );
                // Nothing of it can be brought back from the Trash: the danger frame says so.
                let mut spec = Spec::new("Delete", vec![text], yes_no());
                spec.danger = !to_trash || in_archive || remote || on_network > 0;
                app.ask(spec, move |app, ans| {
                    if ans.value == Some("yes") {
                        app.run_job(
                            JobRequest::Delete { paths, to_trash },
                            Some(a),
                            false,
                            |_, _| {},
                        );
                    }
                });
            });
        });
    }

    // ------------------------------------------------------------------ F7, Shift+F4, rename

    /// F7 (`nested`: "a/b/c" allowed) or Shift+F4: creates it and puts the cursor on it.
    pub(crate) fn create_new(&mut self, folder: bool) {
        let a = self.active;
        let dir = self.panel_ref(a).location.clone();
        let (title, what) = if folder {
            ("New folder", "folder")
        } else {
            ("New file name", "file")
        };
        self.prompt(title, None, "", None, move |app, name| {
            let Some(name) = name else { return };
            if let Some(why) = new_name_error(&name, folder) {
                app.message("Error", &format!("Cannot create {what}: {why}"));
                return;
            }
            // Undo removes the new folders while they are empty: only the ones that did not exist.
            let first = first_component(&name).to_string();
            let created =
                folder && is_local_folder(&dir) && entry_named(app.panel_ref(a), &first).is_none();
            let state = app.state.clone();
            std::thread::spawn(move || {
                let r = if folder {
                    api::mkdir(&state, &dir, &name).map(|_| ())
                } else {
                    api::edit_new(&state, &dir, &name).map(|_| ())
                };
                crate::app::later(move |app| {
                    if let Err(e) = r {
                        app.message("Error", &format!("Cannot create {what}: {e}"));
                        return;
                    }
                    if created {
                        let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
                        let chain = (1..=parts.len())
                            .rev()
                            .map(|i| join_location(&dir, &parts[..i].join("/")))
                            .collect();
                        app.ops.undo_seq += 1;
                        app.ops.last_undo = Some(Undo {
                            what: format!("new folder \"{name}\""),
                            plan: UndoPlan {
                                moves: Vec::new(),
                                remove_dirs: chain,
                            },
                        });
                    }
                    app.refresh_with_cursor(a, &dir, Some(first));
                    app.refresh_all_but(a);
                });
            });
        });
    }

    /// F2 / Shift+F6: the cursor entry's name edited in place over its row (webview
    /// `renameInline`); a path moves it there, as F6 would.
    pub(crate) fn rename(&mut self) {
        let a = self.active;
        let p = self.panel_ref(a);
        let Some(name) = p.cursor_name().map(str::to_string) else {
            return;
        };
        let dir = p.location.clone();
        if let Some(ui) = self.ui.upgrade() {
            let t = slint::SharedString::from(name.as_str());
            if a == 0 {
                ui.set_left_rename_text(t);
            } else {
                ui.set_right_rename_text(t);
            }
        }
        self.ops.rename = Some(InlineRename { side: a, dir, name });
        self.quick_search_end();
        self.set_field(crate::fields::Field::Rename(a));
        self.focus_changed = true;
    }

    /// Closes the inline rename field without renaming.
    pub(crate) fn rename_close(&mut self) {
        if let Some(r) = self.ops.rename.take() {
            if self.field == crate::fields::Field::Rename(r.side) {
                self.set_field(crate::fields::Field::None);
            }
        }
    }

    /// A key in the inline rename field (before the field sees it); true when used.
    pub(crate) fn rename_key(&mut self, i: usize, text: &str, m: crate::keys::SlintMods) -> bool {
        let code = crate::keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        match code.as_deref() {
            Some("Escape") => self.rename_close(),
            Some("Enter") => {
                let Some(ui) = self.ui.upgrade() else {
                    return true;
                };
                let value = if i == 0 {
                    ui.get_left_rename_text()
                } else {
                    ui.get_right_rename_text()
                };
                self.rename_save(value.to_string());
            }
            // Tab stays in the field (webview).
            Some("Tab") => {}
            _ => return false,
        }
        true
    }

    /// Enter in the rename field: an invalid name keeps the field open with the reason in the
    /// message strip; anything else closes it and renames (or moves).
    fn rename_save(&mut self, value: String) {
        let Some(r) = self.ops.rename.as_ref() else {
            return;
        };
        let (a, dir, name) = (r.side, r.dir.clone(), r.name.clone());
        if let RenameDecision::Invalid { reason } = rename_decision(&name, value.trim(), Some(&dir))
        {
            self.show_error(format!("Cannot rename: {reason}"));
            return;
        }
        self.rename_close();
        self.rename_to(a, dir, name, value.trim().to_string());
    }

    fn rename_to(&mut self, a: usize, dir: String, name: String, value: String) {
        let app = self;
        {
            match rename_decision(&name, &value, Some(&dir)) {
                RenameDecision::Same => {}
                RenameDecision::Invalid { reason } => {
                    app.show_error(format!("Cannot rename: {reason}"));
                }
                RenameDecision::Move { target } => {
                    let req = JobRequest::Move {
                        sources: vec![join_location(&dir, &name)],
                        dest: target,
                        cwd: dir.clone(),
                    };
                    app.run_job(req, Some(a), false, |_, _| {});
                }
                RenameDecision::Rename { name: new } => {
                    let state = app.state.clone();
                    let path = join_location(&dir, &name);
                    std::thread::spawn(move || {
                        let r = api::rename(&state, &path, &new);
                        crate::app::later(move |app| {
                            if let Err(e) = r {
                                app.show_error(format!("Cannot rename: {e}"));
                                return;
                            }
                            if is_local_folder(&dir) {
                                app.ops.undo_seq += 1;
                                app.ops.last_undo = Some(Undo {
                                    what: format!("rename of \"{name}\""),
                                    plan: UndoPlan {
                                        moves: vec![(join_location(&dir, &new), path)],
                                        remove_dirs: Vec::new(),
                                    },
                                });
                            }
                            let p = app.panel_mut(a);
                            if p.location == dir && p.marked.remove(&name) {
                                p.marked.insert(new.clone());
                            }
                            app.refresh_with_cursor(a, &dir, Some(new));
                            app.refresh_all_but(a);
                        });
                    });
                }
            }
        }
    }

    /// F4: the cursor file in the editor (Options → Editor).
    pub(crate) fn edit(&mut self) {
        let p = self.panel_ref(self.active);
        let Some(e) = p.cursor_entry().filter(|e| !e.up && !e.entry.is_dir) else {
            return;
        };
        let name = vec![e.entry.name.clone()];
        if self.refused_in_results(self.active, &name, fxfm_ui_model::results::ResultOp::Edit) {
            return;
        }
        let p = self.panel_ref(self.active);
        let Some(e) = p.cursor_entry() else {
            return;
        };
        let path = e
            .path
            .clone()
            .unwrap_or_else(|| join_location(&p.location, &e.entry.name));
        let state = self.state.clone();
        std::thread::spawn(move || {
            if let Err(e) = api::edit_file(&state, &path) {
                crate::app::later(move |app| app.show_error(e));
            }
        });
    }

    // ------------------------------------------------------------------ undo

    /// Ctrl+Z: the last local move, Trash delete, rename or new folder goes back.
    pub(crate) fn undo_last(&mut self) {
        let Some(u) = self.ops.last_undo.as_ref() else {
            self.show_message("Nothing to undo".into());
            return;
        };
        let n = u.plan.moves.len() + u.plan.remove_dirs.len();
        let asked = self.ops.undo_seq;
        let lines = vec![
            format!("Undo the last {}?", u.what),
            format!("{n} item(s) go back where they were. Nothing is overwritten."),
        ];
        self.ask(Spec::new("Undo", lines, yes_no()), move |app, a| {
            if a.value != Some("yes") {
                return;
            }
            // Another operation finished while asking: its undo is not the one confirmed.
            if app.ops.undo_seq != asked {
                return app.show_message("Not undone: another operation finished meanwhile".into());
            }
            let Some(u) = app.ops.last_undo.take() else {
                return;
            };
            std::thread::spawn(move || {
                let res = api::undo_last(&u.plan);
                crate::app::later(move |app| {
                    app.refresh_all();
                    if res.failed.is_empty() {
                        app.show_message(format!("Undone: {}", u.what));
                    } else {
                        let mut text = format!("{} of {n} put back.", res.done);
                        for f in res.failed.iter().take(10) {
                            text.push('\n');
                            text.push_str(f);
                        }
                        app.message("Undo", &text);
                    }
                });
            });
        });
    }

    // ------------------------------------------------------------------ clipboard

    /// Copy names / Copy names with path: as text lines.
    pub(crate) fn copy_names(&mut self, full: bool) {
        let Some((_, paths, names)) = self.sources() else {
            return;
        };
        let lines: Vec<String> = if full {
            paths
                .iter()
                .map(|p| display_location(p, &self.archives, None))
                .collect()
        } else {
            names
        };
        let several = lines.len() > 1;
        let state = self.state.clone();
        std::thread::spawn(move || {
            clipboard::clipboard_write(&state.host, lines.join("\n"), &[]);
            crate::app::later(move |app| {
                let what = if full { "path" } else { "name" };
                let s = if several { "s" } else { "" };
                app.show_message(format!("Copied {what}{s} to the clipboard"));
            });
        });
    }

    /// Copy / Cut to the clipboard: Paste in a panel copies / moves them; local files also
    /// paste in Finder.
    pub(crate) fn clip_files(&mut self, kind: &'static str) {
        let Some((cwd, paths, names)) = self.sources() else {
            return;
        };
        let text = paths
            .iter()
            .map(|p| display_location(p, &self.archives, None))
            .collect::<Vec<_>>()
            .join("\n");
        let state = self.state.clone();
        std::thread::spawn(move || {
            let change = clipboard::clipboard_write(&state.host, text, &paths);
            crate::app::later(move |app| {
                app.ops.clip = Some(Clip {
                    kind: kind.into(),
                    paths,
                    cwd,
                    change,
                });
                let verb = if kind == "move" { "Cut" } else { "Copied" };
                app.show_message(format!("{verb} {} to the clipboard", count_text(&names)));
            });
        });
    }

    /// Paste into the active panel's folder (no dialog; conflicts are asked as in F5).
    pub(crate) fn paste_files(&mut self) {
        if fxfm_ui_model::location::is_search_location(&self.panel_ref(self.active).location) {
            self.show_message(fxfm_ui_model::paste::PASTE_NEEDS_FOLDER.into());
            return;
        }
        let state = self.state.clone();
        std::thread::spawn(move || {
            let board = clipboard::clipboard_files(&state.host);
            let board = fxfm_ui_model::paste::Board {
                change: board.change,
                files: board.files,
            };
            crate::app::later(move |app| app.paste_from(board));
        });
    }

    fn paste_from(&mut self, board: fxfm_ui_model::paste::Board) {
        let a = self.active;
        let Some(p) = paste_source(self.ops.clip.as_ref(), &board) else {
            self.show_message(NOTHING_TO_PASTE.into());
            return;
        };
        let here = self.panel_ref(a).location.clone();
        let (same, rest): (Vec<String>, Vec<String>) = p
            .paths
            .into_iter()
            .partition(|x| parent_location(x).as_deref() == Some(here.as_str()));
        if p.kind == "move" && rest.is_empty() {
            self.show_message(ALREADY_HERE.into());
            return;
        }
        let cwd = p.cwd.unwrap_or_else(|| here.clone());
        if p.kind == "move" {
            // Moved items are gone from where they were: a second Paste has nothing to move.
            self.ops.clip = None;
        }
        let copies = if p.kind == "copy" { same } else { Vec::new() };
        let kind = p.kind.clone();
        let after = move |app: &mut App, _: &JobDone| app.paste_copies(a, here, copies);
        if rest.is_empty() {
            after(self, &JobDone::default());
        } else {
            let target = self.panel_ref(a).location.clone();
            self.transfer(&kind, rest, cwd, target, None, false, after);
        }
    }

    /// Copied into their own folder: each gets Finder's "name copy".
    fn paste_copies(&mut self, a: usize, here: String, mut items: Vec<String>) {
        if items.is_empty() {
            return;
        }
        let x = items.remove(0);
        let p = self.panel_ref(a);
        // Every name in the folder, also hidden or filtered out ones.
        let taken: HashSet<String> = p
            .raw()
            .iter()
            .filter(|e| !e.up)
            .map(|e| e.entry.name.clone())
            .collect();
        let old = last_component(&x);
        let is_dir = entry_named(p, &old).is_some_and(|e| e.is_dir);
        let name = copy_name(&old, &taken, is_dir);
        let target = join_location(&here, &name);
        let cwd = here.clone();
        self.transfer(
            "copy",
            vec![x],
            cwd,
            target,
            None,
            false,
            move |app, done| {
                // Cancel (or a failure) stops the rest.
                if job_succeeded(done) {
                    app.paste_copies(a, here, items);
                }
            },
        );
    }

    // ------------------------------------------------------------------ marking

    /// Num+ / Num−: marks or unmarks by mask (remembered for the session).
    pub(crate) fn mark_by_mask(&mut self, on: bool) {
        let last = self.ops.last_mask.clone().unwrap_or_else(|| "*.*".into());
        let title = if on { "Select files" } else { "Unselect files" };
        self.prompt(title, None, &last, None, move |app, mask| {
            let Some(mask) = mask else { return };
            app.ops.last_mask = Some(mask.clone());
            let a = app.active;
            let dirs = app.panel_mut(a).mark_mask(&mask, on);
            for d in dirs {
                app.size_folder(a, d);
            }
        });
    }

    // ------------------------------------------------------------------ quit

    /// Exit: asks first while operations run or wait; a second Quit within a few seconds,
    /// while that question waits, quits without asking.
    pub(crate) fn exit(&mut self) {
        let running = self.ops.running();
        let waiting = self.ops.queued.len();
        let again = self
            .ops
            .quit_asked
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5));
        if running + waiting == 0 || again {
            self.quit_now();
            return;
        }
        // The question already waits (behind another dialog, or shown longer than 5 s).
        if self.ops.quit_asked.is_some() {
            return;
        }
        self.ops.quit_asked = Some(std::time::Instant::now());
        let first = if waiting > 0 {
            format!("{running} operation(s) still running, {waiting} queued.")
        } else {
            format!("{running} operation(s) still running.")
        };
        let lines = vec![
            first,
            "Quit and cancel them? Cancelled copies remove what they had written.".to_string(),
        ];
        let mut spec = Spec::new(
            "Quit fxfm",
            lines,
            vec![
                Btn::new("Quit", Some("quit")),
                Btn::new("Keep working", None),
            ],
        );
        spec.default = 1;
        self.ask(spec, |app, a| {
            // Answered: the next Quit asks again.
            app.ops.quit_asked = None;
            if a.value == Some("quit") {
                app.quit_now();
            }
        });
    }

    /// Cancels every operation and ends the event loop (main.rs waits for the cancels).
    fn quit_now(&mut self) {
        self.ops.queued.clear();
        let ids: Vec<u64> = self.ops.jobs.keys().copied().collect();
        for id in ids {
            api::cancel_job(&self.state, id);
        }
        let _ = slint::quit_event_loop();
    }
}

/// Offset of the first byte where two files differ (a shorter file differs at its end),
/// None when they are identical.
fn first_difference(a: &str, b: &str) -> std::io::Result<Option<u64>> {
    use std::io::Read;
    let mut fa = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(a)?);
    let mut fb = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    let mut at = 0u64;
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        let n = na.min(nb);
        if let Some(i) = ba[..n].iter().zip(&bb[..n]).position(|(x, y)| x != y) {
            return Ok(Some(at + i as u64));
        }
        if na != nb {
            return Ok(Some(at + n as u64));
        }
        if na == 0 {
            return Ok(None);
        }
        at += n as u64;
    }
    fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut got = 0;
        while got < buf.len() {
            match r.read(&mut buf[got..])? {
                0 => break,
                k => got += k,
            }
        }
        Ok(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn done_payloads() {
        let (d, e, u) = done_of(
            &json!({"job": 1, "summary": {"done": 2, "skipped": 0, "cancelled": false, "undo": [["/b/x", "/a/x"]]}}),
        );
        assert!(job_succeeded(&d));
        assert!(e.is_none());
        assert_eq!(u, vec![("/b/x".to_string(), "/a/x".to_string())]);
        let (d, e, _) =
            done_of(&json!({"job": 1, "error": {"kind": "intoItself", "message": "m"}}));
        assert!(!job_succeeded(&d));
        assert_eq!(e.unwrap().kind, "intoItself");
    }

    #[test]
    fn progress_and_texts() {
        let p = progress_of(&json!({"current": "a", "doneBytes": 5, "totalBytes": 10, "doneFiles": 1, "totalFiles": 2})).unwrap();
        assert_eq!((p.done_bytes, p.total_files), (5, 2));
        assert_eq!(ratio(5, 10), 0.5);
        assert_eq!(ratio(1, 0), 0.0);
        assert_eq!(count_text(&["x".into()]), "\"x\"");
        assert_eq!(count_text(&["x".into(), "y".into()]), "2 file(s)");
    }

    #[test]
    fn first_difference_finds_the_byte() {
        let dir = std::env::temp_dir().join(format!("fxfm-cmp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = |n: &str, d: &[u8]| {
            let p = dir.join(n);
            std::fs::write(&p, d).unwrap();
            p.to_string_lossy().into_owned()
        };
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut other = big.clone();
        other[150_001] ^= 1;
        let (a, b, c, d) = (
            w("a", &big),
            w("b", &big),
            w("c", &other),
            w("d", &big[..70_000]),
        );
        assert_eq!(super::first_difference(&a, &b).unwrap(), None);
        assert_eq!(super::first_difference(&a, &c).unwrap(), Some(150_001));
        assert_eq!(super::first_difference(&a, &d).unwrap(), Some(70_000));
        assert!(super::first_difference(&a, "/nonexistent/x").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
