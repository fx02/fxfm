//! GTK for a shell that does not run GTK's main loop (the native Slint build on Linux): the
//! backend's icons, clipboard, SMB mounts and "Open with" use GTK and GIO on the UI thread.

/// Initialises GTK on the calling (UI) thread.
pub fn init() -> Result<(), String> {
    gtk::init().map_err(|e| e.to_string())
}

/// GLib dispatches handled per pump at most: a source that is always ready must not keep the
/// UI thread here (the rest waits for the next tick).
const MAX_DISPATCHES: usize = 200;

/// Handles the GLib events waiting now (clipboard requests, GIO callbacks); never blocks.
/// Call on the UI thread, often (the native shell: a 20 ms timer).
pub fn pump() {
    let context = gtk::glib::MainContext::default();
    for _ in 0..MAX_DISPATCHES {
        if !context.iteration(false) {
            break;
        }
    }
}
