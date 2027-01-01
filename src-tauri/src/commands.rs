//! Tauri commands (the JS `invoke` names): thin wrappers over `fxfm_backend`. Blocking work
//! runs on Tauri's blocking pool so a dead mount cannot freeze the UI; windows, the asset
//! protocol scope and the opener plugin are Tauri's and stay here.

use crate::Shared;
use fxfm_backend::api::{
    self, path_string, url_encode, Bootstrap, MultiRenameResult, StorageChange,
};
use fxfm_backend::audio::{OutputDevice, Started};
use fxfm_backend::branchview::BranchList;
use fxfm_backend::clipboard::Board;
use fxfm_backend::dirwatch::PanelWatch;
use fxfm_backend::jobs::JobRequest;
use fxfm_backend::openwith::App;
use fxfm_backend::remote::{
    ConnectReply, ConnectRequest, ConnectionInfo, MasterStatus, SecretKind, SecretSetError,
    SmbShare,
};
use fxfm_backend::search::{SearchReq, Status};
use fxfm_backend::smb::{ShareLink, ShareName, SmbHost};
use fxfm_backend::state::lock;
use fxfm_backend::stats::Stats;
use fxfm_core::config::{SessionState, Settings, Side};
use fxfm_core::hotlist::Hotlist;
use fxfm_core::listing::{Entry, ListError};
use fxfm_core::ops::{ConflictAnswer, ErrorAnswer};
use fxfm_core::remote::parse_remote;
use fxfm_core::servers::ServerList;
use fxfm_core::storage::StorageMode;
use fxfm_core::sync::Row;
use fxfm_core::viewer::ViewContent;
use fxfm_core::volumes::Volume;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

/// Runs blocking I/O off the main thread and the async workers, so a dead
/// mount cannot freeze the UI.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

/// Runs `f` with the app state on the blocking pool.
async fn with<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&fxfm_backend::state::AppState) -> T + Send + 'static,
) -> Result<T, String> {
    blocking(move || f(&app.state::<Shared>())).await
}

// ------------------------------------------------------------------ app, panels, settings

#[tauri::command]
pub async fn bootstrap(app: AppHandle) -> Result<Bootstrap, String> {
    with(app, api::bootstrap).await
}

#[tauri::command]
pub async fn list_dir(
    app: AppHandle,
    location: String,
    unsorted: Option<bool>,
) -> Result<Vec<Entry>, ListError> {
    let loc = location.clone();
    with(app, move |s| {
        api::list_dir(s, &location, unsorted == Some(true))
    })
    .await
    .unwrap_or(Err(ListError::Io(loc)))
}

#[tauri::command]
pub async fn list_volumes(app: AppHandle) -> Result<Vec<Volume>, String> {
    with(app, api::list_volumes).await
}

#[tauri::command]
pub async fn nearest_existing(app: AppHandle, location: String) -> Result<String, String> {
    with(app, move |s| api::nearest_existing(s, &location)).await
}

#[tauri::command]
pub async fn dir_size(app: AppHandle, location: String, panel: Side) -> Result<(u64, u64), String> {
    with(app, move |s| api::dir_size(s, &location, panel)).await?
}

#[tauri::command]
pub fn watch_panel_folder(
    app: AppHandle,
    watch: State<'_, PanelWatch>,
    side: String,
    location: Option<String>,
) -> Result<(), String> {
    watch.watch_panel_folder(&app.state::<Shared>().host, &side, location)
}

#[tauri::command]
pub fn set_session(state: State<'_, Shared>, session: SessionState) {
    api::set_session(&state, session);
}

#[tauri::command]
pub async fn save_session(app: AppHandle, session: SessionState) -> Result<(), String> {
    with(app, move |s| api::save_session(s, session)).await?
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    settings: Settings,
) -> Result<Vec<(String, String)>, String> {
    with(app, move |s| api::save_settings(s, settings)).await?
}

#[tauri::command]
pub async fn save_hotlist(app: AppHandle, hotlist: Hotlist) -> Result<(), String> {
    with(app, move |s| api::save_hotlist(s, hotlist)).await?
}

