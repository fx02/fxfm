//! The commands the UI calls (Tauri's `invoke` names), as plain functions on `AppState`.
//!
//! Most are blocking (disk, network, locks): a shell runs them off its UI thread. Events go to
//! the UI through `state.host`.

use crate::editwatch::PendingEdit;
use crate::jobs::JobRequest;
use crate::launch::{editor_command, terminal_command};
use crate::remote::{self, watch};
use crate::state::{lock, AppState};
use crate::translocation;
use fxfm_core::archive::split_location;
use fxfm_core::config::{
    restore_path, Colors, PanelState, SessionState, Settings, Side, SESSION_FILE, SETTINGS_FILE,
};
use fxfm_core::hotlist::{Hotlist, HOTLIST_FILE};
use fxfm_core::keymap::{command_ids, KeyCombo, Keymap, COMMANDS, KEYMAP_FILE};
use fxfm_core::listing::{Entry, ListError};
use fxfm_core::ops::{ConflictAnswer, ErrorAnswer};
use fxfm_core::remote::parse_remote;
use fxfm_core::storage::{self, DataLocation, StorageMode};
use fxfm_core::vfs;
use fxfm_core::viewer::{self, ViewContent};
use fxfm_core::volumes::{self, Volume};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub id: String,
    pub menu: String,
    pub title: String,
    pub available: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub mode: StorageMode,
    pub dir: String,
    /// `fxfm-data` beside the app (None without an app folder).
    pub portable_dir: Option<String>,
    /// Portable mode is possible: the folder beside the app is writable.
    pub portable_writable: bool,
    pub system_dir: String,
}

fn storage_info(state: &AppState, d: &DataLocation) -> StorageInfo {
    let folder = state.app_folder.as_deref();
    StorageInfo {
        mode: d.mode,
        dir: path_string(&d.dir),
        portable_dir: folder.map(|f| path_string(&f.join(storage::DATA_DIR_NAME))),
        portable_writable: folder.is_some_and(storage::is_writable_dir),
        system_dir: path_string(&state.system_dir),
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub home: String,
    pub user: String,
    pub version: String,
    pub session: SessionState,
    pub settings: Settings,
    pub keymap: BTreeMap<String, String>,
    pub commands: Vec<CommandInfo>,
    pub hotlist: Hotlist,
    pub storage: StorageInfo,
    pub system_conflicts: Vec<(String, String)>,
    pub translocated: bool,
    /// The real `fxfm.app` when translocated (for the `xattr` command).
    pub original_app: Option<String>,
    pub default_colors: Colors,
    /// Edited copies of archive files a previous session did not upload.
    pub pending_edits: Vec<PendingEdit>,
}

pub fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn keymap_bindings(k: &Keymap) -> BTreeMap<String, String> {
    serde_json::to_value(k)
        .and_then(serde_json::from_value)
        .unwrap_or_default()
}

/// Spawns `cmd` and reaps it in the background.
pub fn spawn_detached(mut cmd: Command) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Percent-encodes everything except RFC 3986 unreserved characters.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn restore_panel(p: Option<PanelState>, home: &Path) -> PanelState {
    match p {
        Some(p) => PanelState {
            location: path_string(&restore_path(&p.location, home)),
            cursor_name: p.cursor_name,
        },
        None => PanelState {
            location: path_string(home),
            cursor_name: None,
        },
    }
}

/// Same rules as `ops::rename`: one path component, not `.`/`..`.
fn valid_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0')
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Left => 0,
        Side::Right => 1,
    }
}

