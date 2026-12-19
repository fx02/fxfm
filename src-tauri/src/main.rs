// Prevents an additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! The Tauri shell: windows, menu, drag and drop, and the commands the webview UI invokes.
//! Everything else is in `fxfm_backend`.

mod commands;
mod dragdrop;
mod fnkey;
mod menu;
mod quit;

use fxfm_backend::host::Host;
use fxfm_backend::state::{self, AppState};
use fxfm_backend::{api, dirwatch, stats, volwatch};
use fxfm_core::config::Modifiers;
use fxfm_core::keymap::Keymap;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

/// The app state as Tauri manages it (shared with the backend's threads).
pub type Shared = Arc<AppState>;

/// The backend's view of this shell.
struct TauriHost(AppHandle);

impl Host for TauriHost {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        if let Err(e) = self.0.emit(event, payload) {
            eprintln!("fxfm: emit {event}: {e}");
        }
    }

    fn emit_to(&self, window: &str, event: &str, payload: serde_json::Value) {
        if let Err(e) = self.0.emit_to(window, event, payload) {
            eprintln!("fxfm: emit {event}: {e}");
        }
    }

    fn run_on_main(&self, f: Box<dyn FnOnce() + Send>) -> bool {
        self.0.run_on_main_thread(f).is_ok()
    }

    fn keys_changed(&self, keymap: &Keymap, modifiers: &Modifiers) {
        menu::refresh(&self.0, keymap, modifiers);
    }
}

fn main() {
    let _ = stats::STARTED.set(std::time::Instant::now());
    // Core warnings (a move that kept a source, a Trash or attribute failure) go to
    // ~/Library/Logs/fxfm/fxfm.log and stderr.
    if let Some(home) = std::env::var_os("HOME") {
        fxfm_core::logging::init(&fxfm_core::logging::default_dir(std::path::Path::new(
            &home,
        )));
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage::<Shared>(Arc::new(AppState::load()))
        .manage(dirwatch::PanelWatch::default())
        .setup(|app| {
            let state = app.state::<Shared>().inner().clone();
            state.host.set(Arc::new(TauriHost(app.handle().clone())));
            volwatch::start(state.clone(), state.home.clone());
            fnkey::start(app.handle().clone());
            let search = state::lock(&state.settings).search.clone();
            state.search.start_live();
            state.search.start(&search);
            state.search.start_ticker();
            let keymap = state::lock(&state.keymap).clone();
            let mods = state::lock(&state.settings).modifiers;
            app.set_menu(menu::build(app.handle(), &keymap, &mods)?)?;
            Ok(())
        })
        .on_menu_event(menu::on_event)
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            quit::quit_app,
            commands::app_stats,
            commands::list_dir,
            commands::watch_panel_folder,
            commands::list_volumes,
            commands::nearest_existing,
            commands::paths_exist,
            commands::dir_size,
            commands::set_session,
            commands::save_session,
            commands::save_settings,
            commands::save_hotlist,
            commands::save_keymap,
            commands::reset_keymap,
            commands::set_storage_mode,
            commands::start_job,
            commands::answer_conflict,
            commands::answer_error,
            commands::cancel_job,
            commands::mkdir,
            commands::rename,
            commands::multi_rename,
            commands::smb_browse,
            commands::smb_list_shares,
            commands::share_links,
            commands::view_content,
            commands::view_text_as,
            commands::quick_look,
            commands::set_archive_password,
            commands::location_in_archive,
            commands::count_on_network,
            commands::open_viewer,
            commands::open_find_files,
            commands::open_sync_dirs,
            commands::undo_last,
            commands::edit_file,
            commands::open_remote_archive,
            commands::cancel_download,
            commands::edit_new,
            commands::upload_back,
            commands::edit_confirm,
            commands::discard_pending_edits,
            commands::reveal_file,
            commands::open_default,
            commands::run_in_terminal,
            commands::open_fda_settings,
            commands::open_keyboard_settings,
            dragdrop::start_drag,
            dragdrop::drag_modifiers,
            commands::chmod,
            commands::servers_load,
            commands::servers_save,
            commands::server_secret_set,
            commands::connect,
            commands::disconnect,
            commands::list_connections,
            commands::smb_shares,
            commands::smb_unmount,
            commands::connect_cancel,
            commands::master_unlock,
            commands::master_set,
            commands::master_status,
            commands::import_key,
            commands::fix_quarantine,
            commands::audio_play,
            commands::audio_stop,
            commands::audio_seek,
            commands::audio_pause,
            commands::audio_volume,
            commands::audio_outputs,
            commands::file_icons,
            commands::fixed_fonts,
            commands::clipboard_write,
            commands::clipboard_files,
            commands::open_with_apps,
            commands::open_with,
            commands::show_in_finder,
            commands::sync_compare,
            commands::sync_cancel,
            commands::branch_list,
            commands::branch_cancel,
            commands::search_status,
            commands::search_build,
            commands::search_start,
            commands::search_cancel,
            commands::search_forget,
            commands::search_rebuild,
            commands::search_refresh,
            commands::search_acquire,
            commands::search_release,
        ])
        .on_window_event(|window, event| {
            // Closing the main window (Exit, Alt+F4, red button) quits fxfm,
            // also with F3 viewer windows still open. `exit` runs ExitRequested
            // and Exit, so jobs are cancelled and the session is flushed.
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    // With operations running the window asks first (quit::request).
                    api.prevent_close();
                    quit::request(window.app_handle());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building fxfm")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                // Cmd+Q (NSApp terminate) only delivers Exit, never ExitRequested.
                api::flush_session(&app.state::<Shared>());
                app.state::<Shared>().search.shutdown();
            }
            if let RunEvent::ExitRequested { .. } | RunEvent::Exit = event {
                // Cancelled operations remove their partial output; give them
                // a moment before the process exits.
                let jobs = &app.state::<Shared>().jobs;
                if !jobs.cancel_all(Duration::from_secs(3)) {
                    eprintln!("fxfm: exiting with jobs still running");
                }
            }
            if let RunEvent::Exit = event {
                // Server connections close. View/edit copies of archive and
                // server files go; edited copies that were not uploaded stay
                // (listed in pending-edits.json).
                let state = app.state::<Shared>();
                state.audio.shutdown();
                state.remote.close_all(&state.vfs);
                state.edits.exit_cleanup();
            }
        });
}
