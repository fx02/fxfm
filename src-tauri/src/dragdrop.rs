//! Drag & drop commands: the Tauri glue around `fxfm_backend::dragdrop` (see there for how a
//! drag works). The commands hand the backend the window's `NSView` (macOS) or GTK window
//! (Linux); how the drag ended reaches the UI as `drag://ended`.

use crate::Shared;
use fxfm_backend::dragdrop::{self, Modifiers};

/// Starts a native drag of the panel entries `paths` (`dirs[i]`: a folder) out of the window.
/// Returns once the drag is queued on the main thread; `drag://ended` reports how it ended.
#[tauri::command]
pub async fn start_drag(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Shared>,
    paths: Vec<String>,
    dirs: Vec<bool>,
) -> Result<(), String> {
    // The paths are checked off the main thread: a stat on a share that went away blocks.
    let ctx = state.vfs.clone();
    let items =
        tauri::async_runtime::spawn_blocking(move || dragdrop::prepare(&ctx, &paths, &dirs))
            .await
            .map_err(|e| e.to_string())??;
    start(window, state.inner().clone(), items)
}

/// The modifier keys held at this moment (the drop event carries none).
#[tauri::command]
pub fn drag_modifiers() -> Modifiers {
    dragdrop::modifiers()
}

/// Queues the session on the main thread; an error there is reported as `drag://ended`.
#[cfg(target_os = "macos")]
fn start(
    window: tauri::WebviewWindow,
    state: Shared,
    items: dragdrop::DragItems,
) -> Result<(), String> {
    let w = window.clone();
    window
        .run_on_main_thread(move || {
            let res = w.ns_view().map_err(|e| e.to_string()).and_then(|view| {
                // SAFETY: Tauri hands out the window's live content view; we are on the main
                // thread.
                unsafe { dragdrop::start_drag(&state.host, view, items, state.vfs.clone()) }
            });
            if let Err(e) = res {
                dragdrop::DragEnded::error(e).emit(&state.host);
            }
        })
        .map_err(|e| e.to_string())
}

/// Starts the drag on the main thread and returns its result.
#[cfg(target_os = "linux")]
fn start(
    window: tauri::WebviewWindow,
    state: Shared,
    items: dragdrop::DragItems,
) -> Result<(), String> {
    use gtk::prelude::Cast;
    let (tx, rx) = std::sync::mpsc::channel();
    let w = window.clone();
    window
        .run_on_main_thread(move || {
            let res = w.gtk_window().map_err(|e| e.to_string()).and_then(|gw| {
                dragdrop::start_drag(&state.host, gw.upcast_ref(), items, state.vfs.clone())
            });
            drop(tx.send(res));
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|e| e.to_string())?
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn start(
    _window: tauri::WebviewWindow,
    _state: Shared,
    _items: dragdrop::DragItems,
) -> Result<(), String> {
    Err("Dragging files out is not supported here".into())
}