pub fn bootstrap(state: &AppState) -> Bootstrap {
    let home = &state.home;
    let data = lock(&state.data).clone();
    let mut session: SessionState = storage::load_json(&data.dir, SESSION_FILE);
    session.left = Some(restore_panel(session.left.take(), home));
    session.right = Some(restore_panel(session.right.take(), home));
    let keymap = lock(&state.keymap).clone();
    // Locked once, outside the struct literal: a guard taken in a field expression lives
    // until the end of the whole literal, so locking the same mutex twice in it deadlocks.
    let settings = lock(&state.settings).clone();
    let system_conflicts = keymap.system_conflicts(&settings.modifiers);
    Bootstrap {
        home: path_string(home),
        user: std::env::var("USER").unwrap_or_else(|_| "user".into()),
        version: fxfm_core::version().to_string(),
        session,
        settings,
        keymap: keymap_bindings(&keymap),
        commands: COMMANDS
            .iter()
            .map(|c| CommandInfo {
                id: c.id.into(),
                menu: c.menu.into(),
                title: c.title.into(),
                available: c.available,
            })
            .collect(),
        hotlist: lock(&state.hotlist).clone(),
        storage: storage_info(state, &data),
        system_conflicts,
        translocated: state.translocated,
        original_app: state
            .translocated
            .then(|| std::env::current_exe().ok())
            .flatten()
            .and_then(|exe| translocation::original_path(&exe))
            .map(|p| path_string(&p)),
        default_colors: Colors::default(),
        pending_edits: lock(&state.stale_edits).0.clone(),
    }
}

/// The entries of `location`; `unsorted`: in the file system's order (the panels sort
/// themselves by the TC sort modes).
pub fn list_dir(state: &AppState, location: &str, unsorted: bool) -> Result<Vec<Entry>, ListError> {
    let list = if unsorted {
        vfs::list_unsorted
    } else {
        vfs::list
    };
    watch(&state.host, &state.vfs, || list(&state.vfs, location))
}

pub fn list_volumes(state: &AppState) -> Vec<Volume> {
    volumes::list_volumes(&state.home)
}

pub fn nearest_existing(state: &AppState, location: &str) -> String {
    watch(&state.host, &state.vfs, || {
        vfs::nearest(&state.vfs, location, &state.home)
    })
}

/// Files and bytes below `location`. A new call for the same panel cancels that panel's
/// previous call.
pub fn dir_size(state: &AppState, location: &str, panel: Side) -> Result<(u64, u64), String> {
    let i = side_index(panel);
    let flag = Arc::new(AtomicBool::new(false));
    if let Some(old) = lock(&state.dir_size_cancel)[i].replace(flag.clone()) {
        old.store(true, Ordering::Relaxed);
    }
    let r = watch(&state.host, &state.vfs, || {
        vfs::dir_size(&state.vfs, location, &flag)
    });
    {
        let mut cur = lock(&state.dir_size_cancel);
        if cur[i].as_ref().is_some_and(|c| Arc::ptr_eq(c, &flag)) {
            cur[i] = None;
        }
    }
    r.map_err(|e| e.to_string())
}

/// Remembers the UI's current session in memory (cheap; called on every change).
pub fn set_session(state: &AppState, session: SessionState) {
    *lock(&state.pending_session) = Some(session);
}

pub fn save_session(state: &AppState, session: SessionState) -> Result<(), String> {
    let data = lock(&state.data);
    storage::save_json(&data.dir, SESSION_FILE, &session).map_err(|e| e.to_string())?;
    let mut pending = lock(&state.pending_session);
    if pending.as_ref() == Some(&session) {
        *pending = None;
    }
    Ok(())
}

/// Writes the pending session (if any) to `dir`; returns whether it wrote.
fn flush_pending(pending: &Mutex<Option<SessionState>>, dir: &Path) -> std::io::Result<bool> {
    let Some(session) = lock(pending).take() else {
        return Ok(false);
    };
    storage::save_json(dir, SESSION_FILE, &session)?;
    Ok(true)
}

/// Called on exit: persists the latest session the UI reported.
pub fn flush_session(state: &AppState) {
    let dir = lock(&state.data).dir.clone();
    if let Err(e) = flush_pending(&state.pending_session, &dir) {
        eprintln!("fxfm: saving session on exit: {e}");
    }
}

