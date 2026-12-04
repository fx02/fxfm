// Prevents an additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod branchview;
mod clipboard;
mod commands;
mod dirsync;
mod dirwatch;
mod dragdrop;
mod editwatch;
mod fnkey;
mod fonts;
#[cfg(target_os = "macos")]
mod fsevents;
mod icons;
mod jobs;
mod keychain;
mod launch;
mod menu;
mod openwith;
mod quit;
mod remote;
mod search;
mod smb;
mod state;
mod stats;
mod translocation;
mod volwatch;

use std::time::Duration;
use tauri::{Manager, RunEvent, WindowEvent};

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
        .manage(state::AppState::load())
        .manage(dirwatch::PanelWatch::default())
        .setup(|app| {
            let state = app.state::<state::AppState>();
            let _ = state.handle.set(app.handle().clone());
            let home = state.home.clone();
            volwatch::start(app.handle().clone(), home);
            fnkey::start(app.handle().clone());
            let search = state::lock(&state.settings).search.clone();
            state.search.start_live();
            state.search.start(&search);
            state.search.start_ticker();
            let keymap = state::lock(&app.state::<state::AppState>().keymap).clone();
            let mods = state::lock(&app.state::<state::AppState>().settings).modifiers;
            app.set_menu(menu::build(app.handle(), &keymap, &mods)?)?;
            Ok(())
        })
        .on_menu_event(menu::on_event)
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            quit::quit_app,
            stats::app_stats,
            commands::list_dir,
            dirwatch::watch_panel_folder,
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
            smb::smb_browse,
            smb::smb_list_shares,
            smb::share_links,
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
            remote::chmod,
            remote::servers_load,
            remote::servers_save,
            remote::server_secret_set,
            remote::connect,
            remote::disconnect,
            remote::list_connections,
            remote::smb_shares,
            remote::smb_unmount,
            remote::connect_cancel,
            remote::master_unlock,
            remote::master_set,
            remote::master_status,
            remote::import_key,
            translocation::fix_quarantine,
            audio::audio_play,
            audio::audio_stop,
            audio::audio_seek,
            audio::audio_pause,
            audio::audio_volume,
            audio::audio_outputs,
            icons::file_icons,
            fonts::fixed_fonts,
            clipboard::clipboard_write,
            clipboard::clipboard_files,
            openwith::open_with_apps,
            openwith::open_with,
            openwith::show_in_finder,
            dirsync::sync_compare,
            dirsync::sync_cancel,
            branchview::branch_list,
            branchview::branch_cancel,
            search::commands::search_status,
            search::commands::search_build,
            search::commands::search_start,
            search::commands::search_cancel,
            search::commands::search_forget,
            search::commands::search_rebuild,
            search::commands::search_refresh,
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
                commands::flush_session(&app.state::<state::AppState>());
                app.state::<state::AppState>().search.shutdown();
            }
            if let RunEvent::ExitRequested { .. } | RunEvent::Exit = event {
                // Cancelled operations remove their partial output; give them
                // a moment before the process exits.
                let jobs = &app.state::<state::AppState>().jobs;
                if !jobs.cancel_all(Duration::from_secs(3)) {
                    eprintln!("fxfm: exiting with jobs still running");
                }
            }
            if let RunEvent::Exit = event {
                // Server connections close. View/edit copies of archive and
                // server files go; edited copies that were not uploaded stay
                // (listed in pending-edits.json).
                let state = app.state::<state::AppState>();
                state.audio.shutdown();
                state.remote.close_all(&state.vfs);
                state.edits.exit_cleanup();
            }
        });
}
