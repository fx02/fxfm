//! fxfm without a webview (phase 4 of docs/superpowers/specs/2026-12-04-rust-native-ui-design.md):
//! the native main window on Slint, over the same backend as the Tauri build.

mod app;
mod archive;
mod cmdbrowse;
mod colorcfg;
mod connect;
mod dialog;
mod dnd;
mod fields;
mod find;
mod fontcheck;
mod hotcfg;
mod hotlist;
mod kbcfg;
mod keys;
mod menubar;
mod menus;
mod mrename;
mod ops;
mod optcfg;
mod optsearch;
mod physical;
mod pickers;
mod player;
mod popup;
mod results;
mod servers;
mod srvcfg;
mod srvedit;
mod storage;
mod syncdirs;
mod tabs;
mod thumbview;
mod tools;
mod viewer;

slint::include_modules!();

use fxfm_backend::host::Host;
use fxfm_backend::state::AppState;
use fxfm_backend::{api, stats, volwatch};
use fxfm_core::config::Modifiers;
use fxfm_core::keymap::Keymap;
use std::sync::Arc;

/// The backend's view of this shell: events and main-thread work go through Slint's loop.
struct NativeHost;

impl Host for NativeHost {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let event = event.to_string();
        let _ = slint::invoke_from_event_loop(move || {
            app::with(|a| a.on_event(&event, payload));
        });
    }

    fn emit_to(&self, _window: &str, event: &str, payload: serde_json::Value) {
        // One window so far.
        self.emit(event, payload);
    }

    fn run_on_main(&self, f: Box<dyn FnOnce() + Send>) -> bool {
        slint::invoke_from_event_loop(f).is_ok()
    }

    fn keys_changed(&self, _keymap: &Keymap, _modifiers: &Modifiers) {}
}

fn main() -> Result<(), slint::PlatformError> {
    let _ = stats::STARTED.set(std::time::Instant::now());
    if let Some(home) = std::env::var_os("HOME") {
        fxfm_core::logging::init(&fxfm_core::logging::default_dir(std::path::Path::new(
            &home,
        )));
    }
    let state = Arc::new(AppState::load());
    let ui = MainWindow::new()?;
    // Wayland's app id and X11's WM_CLASS: the docks match the windows to fxfm.desktop.
    #[cfg(target_os = "linux")]
    let _ = slint::set_xdg_app_id("fxfm");
    physical::start();
    // The backend's GTK and GIO calls need GTK and its event handling (no GTK main loop here).
    #[cfg(target_os = "linux")]
    let _gtk_pump = {
        if let Err(e) = fxfm_backend::gtkloop::init() {
            eprintln!("fxfm-native: GTK could not be initialised: {e}");
        }
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(20),
            fxfm_backend::gtkloop::pump,
        );
        timer
    };
    state.host.set(Arc::new(NativeHost));
    volwatch::start(state.clone(), state.home.clone());
    app::App::start(state.clone(), &ui);
    ui.window().on_close_requested(|| {
        // The close button quits, as Exit (asks while operations run).
        app::with(|a| a.exit());
        slint::CloseRequestResponse::KeepWindowShown
    });
    ui.run()?;
    app::with(|a| a.save_now());
    if !app::with(|a| a.no_session).unwrap_or(false) {
        api::flush_session(&state);
    }
    exit_cleanup(&state);
    Ok(())
}

/// As the webview's exit: cancelled operations get a moment to remove their partial output,
/// the index saves what it has not written, server connections close and view/edit copies go
/// (edited copies that were not uploaded stay, listed in pending-edits.json).
fn exit_cleanup(state: &AppState) {
    state.search.shutdown();
    if !state.jobs.cancel_all(std::time::Duration::from_secs(3)) {
        eprintln!("fxfm-native: exiting with jobs still running");
    }
    state.audio.shutdown();
    state.remote.close_all(&state.vfs);
    state.edits.exit_cleanup();
}