/// Saves the settings; returns the system conflicts of the keymap under the (maybe changed)
/// Alt/Ctrl mapping. A changed mapping tells the host (menu titles show the keys).
pub fn save_settings(
    state: &AppState,
    mut settings: Settings,
) -> Result<Vec<(String, String)>, String> {
    let mods = settings.modifiers;
    let (changed, search) = {
        // Held while saving, as before: a storage move waits for it.
        let data = lock(&state.data);
        let mut cur = lock(&state.settings);
        // The backend keeps this list; the UI's copy may be older.
        settings.keymap_commands = cur.keymap_commands.clone();
        // Once asked, the index choice never goes back to "not asked" (`search_build`
        // sets it in the backend; the UI's copy may be older).
        if settings.search.index.is_none() {
            settings.search.index = cur.search.index;
        }
        storage::save_json(&data.dir, SETTINGS_FILE, &settings).map_err(|e| e.to_string())?;
        state.audio.set_output(settings.audio_output.clone());
        state.audio.set_volume(settings.audio_volume);
        let changed = cur.modifiers != mods;
        let search = settings.search.clone();
        *cur = settings;
        (changed, search)
    };
    // After the data and settings locks are released: turning the index off waits for the
    // index write lock.
    state.search.apply_settings(&search);
    let keymap = lock(&state.keymap).clone();
    if changed {
        state.host.keys_changed(&keymap, &mods);
    }
    Ok(keymap.system_conflicts(&mods))
}

pub fn save_hotlist(state: &AppState, hotlist: Hotlist) -> Result<(), String> {
    let data = lock(&state.data);
    storage::save_json(&data.dir, HOTLIST_FILE, &hotlist).map_err(|e| e.to_string())?;
    *lock(&state.hotlist) = hotlist;
    Ok(())
}

/// Records that the saved keymap knows every current command (`Settings::keymap_commands`),
/// so a key the user removed is not added back as a new default at the next start.
fn record_keymap_commands(state: &AppState, dir: &Path) {
    let ids = command_ids();
    let mut settings = lock(&state.settings);
    if settings.keymap_commands.as_ref() == Some(&ids) {
        return;
    }
    settings.keymap_commands = Some(ids);
    if let Err(e) = storage::save_json(dir, SETTINGS_FILE, &*settings) {
        eprintln!("fxfm: saving settings: {e}");
    }
}

/// Replaces all bindings (unparsable combos and unknown commands are dropped);
/// returns the new system conflicts.
pub fn save_keymap(
    state: &AppState,
    bindings: &BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, String> {
    let mut keymap = Keymap::default();
    for (combo, cmd) in bindings {
        match combo.parse::<KeyCombo>() {
            Ok(c) if COMMANDS.iter().any(|d| d.id == cmd) => {
                keymap.bind(&c, cmd);
            }
            _ => eprintln!("fxfm: keymap: dropping {combo:?} -> {cmd:?}"),
        }
    }
    let dir = lock(&state.data).dir.clone();
    storage::save_json(&dir, KEYMAP_FILE, &keymap).map_err(|e| e.to_string())?;
    record_keymap_commands(state, &dir);
    let mods = lock(&state.settings).modifiers;
    // Menu titles show the keys; no lock is held while the host rebuilds them.
    state.host.keys_changed(&keymap, &mods);
    let conflicts = keymap.system_conflicts(&mods);
    *lock(&state.keymap) = keymap;
    Ok(conflicts)
}

pub fn reset_keymap(state: &AppState) -> Result<BTreeMap<String, String>, String> {
    let keymap = Keymap::defaults();
    let dir = lock(&state.data).dir.clone();
    storage::save_json(&dir, KEYMAP_FILE, &keymap).map_err(|e| e.to_string())?;
    record_keymap_commands(state, &dir);
    let out = keymap_bindings(&keymap);
    let mods = lock(&state.settings).modifiers;
    state.host.keys_changed(&keymap, &mods);
    *lock(&state.keymap) = keymap;
    Ok(out)
}

/// `StorageInfo` plus what happened to the saved server passwords.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StorageChange {
    #[serde(flatten)]
    pub info: StorageInfo,
    /// Saved passwords and passphrases that moved with the data.
    pub moved_secrets: usize,
    /// Confirmation for the user (empty when nothing changed).
    pub message: String,
}