#[tauri::command]
pub async fn save_keymap(
    app: AppHandle,
    bindings: BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, String> {
    with(app, move |s| api::save_keymap(s, &bindings)).await?
}

#[tauri::command]
pub async fn reset_keymap(app: AppHandle) -> Result<BTreeMap<String, String>, String> {
    with(app, api::reset_keymap).await?
}

#[tauri::command]
pub async fn set_storage_mode(
    app: AppHandle,
    mode: StorageMode,
    master: Option<String>,
) -> Result<StorageChange, String> {
    with(app, move |s| api::set_storage_mode(s, mode, master)).await?
}

#[tauri::command]
pub async fn app_stats(app: AppHandle) -> Result<Stats, String> {
    with(app, fxfm_backend::stats::app_stats).await
}

#[tauri::command]
pub fn fixed_fonts() -> Vec<String> {
    // Sync: runs on the main thread, where AppKit's font manager lives.
    fxfm_backend::fonts::fixed_fonts()
}

#[tauri::command]
pub async fn file_icons(app: AppHandle, keys: Vec<String>) -> HashMap<String, String> {
    with(app, move |s| fxfm_backend::icons::file_icons(&s.host, keys))
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub fn fix_quarantine(app: AppHandle) -> Result<(), String> {
    fxfm_backend::translocation::fix_quarantine()?;
    app.exit(0);
    Ok(())
}

// ------------------------------------------------------------------ operations

#[tauri::command]
pub fn start_job(state: State<'_, Shared>, req: JobRequest) -> u64 {
    api::start_job(&state, req)
}

#[tauri::command]
pub fn answer_conflict(state: State<'_, Shared>, job: u64, answer: ConflictAnswer) {
    api::answer_conflict(&state, job, answer);
}

#[tauri::command]
pub fn answer_error(state: State<'_, Shared>, job: u64, answer: ErrorAnswer) {
    api::answer_error(&state, job, answer);
}

#[tauri::command]
pub fn cancel_job(state: State<'_, Shared>, job: u64) {
    api::cancel_job(&state, job);
}

#[tauri::command]
pub async fn mkdir(app: AppHandle, parent: String, name: String) -> Result<String, String> {
    with(app, move |s| api::mkdir(s, &parent, &name)).await?
}

#[tauri::command]
pub async fn rename(app: AppHandle, path: String, new_name: String) -> Result<String, String> {
    with(app, move |s| api::rename(s, &path, &new_name)).await?
}

#[tauri::command]
pub async fn multi_rename(
    items: Vec<fxfm_core::multirename::RenameItem>,
) -> Result<Vec<MultiRenameResult>, String> {
    blocking(move || api::multi_rename(&items)).await?
}

#[tauri::command]
pub async fn undo_last(
    plan: fxfm_core::undo::UndoPlan,
) -> Result<fxfm_core::undo::UndoResult, String> {
    blocking(move || api::undo_last(&plan)).await
}

#[tauri::command]
pub fn set_archive_password(state: State<'_, Shared>, archive: String, password: String) {
    api::set_archive_password(&state, &archive, password);
}

#[tauri::command]
pub fn location_in_archive(location: String) -> bool {
    api::location_in_archive(&location)
}

#[tauri::command]
pub async fn paths_exist(paths: Vec<String>) -> Result<Vec<String>, String> {
    blocking(move || api::paths_exist(paths)).await
}

#[tauri::command]
pub async fn count_on_network(paths: Vec<String>) -> usize {
    blocking(move || api::count_on_network(&paths))
        .await
        .unwrap_or(0)
}

#[tauri::command]
pub async fn sync_compare(
    app: AppHandle,
    left: String,
    right: String,
    subdirs: bool,
    ignore_dates: bool,
    by_content: bool,
) -> Result<Vec<Row>, String> {
    with(app, move |s| {
        fxfm_backend::dirsync::sync_compare(s, left, right, subdirs, ignore_dates, by_content)
    })
    .await?
}

#[tauri::command]
pub fn sync_cancel() {
    fxfm_backend::dirsync::sync_cancel();
}

#[tauri::command]
pub async fn branch_list(app: AppHandle, location: String) -> Result<BranchList, String> {
    with(app, move |s| {
        fxfm_backend::branchview::branch_list(s, location)
    })
    .await?
}

#[tauri::command]
pub fn branch_cancel() {
    fxfm_backend::branchview::branch_cancel();
}

// ------------------------------------------------------------------ viewing, editing, opening

#[tauri::command]
pub async fn view_content(path: String) -> Result<ViewContent, String> {
    blocking(move || api::view_content(&path)).await?
}

#[tauri::command]
pub async fn view_text_as(path: String, encoding: String) -> Result<ViewContent, String> {
    blocking(move || api::view_text_as(&path, &encoding)).await?
}

/// Quick Look, else the default app.
#[tauri::command]
pub async fn quick_look(app: AppHandle, path: String) -> Result<(), String> {
    let p = path.clone();
    if blocking(move || api::quick_look(&p)).await?? {
        return Ok(());
    }
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Opens a viewer window `viewer-<n>` on `viewer.html?path=<local path>`; the title is the
/// original location (the full one inside an archive or on a server). Async: creating a
/// window from a sync command can deadlock.
#[tauri::command]
pub async fn open_viewer(
    app: AppHandle,
    state: State<'_, Shared>,
    path: String,
) -> Result<(), String> {
    let loc = path.clone();
    let local = with(app.clone(), move |s| api::view_copy(s, &loc)).await??;
    // The page may load only the viewed file through the asset protocol (images, PDFs); the
    // scope starts empty (tauri.conf.json), so nothing else on disk is reachable from a page.
    app.asset_protocol_scope()
        .allow_file(&local)
        .map_err(|e| e.to_string())?;
    let n = state.viewer_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let title = if api::needs_copy(&path) {
        path.clone()
    } else {
        Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone())
    };
    // The viewer maps Alt/Ctrl like the main window (as of opening).
    let mods = serde_json::to_value(lock(&state.settings).modifiers).map_err(|e| e.to_string())?;
    let key = |k: &str| mods[k].as_str().unwrap_or_default().to_string();
    // A copy (from an archive or a server) shows its original location; `from` tells the
    // viewer which of the copy's file times still mean something.
    let copy = if !api::needs_copy(&path) {
        String::new()
    } else {
        let from = if parse_remote(&path).is_some() {
            "server"
        } else {
            "archive"
        };
        format!("&shown={}&from={from}", url_encode(&path))
    };
    let url = format!(
        "viewer.html?path={}&alt={}&ctrl={}{copy}",
        url_encode(&path_string(&local)),
        key("alt"),
        key("ctrl")
    );
    WebviewWindowBuilder::new(&app, format!("viewer-{n}"), WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(1000.0, 700.0)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn open_default(app: AppHandle, path: String) -> Result<(), String> {
    let local = with(app.clone(), move |s| api::view_copy(s, &path)).await??;
    app.opener()
        .open_path(path_string(&local), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Shows `path` in Finder (selected); elsewhere opens its folder.
#[tauri::command]
pub fn reveal_file(app: AppHandle, path: String) -> Result<(), String> {
    match api::reveal_file(&path)? {
        None => Ok(()),
        Some(dir) => app
            .opener()
            .open_path(dir, None::<&str>)
            .map_err(|e| e.to_string()),
    }
}

#[tauri::command]
pub async fn edit_file(app: AppHandle, path: String) -> Result<(), String> {
    with(app, move |s| api::edit_file(s, &path)).await?
}

#[tauri::command]
pub async fn edit_new(app: AppHandle, dir: String, name: String) -> Result<String, String> {
    with(app, move |s| api::edit_new(s, &dir, &name)).await?
}

#[tauri::command]
pub async fn open_remote_archive(app: AppHandle, location: String) -> Result<String, String> {
    with(app, move |s| api::open_remote_archive(s, &location, false)).await?
}

#[tauri::command]
pub fn cancel_download(location: String) {
    api::cancel_download(location);
}

#[tauri::command]
pub async fn upload_back(app: AppHandle, id: u64, force: Option<bool>) -> Result<u64, String> {
    with(app, move |s| {
        api::upload_back(s, id, force.unwrap_or(false))
    })
    .await?
}

#[tauri::command]
pub async fn edit_confirm(app: AppHandle, id: u64, uploaded: bool) -> Result<(), String> {
    with(app, move |s| api::edit_confirm(s, id, uploaded)).await
}

#[tauri::command]
pub async fn discard_pending_edits(app: AppHandle) -> Result<(), String> {
    with(app, api::discard_pending_edits).await?
}

#[tauri::command]
pub fn run_in_terminal(
    state: State<'_, Shared>,
    dir: String,
    command: String,
) -> Result<(), String> {
    api::run_in_terminal(&state, &dir, &command)
}

#[tauri::command]
pub fn open_fda_settings() -> Result<(), String> {
    api::open_fda_settings()
}

#[tauri::command]
pub fn open_keyboard_settings() -> Result<(), String> {
    api::open_keyboard_settings()
}

#[tauri::command]
pub async fn open_with_apps(path: String) -> Vec<App> {
    blocking(move || fxfm_backend::openwith::open_with_apps(&path))
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn open_with(path: String, app: String) -> Result<(), String> {
    blocking(move || fxfm_backend::openwith::open_with(&path, &app)).await?
}

#[tauri::command]
pub async fn show_in_finder(path: String) -> Result<(), String> {
    blocking(move || fxfm_backend::openwith::show_in_finder(&path)).await?
}

#[tauri::command]
pub async fn clipboard_write(app: AppHandle, text: String, files: Vec<String>) -> i64 {
    with(app, move |s| {
        fxfm_backend::clipboard::clipboard_write(&s.host, text, &files)
    })
    .await
    .unwrap_or(0)
}

#[tauri::command]
pub async fn clipboard_files(app: AppHandle) -> Board {
    with(app, |s| fxfm_backend::clipboard::clipboard_files(&s.host))
        .await
        .unwrap_or(Board {
            change: 0,
            files: Vec::new(),
        })
}

// ------------------------------------------------------------------ audio

#[tauri::command]
pub async fn audio_play(app: AppHandle, path: String) -> Result<Started, String> {
    with(app, move |s| fxfm_backend::audio::audio_play(s, &path)).await?
}

#[tauri::command]
pub async fn audio_outputs() -> Vec<OutputDevice> {
    blocking(fxfm_backend::audio::audio_outputs)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub fn audio_stop(state: State<'_, Shared>) {
    state.audio.stop();
}

#[tauri::command]
pub fn audio_seek(state: State<'_, Shared>, secs: f64) {
    state.audio.seek(secs);
}

#[tauri::command]
pub fn audio_pause(state: State<'_, Shared>, paused: bool) {
    state.audio.pause(paused);
}

/// Volume 0.0..=1.0.
#[tauri::command]
pub fn audio_volume(state: State<'_, Shared>, volume: f64) {
    state.audio.set_volume(volume);
}

// ------------------------------------------------------------------ servers

#[tauri::command]
pub async fn servers_load(app: AppHandle) -> Result<ServerList, String> {
    with(app, fxfm_backend::remote::servers_load).await
}

#[tauri::command]
pub async fn servers_save(app: AppHandle, list: ServerList) -> Result<(), String> {
    with(app, move |s| fxfm_backend::remote::servers_save(s, list)).await?
}

#[tauri::command]
pub async fn server_secret_set(
    app: AppHandle,
    id: String,
    kind: SecretKind,
    secret: Option<String>,
) -> Result<(), SecretSetError> {
    with(app, move |s| {
        fxfm_backend::remote::server_secret_set(s, &id, kind, secret)
    })
    .await
    .map_err(SecretSetError::Message)?
}

#[tauri::command]
pub async fn connect(app: AppHandle, req: ConnectRequest) -> Result<ConnectReply, String> {
    with(app, move |s| fxfm_backend::remote::connect(s, &req)).await?
}

#[tauri::command]
pub async fn disconnect(app: AppHandle, name: String) -> Result<(), String> {
    with(app, move |s| fxfm_backend::remote::disconnect(s, &name)).await
}

#[tauri::command]
pub async fn smb_shares(app: AppHandle) -> Result<Vec<SmbShare>, String> {
    with(app, fxfm_backend::remote::smb_shares).await
}

#[tauri::command]
pub fn connect_cancel(state: State<'_, Shared>, attempt: String) {
    fxfm_backend::remote::connect_cancel(&state, &attempt);
}

#[tauri::command]
pub async fn smb_unmount(app: AppHandle, name: String) -> Result<String, String> {
    with(app, move |s| fxfm_backend::remote::smb_unmount(s, &name)).await?
}

#[tauri::command]
pub fn list_connections(state: State<'_, Shared>) -> Vec<ConnectionInfo> {
    fxfm_backend::remote::list_connections(&state)
}

#[tauri::command]
pub async fn master_unlock(app: AppHandle, password: String) -> Result<(), String> {
    with(app, move |s| {
        fxfm_backend::remote::master_unlock(s, &password)
    })
    .await?
}

#[tauri::command]
pub async fn master_set(app: AppHandle, old: Option<String>, new: String) -> Result<(), String> {
    with(app, move |s| fxfm_backend::remote::master_set(s, old, &new)).await?
}

#[tauri::command]
pub async fn master_status(app: AppHandle) -> Result<MasterStatus, String> {
    with(app, fxfm_backend::remote::master_status).await
}

#[tauri::command]
pub async fn import_key(app: AppHandle, path: String) -> Result<String, String> {
    with(app, move |s| fxfm_backend::remote::import_key(s, &path)).await?
}

#[tauri::command]
pub async fn chmod(app: AppHandle, location: String, mode: u32) -> Result<(), String> {
    with(app, move |s| {
        fxfm_backend::remote::chmod(s, &location, mode)
    })
    .await?
}

#[tauri::command]
pub async fn smb_browse() -> Vec<SmbHost> {
    blocking(fxfm_backend::smb::smb_browse)
        .await
        .unwrap_or_default()
}

/// `list_shares` for the server edit dialog's Shares… button (the entry may be unsaved).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn smb_list_shares(
    app: AppHandle,
    host: String,
    port: u16,
    user: String,
    kerberos: bool,
    password: Option<fxfm_core::archive::pack::Secret>,
    id: Option<String>,
) -> Result<Vec<ShareName>, String> {
    with(app, move |s| {
        fxfm_backend::smb::smb_list_shares(s, host, port, user, kerberos, password, id)
    })
    .await?
}

#[tauri::command]
pub async fn share_links(paths: Vec<String>) -> Vec<Option<ShareLink>> {
    blocking(move || fxfm_backend::smb::share_links(&paths))
        .await
        .unwrap_or_default()
}

// ------------------------------------------------------------------ search (Alt+F7)

#[tauri::command]
pub async fn search_status(app: AppHandle) -> Result<Status, String> {
    with(app, |s| s.search.status()).await
}

#[tauri::command]
pub async fn search_build(app: AppHandle) -> Result<(), String> {
    with(app, fxfm_backend::search::commands::search_build).await?
}

/// Starts a search and returns its id; results arrive as `search://batch` events. Takes no
/// index lock (the search thread does), so it is safe on the main thread.
#[tauri::command]
pub fn search_start(state: State<'_, Shared>, req: SearchReq) -> Result<u64, String> {
    state.search.search_start(req)
}

/// Only takes the short `current` mutex.
#[tauri::command]
pub fn search_cancel(state: State<'_, Shared>, id: u64) {
    state.search.search_cancel(id);
}

// The commands below may wait on the index lock (a save or a merge holds it for a moment),
// so they run on a blocking thread, never on the main thread.

#[tauri::command]
pub async fn search_forget(app: AppHandle, path: String) -> Result<(), String> {
    with(app, move |s| s.search.forget(&path)).await
}

#[tauri::command]
pub async fn search_rebuild(app: AppHandle, path: Option<String>) -> Result<(), String> {
    with(app, move |s| s.search.rebuild(path)).await
}

#[tauri::command]
pub async fn search_refresh(app: AppHandle, path: String) -> Result<(), String> {
    with(app, move |s| s.search.refresh(&path)).await
}

/// The Find files window opened: keep the index in memory (loads it when it was freed).
#[tauri::command]
pub async fn search_acquire(app: AppHandle) -> Result<(), String> {
    with(app, |s| s.search.acquire()).await
}

/// The Find files window closed: the index is freed after `search.unloadSecs`.
#[tauri::command]
pub async fn search_release(app: AppHandle) -> Result<(), String> {
    with(app, |s| s.search.release()).await
}

// ------------------------------------------------------------------ tool windows

/// Label of the Find files window (Alt+F7, `search.html`); there is one at a time.
pub const FIND_FILES_WINDOW: &str = "findfiles";
/// Smallest Find files window (logical pixels); `FIND_FILES_MIN` in lib.mjs is the same.
const FIND_FILES_MIN: (f64, f64) = (520.0, 380.0);

/// Where the Find files window was last (logical pixels), kept by the UI in browser storage.
#[derive(Deserialize, Clone, Copy, Debug)]
pub struct WindowGeometry {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
}

/// A kept window position is used only while a point just inside its top-left corner is on
/// one of `screens` (logical `(x, y, width, height)`): the screen it was on may be gone.
fn on_screen(screens: &[(f64, f64, f64, f64)], x: f64, y: f64) -> bool {
    let (px, py) = (x + 40.0, y + 10.0);
    screens
        .iter()
        .any(|&(sx, sy, w, h)| px >= sx && px < sx + w && py >= sy && py < sy + h)
}

/// The screens in logical pixels.
fn screens(app: &AppHandle) -> Vec<(f64, f64, f64, f64)> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let s = m.scale_factor();
            let (p, z) = (m.position(), m.size());
            (
                f64::from(p.x) / s,
                f64::from(p.y) / s,
                f64::from(z.width) / s,
                f64::from(z.height) / s,
            )
        })
        .collect()
}

/// Alt+F7: opens the Find files window (`findfiles`, `search.html`) at its kept geometry, or
/// brings the open one to the front. True when a new window was created. The window starts
/// hidden and shows itself once it is drawn. Async: creating a window from a sync command can
/// deadlock.
#[tauri::command]
pub async fn open_find_files(
    app: AppHandle,
    geometry: Option<WindowGeometry>,
) -> Result<bool, String> {
    open_tool_window(
        &app,
        FIND_FILES_WINDOW,
        "search.html",
        "Find files",
        (820.0, 560.0),
        FIND_FILES_MIN,
        geometry,
    )
}

/// Label of the Synchronize dirs window (`sync.html`); there is one at a time.
pub const SYNC_WINDOW: &str = "syncdirs";

/// Commands → Synchronize dirs: opens its window like `open_find_files` (or focuses it).
#[tauri::command]
pub async fn open_sync_dirs(
    app: AppHandle,
    geometry: Option<WindowGeometry>,
) -> Result<bool, String> {
    open_tool_window(
        &app,
        SYNC_WINDOW,
        "sync.html",
        "Synchronize dirs",
        (1000.0, 640.0),
        (640.0, 420.0),
        geometry,
    )
}

/// A separate tool window `label` (one at a time): created hidden at its kept geometry (when
/// that is still on a screen), or the open one is brought to the front. True when created.
fn open_tool_window(
    app: &AppHandle,
    label: &str,
    url: &str,
    title: &str,
    size: (f64, f64),
    (min_w, min_h): (f64, f64),
    geometry: Option<WindowGeometry>,
) -> Result<bool, String> {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.unminimize();
        w.show().map_err(|e| e.to_string())?;
        w.set_focus().map_err(|e| e.to_string())?;
        return Ok(false);
    }
    let mut b = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(size.0, size.1)
        .min_inner_size(min_w, min_h)
        .visible(false);
    let g = geometry.filter(|g| g.width.is_finite() && g.height.is_finite());
    if let Some(g) = g {
        b = b.inner_size(g.width.max(min_w), g.height.max(min_h));
    }
    match g.and_then(|g| g.x.zip(g.y)) {
        Some((x, y)) if on_screen(&screens(app), x, y) => b = b.position(x, y),
        _ => b = b.center(),
    }
    if g.is_some_and(|g| g.maximized) {
        b = b.maximized(true);
    }
    b.build().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_files_position_must_be_on_a_screen() {
        let screens = [(0.0, 0.0, 1440.0, 900.0), (-1920.0, -180.0, 1920.0, 1080.0)];
        assert!(on_screen(&screens, 100.0, 100.0));
        assert!(on_screen(&screens, -1500.0, -100.0));
        // Off to the right of the built-in screen, or above every screen.
        assert!(!on_screen(&screens, 1420.0, 100.0));
        assert!(!on_screen(&screens, 100.0, -300.0));
        assert!(!on_screen(&[], 0.0, 0.0));
    }
}
