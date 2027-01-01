//! Drag & drop (phase 5), as `ui/dragdrop.js`: a drag out of a panel is a native drag (any app
//! can take it; `fxfm_backend::dragdrop`), and files dropped on the window (from another app,
//! or fxfm's own drag coming back over the other panel) open the F5 question (Shift: F6) with
//! the folder under the pointer filled in.
//!
//! fxfm's own archive or server entries are file promises: no drop event arrives for them, so
//! a promise drag that ends unaccepted over this window is taken as a drop there.
//!
//! On Linux the backend's GTK drag needs a GTK widget and the native shell has a winit window,
//! so a drag stays inside fxfm (panel to panel): the winit hook keeps the pointer and Shift
//! ([`note_pointer`]) and the button's release drops. Dragging out to other apps is macOS only.

use crate::app::App;
use fxfm_backend::dragdrop as dd;
use fxfm_ui_model::dragdrop::{
    common_parent, drag_selection, drop_target, own_drop_paths, DragEntry, DropContext, OwnDrag,
};
use fxfm_ui_model::location::last_component;
use fxfm_ui_model::operations::{copy_target_default, operation_paths};
#[cfg(target_os = "macos")]
use slint::ComponentHandle;
use std::time::{Duration, Instant};

#[cfg(not(target_os = "macos"))]
thread_local! {
    /// The pointer in the main window (logical px), None when it left.
    static POINTER: std::cell::Cell<Option<(f64, f64)>> = const { std::cell::Cell::new(None) };
    static SHIFT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The main window's winit events a drag needs off macOS: the pointer, Shift, the left button's
/// release (drops) and Escape (cancels).
#[cfg(not(target_os = "macos"))]
pub(crate) fn note_pointer(ev: &slint::winit_030::winit::event::WindowEvent, scale: f64) {
    use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
    use slint::winit_030::winit::keyboard::{Key, NamedKey};
    match ev {
        WindowEvent::CursorMoved { position, .. } => {
            let p = position.to_logical::<f64>(scale);
            POINTER.with(|c| c.set(Some((p.x, p.y))));
        }
        WindowEvent::CursorLeft { .. } => POINTER.with(|c| c.set(None)),
        WindowEvent::ModifiersChanged(m) => SHIFT.with(|c| c.set(m.state().shift_key())),
        WindowEvent::MouseInput {
            state: ElementState::Released,
            button: MouseButton::Left,
            ..
        } => crate::app::later(|a| a.internal_drag_ended(false)),
        WindowEvent::KeyboardInput { event, .. }
            if event.state == ElementState::Pressed
                && event.logical_key == Key::Named(NamedKey::Escape) =>
        {
            crate::app::later(|a| a.internal_drag_ended(true));
        }
        _ => {}
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn note_pointer(_: &slint::winit_030::winit::event::WindowEvent, _: f64) {}

/// A native drop counts as fxfm's own drag this long after the session ended (event order varies).
const OWN_DROP_GRACE: Duration = Duration::from_secs(2);

/// Delays of the panel refreshes after a drag-out the receiver moved (Finder may finish later).
const MOVED_REFRESH: [u64; 2] = [0, 1000];

/// The drag fxfm started.
struct Own {
    drag: OwnDrag,
    panel: usize,
    location: String,
    cwd: String,
    /// Dragged the marked entries: a finished copy or move clears the marks.
    clears_marks: bool,
    ended_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Dnd {
    own: Option<Own>,
    /// Paths of the drop being received (winit sends one event per file).
    dropped: Vec<String>,
    /// Paths of files from another app held over the window (winit's hover events).
    hovered: Vec<String>,
    /// Where a drop now would go: the panel and the entry of a folder row (lit up).
    pub(crate) lit: Option<(usize, Option<usize>)>,
    /// The highlight follows the pointer (a timer runs).
    tracking: bool,
}

impl App {
    /// The pointer left pressed row `row` of side `i` with the button down.
    pub(crate) fn row_drag(&mut self, i: usize, row: i32) {
        if self.dialogs.is_open() {
            return;
        }
        let Some(k) = self.row_index(i, row) else {
            return;
        };
        let p = self.panel_ref(i);
        let entries: Vec<DragEntry> = p
            .entries
            .iter()
            .map(|e| DragEntry {
                name: e.entry.name.clone(),
                is_dir: e.entry.is_dir,
                up: e.up,
            })
            .collect();
        let pressed = p.entries[k].entry.name.clone();
        let names = drag_selection(&entries, &p.marked, Some(&pressed));
        if names.is_empty() {
            return;
        }
        // A results list drags only what can be dragged (not unmounted items).
        if self.refused_in_results(i, &names, fxfm_ui_model::results::ResultOp::Drag) {
            return;
        }
        let p = self.panel_ref(i);
        let wanted: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
        let picked: Vec<_> = p
            .entries
            .iter()
            .filter(|e| !e.up && wanted.contains(e.entry.name.as_str()))
            .collect();
        let dirs: Vec<bool> = picked.iter().map(|e| e.entry.is_dir).collect();
        let op = operation_paths(&p.location, &picked);
        let own = Own {
            drag: OwnDrag {
                paths: op.paths.clone(),
                promised: false,
            },
            panel: i,
            location: p.location.clone(),
            cwd: op.cwd,
            clears_marks: p.marked.contains(&pressed),
            ended_at: None,
        };
        // Off macOS the drag stays in the window: nothing is prepared for another app.
        #[cfg(not(target_os = "macos"))]
        {
            let _ = dirs;
            let mut own = own;
            own.drag.promised = true;
            self.dnd.own = Some(own);
            self.track_drop_target();
        }
        #[cfg(target_os = "macos")]
        {
            let state = self.state.clone();
            let paths = op.paths;
            std::thread::spawn(move || {
                let items = dd::prepare(&state.vfs, &paths, &dirs);
                crate::app::later(move |app| match items {
                    Ok(items) => {
                        let mut own = own;
                        own.drag.promised = matches!(items, dd::DragItems::Promised(_));
                        app.dnd.own = Some(own);
                        if let Err(e) = app.start_native_drag(items) {
                            app.dnd.own = None;
                            app.show_error(format!("Cannot drag: {e}"));
                        } else {
                            app.track_drop_target();
                        }
                    }
                    Err(e) => app.show_error(format!("Cannot drag: {e}")),
                });
            });
        }
    }

    #[cfg(not(target_os = "macos"))]
    /// Off macOS: the button went up (or Escape) during fxfm's own drag. Ends it as a promise
    /// nobody took, which drops over the window ([`Self::drag_ended`]).
    pub(crate) fn internal_drag_ended(&mut self, escaped: bool) {
        if self.dnd.own.as_ref().is_some_and(|o| o.ended_at.is_none()) {
            self.drag_ended(&serde_json::json!({"result": "cancelled", "escaped": escaped}));
        }
    }

    #[cfg(target_os = "macos")]
    fn start_native_drag(&mut self, items: dd::DragItems) -> Result<(), String> {
        let view = self.ns_view().ok_or("The window has no view")?;
        // SAFETY: the view of this shell's live window, on the UI thread.
        unsafe { dd::start_drag(&self.state.host, view, items, self.state.vfs.clone()) }
    }

    /// The AppKit view of the main window.
    #[cfg(target_os = "macos")]
    fn ns_view(&self) -> Option<*mut std::ffi::c_void> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let ui = self.ui.upgrade()?;
        let handle = ui.window().window_handle();
        let raw = handle.window_handle().ok()?.as_raw();
        match raw {
            RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr()),
            _ => None,
        }
    }

    /// `drag://ended`: how fxfm's own drag ended.
    pub(crate) fn drag_ended(&mut self, p: &serde_json::Value) {
        let result = p.get("result").and_then(|v| v.as_str()).unwrap_or("");
        if result == "error" {
            // Also after the drop: a file promise that could not be written.
            self.dnd.own = None;
            let msg = p.get("message").and_then(|v| v.as_str()).unwrap_or("");
            self.show_error(format!("Cannot drag: {msg}"));
            return;
        }
        let Some(own) = self.dnd.own.as_mut() else {
            return;
        };
        own.ended_at = Some(Instant::now());
        if result == "cancelled" && own.drag.promised {
            // Nobody took the promise: released over this window it is a drop between the
            // panels (Esc, with the button still down, drops nothing).
            let escaped = p.get("escaped").and_then(|v| v.as_bool()) == Some(true);
            if !escaped && self.pointer_over_window() {
                self.dnd.dropped.clear();
                self.drop_files();
            }
            return;
        }
        let Some(own) = self.dnd.own.as_mut() else {
            return;
        };
        if p.get("operation").and_then(|v| v.as_str()) == Some("move") {
            let (panel, location) = (own.panel, own.location.clone());
            for ms in MOVED_REFRESH {
                let location = location.clone();
                slint::Timer::single_shot(Duration::from_millis(ms), move || {
                    crate::app::with(|a| a.refresh_with_cursor(panel, &location, None));
                });
            }
        }
    }

    /// A file dropped on the window; the files of one drop arrive one by one, then are handled
    /// together.
    pub(crate) fn file_dropped(&mut self, path: String) {
        if self.dnd.dropped.is_empty() {
            slint::Timer::single_shot(Duration::from_millis(50), || {
                crate::app::with(|a| a.drop_files());
            });
        }
        self.dnd.dropped.push(path);
    }

    /// A file from another app is held over the window (one event per file).
    pub(crate) fn file_hovered(&mut self, path: String) {
        self.dnd.hovered.push(path);
        self.track_drop_target();
    }

    /// The held files left the window, or were dropped.
    pub(crate) fn hover_ended(&mut self) {
        self.dnd.hovered.clear();
        self.dnd.lit = None;
    }

    fn dragging(&self) -> bool {
        !self.dnd.hovered.is_empty() || self.dnd.own.as_ref().is_some_and(|o| o.ended_at.is_none())
    }

    /// Lights up where a drop would go while something is dragged over the window (as the
    /// webview's `highlight`), every 50 ms: no pointer events arrive during a drag.
    fn track_drop_target(&mut self) {
        if self.dnd.tracking {
            return;
        }
        self.dnd.tracking = true;
        self.drop_target_tick();
    }

    fn drop_target_tick(&mut self) {
        if !self.dragging() {
            self.dnd.tracking = false;
            self.dnd.lit = None;
            return;
        }
        self.dnd.lit = self.lit_target();
        slint::Timer::single_shot(Duration::from_millis(50), || {
            crate::app::with(|a| a.drop_target_tick());
        });
    }

    fn lit_target(&self) -> Option<(usize, Option<usize>)> {
        if self.dialogs.is_open() || !self.pointer_over_window() {
            return None;
        }
        let (i, row) = self.drop_point()?;
        let p = self.panel_ref(i);
        if fxfm_ui_model::location::is_search_location(&p.location) {
            return None;
        }
        let entry = row.and_then(|k| p.entries.get(k).map(|e| (k, e)));
        let row_entry = entry.map(|(_, e)| DragEntry {
            name: e.entry.name.clone(),
            is_dir: e.entry.is_dir,
            up: e.up,
        });
        let own = self.dnd.own.as_ref().filter(|o| o.ended_at.is_none());
        let paths = match own {
            Some(o) => o.drag.paths.clone(),
            None => self.dnd.hovered.clone(),
        };
        let source = own.map_or_else(|| common_parent(&paths), |o| Some(o.location.clone()));
        drop_target(&DropContext {
            panel_location: &p.location,
            row_entry: row_entry.as_ref(),
            dragged_locations: &paths,
            source_panel_location: source.as_deref(),
        })?;
        let on_row = entry
            .filter(|(_, e)| e.entry.is_dir && !e.up)
            .map(|(k, _)| k);
        Some((i, on_row))
    }

    fn drop_files(&mut self) {
        self.hover_ended();
        let dropped = std::mem::take(&mut self.dnd.dropped);
        // Read the keys first: the drop event has no modifiers and Shift may go up soon.
        #[cfg(target_os = "macos")]
        let shift = dd::modifiers().shift;
        #[cfg(not(target_os = "macos"))]
        let shift = dd::modifiers().shift || SHIFT.with(std::cell::Cell::get);
        let own = self
            .dnd
            .own
            .take()
            .filter(|o| o.ended_at.is_none_or(|t| t.elapsed() < OWN_DROP_GRACE));
        let own_paths = own_drop_paths(own.as_ref().map(|o| &o.drag), &dropped);
        let source = own.filter(|_| own_paths.is_some());
        let paths = own_paths.unwrap_or(dropped);
        if paths.is_empty() || self.dialogs.is_open() {
            return;
        }
        let Some((i, row)) = self.drop_point() else {
            return;
        };
        let p = self.panel_ref(i);
        // Nothing can be dropped into a results list (it is no folder).
        if fxfm_ui_model::location::is_search_location(&p.location) {
            return;
        }
        let row_entry = row.and_then(|k| p.entries.get(k)).map(|e| DragEntry {
            name: e.entry.name.clone(),
            is_dir: e.entry.is_dir,
            up: e.up,
        });
        let location = p.location.clone();
        let target = drop_target(&DropContext {
            panel_location: &location,
            row_entry: row_entry.as_ref(),
            dragged_locations: &paths,
            source_panel_location: source.as_ref().map(|s| s.location.as_str()),
        });
        self.set_active(i);
        let Some(target) = target else {
            return;
        };
        // A drop from another app leaves that app in front: the question needs the keyboard.
        self.focus_window();
        let cwd = match &source {
            Some(s) => s.cwd.clone(),
            None => common_parent(&paths).unwrap_or(location),
        };
        let names = paths.iter().map(|p| last_component(p)).collect();
        let marks = source.filter(|s| s.clears_marks).map(|s| s.panel);
        let kind = if shift { "move" } else { "copy" };
        let dest = copy_target_default(&target, &[]);
        self.copy_move_to(kind, paths, cwd, names, dest, marks, true);
    }

    /// The mouse is inside this window's content now.
    fn pointer_over_window(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            let Some(ui) = self.ui.upgrade() else {
                return false;
            };
            let w = ui.window();
            let size = w.size().to_logical(w.scale_factor());
            self.ns_view()
                // SAFETY: the view of this shell's live window, on the UI thread.
                .and_then(|v| unsafe { dd::pointer_in_window(v) })
                .is_some_and(|(x, y)| {
                    x >= 0.0 && y >= 0.0 && x < f64::from(size.width) && y < f64::from(size.height)
                })
        }
        #[cfg(not(target_os = "macos"))]
        {
            // X11 and Wayland keep reporting positions outside while the button is held.
            use slint::ComponentHandle as _;
            let Some(ui) = self.ui.upgrade() else {
                return false;
            };
            let w = ui.window();
            let size = w.size().to_logical(w.scale_factor());
            POINTER.with(std::cell::Cell::get).is_some_and(|(x, y)| {
                x >= 0.0 && y >= 0.0 && x < f64::from(size.width) && y < f64::from(size.height)
            })
        }
    }

    /// The panel (and entry index) under the pointer; without a pointer position the active
    /// panel's folder.
    fn drop_point(&self) -> Option<(usize, Option<usize>)> {
        #[cfg(target_os = "macos")]
        let at = self
            .ns_view()
            // SAFETY: the view of this shell's live window, on the UI thread.
            .and_then(|v| unsafe { dd::pointer_in_window(v) });
        #[cfg(not(target_os = "macos"))]
        let at = POINTER.with(std::cell::Cell::get);
        let Some((x, y)) = at else {
            return Some((self.active, None));
        };
        let ui = self.ui.upgrade()?;
        let lists = [
            (
                ui.get_left_list_x(),
                ui.get_left_list_y(),
                ui.get_left_list_width(),
                ui.get_left_list_height(),
            ),
            (
                ui.get_right_list_x(),
                ui.get_right_list_y(),
                ui.get_right_list_width(),
                ui.get_right_list_height(),
            ),
        ];
        let (x, y) = (x as f32, y as f32);
        // Left of the split is the left panel (its header and footer too).
        let i = if x < lists[1].0 { 0 } else { 1 };
        let (lx, ly, _, lh) = lists[i];
        let shown = self.sides_shown(i);
        let row = (y >= ly && y < ly + lh)
            .then(|| {
                if self.thumbs(i) {
                    self.grid(i)
                        .hit(x - lx, y - ly, shown)
                        .map_or(-1, |k| k as i32)
                } else {
                    ((y - ly) / self.row_h) as i32
                }
            })
            .and_then(|r| self.row_index(i, r));
        Some((i, row))
    }
}