/// Moves the data folder and the saved passwords (see `remote::change_storage`): to System
/// needs the vault unlocked (or `master`), to Portable needs `master` for the new vault.
pub fn set_storage_mode(
    state: &AppState,
    mode: StorageMode,
    master: Option<String>,
) -> Result<StorageChange, String> {
    let mut data = lock(&state.data);
    let changed = data.mode != mode;
    let (to, n) = remote::change_storage(
        &state.remote,
        &data,
        mode,
        master,
        state.app_folder.as_deref(),
        &state.system_dir,
    )?;
    *data = to;
    state.search.set_data_dir(&data.dir);
    let message = match (changed, mode) {
        (false, _) => String::new(),
        (true, StorageMode::System) => {
            format!("Settings moved. {n} saved password(s) moved to the system keychain.")
        }
        (true, StorageMode::Portable) => {
            format!("Settings moved. {n} saved password(s) moved to the encrypted password file.")
        }
    };
    Ok(StorageChange {
        info: storage_info(state, &data),
        moved_secrets: n,
        message,
    })
}

/// Starts a copy/move/delete/pack… job; returns its id (events: `job://…`). Returns at once.
pub fn start_job(state: &AppState, req: JobRequest) -> u64 {
    state.jobs.start(state.host.clone(), state.vfs.clone(), req)
}

pub fn answer_conflict(state: &AppState, job: u64, answer: ConflictAnswer) {
    if let Some(b) = state.jobs.get(job) {
        b.answer_conflict(answer);
    }
}

pub fn answer_error(state: &AppState, job: u64, answer: ErrorAnswer) {
    if let Some(b) = state.jobs.get(job) {
        b.answer_error(answer);
    }
}

pub fn cancel_job(state: &AppState, job: u64) {
    if let Some(b) = state.jobs.get(job) {
        b.cancel();
    }
}

pub fn mkdir(state: &AppState, parent: &str, name: &str) -> Result<String, String> {
    watch(&state.host, &state.vfs, || {
        vfs::mkdir(&state.vfs, parent, name)
    })
}

pub fn rename(state: &AppState, path: &str, new_name: &str) -> Result<String, String> {
    watch(&state.host, &state.vfs, || {
        vfs::rename(&state.vfs, path, new_name)
    })
}

/// One multi-rename result for the UI: the item's path now, or why it was not renamed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiRenameResult {
    pub path: Option<String>,
    pub error: Option<String>,
}

/// Multi-rename (Ctrl+M) of local items; each keeps its folder.
pub fn multi_rename(
    items: &[fxfm_core::multirename::RenameItem],
) -> Result<Vec<MultiRenameResult>, String> {
    if let Some(it) = items.iter().find(|it| {
        let p = it.path.to_string_lossy();
        !p.starts_with('/') || parse_remote(&p).is_some() || split_location(&p).is_some()
    }) {
        return Err(format!(
            "Multi-rename works on local files only: {}",
            it.path.display()
        ));
    }
    Ok(fxfm_core::multirename::multi_rename(items)
        .into_iter()
        .map(|r| match r {
            Ok(p) => MultiRenameResult {
                path: Some(p.to_string_lossy().into_owned()),
                error: None,
            },
            Err(e) => MultiRenameResult {
                path: None,
                error: Some(e),
            },
        })
        .collect())
}

pub fn view_content(path: &str) -> Result<ViewContent, String> {
    viewer::read_for_view(Path::new(path)).map_err(|e| e.to_string())
}

pub fn view_text_as(path: &str, encoding: &str) -> Result<ViewContent, String> {
    viewer::read_text_as(Path::new(path), encoding).map_err(|e| e.to_string())
}

/// Quick Look: `qlmanage -p` on macOS, GNOME's previewer on Linux when present. False when
/// nothing was started (the shell then opens the file with its default app).
pub fn quick_look(path: &str) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("qlmanage");
        cmd.arg("-p")
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        spawn_detached(cmd).map(|()| true)
    }
    #[cfg(target_os = "linux")]
    return Ok(crate::openwith::native::preview(path));
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Ok(false)
    }
}

/// Remembers the password of an archive (the path comes from the "password required" error).
pub fn set_archive_password(state: &AppState, archive: &str, password: String) {
    state.vfs.set_password(Path::new(archive), password);
}

/// True when `location` is an archive root or a folder inside an archive (the archive must be a
/// regular file; a real folder named `x.zip` is not).
pub fn location_in_archive(location: &str) -> bool {
    fxfm_core::archive::split_location(location).is_some()
}

/// Search results in a panel: the `paths` that still exist, in order: local paths by
/// `symlink_metadata` (a dangling link counts), archive entries while the archive file exists,
/// server paths as they are (never checked: no connection is opened for this).
pub fn paths_exist(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .filter(|p| match vfs::parse(p) {
            vfs::Loc::Local(path) => std::fs::symlink_metadata(path).is_ok(),
            // `parse` only gives an archive location while the archive is a regular file.
            vfs::Loc::Archive(_) | vfs::Loc::Remote(_) => true,
        })
        .collect()
}

/// How many of the local `paths` are on a network volume (no Trash: F8 deletes them
/// permanently). Blocking: asking a share that went away blocks.
pub fn count_on_network(paths: &[String]) -> usize {
    paths
        .iter()
        .filter(|p| p.starts_with('/'))
        .filter(|p| fxfm_core::volumes::on_network_volume(std::path::Path::new(p)))
        .count()
}

/// Inside an archive (not the archive file itself).
fn in_archive(loc: &str) -> bool {
    split_location(loc).is_some_and(|a| !a.inner.is_empty())
}

/// Opening the file needs a local copy: inside an archive or on a server.
pub fn needs_copy(loc: &str) -> bool {
    in_archive(loc) || parse_remote(loc).is_some()
}

/// The local copy of `path` (F3, open with default app); copies of server files are
/// removed when their connection is closed. A local path is itself.
pub fn view_copy(state: &AppState, path: &str) -> Result<PathBuf, String> {
    let local = watch(&state.host, &state.vfs, || {
        vfs::materialize(&state.vfs, path, "view")
    })?;
    state.remote.record_view(path, &local);
    Ok(local)
}

/// F4. A file inside an archive or on a server is copied into `edit-<n>/` and watched;
/// changes are offered for upload (`edit://changed`). F4 again on the same file reopens
/// that copy.
pub fn edit_file(state: &AppState, path: &str) -> Result<(), String> {
    let local = if needs_copy(path) {
        watch(&state.host, &state.vfs, || edit_copy(state, path))?
    } else {
        PathBuf::from(path)
    };
    let editor = lock(&state.settings).editor.clone();
    spawn_detached(editor_command(&editor, &local))
}

/// Ctrl+PgDn on a local file or a file inside an archive, with any name: when its content is
/// an archive fxfm reads, its location can be entered from now on. `Ok(false)`: not such an
/// archive.
pub fn open_archive_by_content(state: &AppState, path: &str) -> Result<bool, String> {
    fxfm_core::vfs::open_by_content(&state.vfs, path)
}

/// Enter on an archive on a server: downloads it as a tracked F4 copy (changes made inside
/// are offered for upload back, `edit://changed`) and returns the local path to enter.
/// `by_content` (Ctrl+PgDn): any name; the copy must hold an archive fxfm reads.
pub fn open_remote_archive(
    state: &AppState,
    location: &str,
    by_content: bool,
) -> Result<String, String> {
    if parse_remote(location).is_none()
        || !by_content && fxfm_core::archive::ArchiveKind::from_name(location).is_none()
    {
        return Err(format!("not an archive on a server: {location}"));
    }
    lock(&DOWNLOADS_STOPPED).remove(location);
    let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut progress = |done: u64, total: u64| {
        if last.elapsed() >= std::time::Duration::from_millis(150) {
            last = std::time::Instant::now();
            state.host.emit(
                "download://progress",
                serde_json::json!({ "location": location, "done": done, "total": total }),
            );
        }
        !lock(&DOWNLOADS_STOPPED).contains(location)
    };
    let before = state.edits.newest_id(location);
    let opened = watch(&state.host, &state.vfs, || {
        state
            .edits
            .open_for_edit_with(&state.vfs, location, &mut progress)
    });
    lock(&DOWNLOADS_STOPPED).remove(location);
    let (id, local) = opened?;
    if by_content
        && fxfm_core::archive::open_by_content(&local)
            .map_err(|e| e.to_string())?
            .is_none()
    {
        // Not an archive: a copy made just now is dropped again; one an F4 editor already
        // had (returned as it was) stays.
        if Some(id) != before {
            state.edits.forget_fresh(&state.vfs, id);
        }
        return Err(NOT_AN_ARCHIVE.into());
    }
    Ok(path_string(&local))
}

/// `open_remote_archive` by content on a file that holds no archive fxfm reads.
pub const NOT_AN_ARCHIVE: &str = "not an archive fxfm can open";

/// Locations whose `open_remote_archive` download the UI cancelled.
static DOWNLOADS_STOPPED: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Stops the running `open_remote_archive` download of `location`.
pub fn cancel_download(location: String) {
    lock(&DOWNLOADS_STOPPED).insert(location);
}

/// The watched local copy of archive or server file `location` (see
/// `EditWatch::open_for_edit`).
fn edit_copy(state: &AppState, location: &str) -> Result<PathBuf, String> {
    state
        .edits
        .open_for_edit(&state.vfs, location)
        .map(|(_, local)| local)
}

/// Uploads the edited copy `id` back into its archive or to its server; returns the job id
/// (the UI confirms with `edit_confirm` once the job ends). Without `force`, a source
/// changed since the copy was made gives `conflict: …` and no job.
pub fn upload_back(state: &AppState, id: u64, force: bool) -> Result<u64, String> {
    let (target, local) = watch(&state.host, &state.vfs, || {
        state.edits.prepare_upload(&state.vfs, id, force)
    })?;
    let req = JobRequest::Upload {
        local: path_string(&local),
        target,
    };
    Ok(start_job(state, req))
}

pub fn edit_confirm(state: &AppState, id: u64, uploaded: bool) {
    watch(&state.host, &state.vfs, || {
        state.edits.confirm_upload(&state.vfs, id, uploaded)
    });
}

/// Ctrl+Z: puts the last local operation's items back (fxfm_core::undo).
pub fn undo_last(plan: &fxfm_core::undo::UndoPlan) -> fxfm_core::undo::UndoResult {
    fxfm_core::undo::undo(plan)
}

/// Discard in the startup dialog of the previous sessions' not uploaded edits: their
/// copies go to the Trash (never deleted permanently), then their emptied temp folders.
pub fn discard_pending_edits(state: &AppState) -> Result<(), String> {
    let (edits, dirs) = std::mem::take(&mut *lock(&state.stale_edits));
    crate::editwatch::discard_pending(&edits, &dirs, &|p| fxfm_core::ops::trash(p).map(|_| ()))
}

/// Shows `path` selected in Finder; elsewhere returns the folder for the shell to open.
pub fn reveal_file(path: &str) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("open");
        c.arg("-R").arg(path);
        spawn_detached(c).map(|()| None)
    }
    #[cfg(not(target_os = "macos"))]
    Ok(Some(
        Path::new(path)
            .parent()
            .map_or_else(|| path.to_string(), path_string),
    ))
}

/// Creates `dir/name` (empty) unless it exists, then opens it in the editor.
pub fn edit_new(state: &AppState, dir: &str, name: &str) -> Result<String, String> {
    if !valid_file_name(name) {
        return Err(format!("invalid name '{name}'"));
    }
    if split_location(dir).is_some() {
        return Err("Shift+F4 is not available inside archives".into());
    }
    if parse_remote(dir).is_some() {
        return Err("Shift+F4 is not available on servers".into());
    }
    let path: PathBuf = Path::new(dir).join(name);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let editor = lock(&state.settings).editor.clone();
    spawn_detached(editor_command(&editor, &path))?;
    Ok(path_string(&path))
}

pub fn run_in_terminal(state: &AppState, dir: &str, command: &str) -> Result<(), String> {
    spawn_detached(terminal_command(
        &vfs::local_dir_for(dir, &state.home),
        command,
    ))
}

pub fn open_fda_settings() -> Result<(), String> {
    let mut c = Command::new("open");
    c.arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles");
    spawn_detached(c)
}

pub fn open_keyboard_settings() -> Result<(), String> {
    let mut c = Command::new("open");
    c.arg("x-apple.systempreferences:com.apple.Keyboard-Settings.extension");
    spawn_detached(c)
}

#[cfg(test)]
mod tests {
    #[test]
    fn archive_location_needs_a_real_archive_file() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("d.zip")).unwrap();
        std::fs::create_dir(t.path().join("plain")).unwrap();
        std::fs::write(t.path().join("a.zip"), b"x").unwrap();
        let p = |n: &str| t.path().join(n).to_str().unwrap().to_string();
        assert!(!location_in_archive(&p("d.zip")));
        assert!(location_in_archive(&p("a.zip")));
        assert!(location_in_archive(&p("a.zip/sub")));
        assert!(!location_in_archive(&p("plain")));
    }

    use super::*;

    #[test]
    fn edit_new_name_validation() {
        for bad in ["", ".", "..", "a/b", "/abs", "/", "x\0y"] {
            assert!(!valid_file_name(bad), "{bad:?} must be rejected");
        }
        for ok in ["a.txt", ".hidden", "..x", "with space"] {
            assert!(valid_file_name(ok), "{ok:?} must be accepted");
        }
    }

    #[test]
    fn flush_pending_writes_latest_session_once() {
        let dir = std::env::temp_dir().join(format!("fxfm-flush-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = SessionState {
            left: Some(PanelState {
                location: "/tmp".into(),
                cursor_name: Some("x.txt".into()),
            }),
            ..SessionState::default()
        };
        let pending = Mutex::new(Some(session.clone()));
        assert!(flush_pending(&pending, &dir).unwrap());
        let back: SessionState = storage::load_json(&dir, SESSION_FILE);
        assert_eq!(back, session);
        assert!(pending.lock().unwrap().is_none());
        assert!(!flush_pending(&pending, &dir).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn paths_exist_keeps_existing_and_archive_entries() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), b"x").unwrap();
        std::fs::create_dir(t.path().join("dir")).unwrap();
        std::fs::write(t.path().join("pack.zip"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(t.path().join("nowhere"), t.path().join("dangling")).unwrap();
        let p = |n: &str| t.path().join(n).to_str().unwrap().to_string();
        let mut asked = vec![
            p("a.txt"),
            p("missing.txt"),
            p("dir"),
            p("pack.zip/docs/inner.txt"),
            p("gone.zip/inner.txt"),
            "sftp://server/x.txt".to_string(),
        ];
        let mut want = vec![
            p("a.txt"),
            p("dir"),
            p("pack.zip/docs/inner.txt"),
            "sftp://server/x.txt".to_string(),
        ];
        #[cfg(unix)]
        {
            // A dangling link is still an entry in its folder.
            asked.push(p("dangling"));
            want.push(p("dangling"));
        }
        assert_eq!(paths_exist(asked.clone()), want);
        // The archive file goes: its entries go with it.
        std::fs::remove_file(t.path().join("pack.zip")).unwrap();
        assert!(!paths_exist(asked).contains(&p("pack.zip/docs/inner.txt")));
    }

    #[test]
    fn url_encode_escapes_reserved() {
        assert_eq!(url_encode("/a b/č&x.txt"), "%2Fa%20b%2F%C4%8D%26x.txt");
    }
}
