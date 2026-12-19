//! Native menu bar built from the command registry.
//!
//! Command items have no native accelerator: the menu would take the key
//! before the webview sees it. The bound key is shown in the title instead, with
//! the physical Mac keys of the Alt/Ctrl mapping (`⌥F5`), and a click emits
//! `menu://command {id}` to the main window.

use fxfm_core::config::Modifiers;
use fxfm_core::keymap::{Keymap, COMMANDS};
use fxfm_ui_model::menubar::{display_keys, menu_title_with_key, MENUS};
use serde::Serialize;
use tauri::menu::{Menu, MenuBuilder, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub fn build<R: Runtime>(
    app: &AppHandle<R>,
    keymap: &Keymap,
    mods: &Modifiers,
) -> tauri::Result<Menu<R>> {
    let app_menu = SubmenuBuilder::new(app, "fxfm")
        .about(None)
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        // Our own Quit (not the predefined `terminate:`): with operations running it asks
        // first (`quit::request`); the Dock's Quit and logging out still end in RunEvent::Exit.
        .item(
            &MenuItemBuilder::with_id(QUIT_ID, "Quit fxfm")
                .accelerator("CmdOrCtrl+Q")
                .build(app)?,
        )
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let mut menu = MenuBuilder::new(app).item(&app_menu).item(&edit);
    for name in MENUS {
        let mut sub = SubmenuBuilder::new(app, *name);
        let mut empty = true;
        for c in COMMANDS.iter().filter(|c| c.menu == *name) {
            let keys = display_keys(keymap, c.id, c.defaults, mods);
            let item = MenuItemBuilder::with_id(c.id, menu_title_with_key(c.title, &keys))
                .enabled(c.available)
                .build(app)?;
            sub = sub.item(&item);
            empty = false;
        }
        if empty {
            let item = MenuItemBuilder::new("(empty)").enabled(false).build(app)?;
            sub = sub.item(&item);
        }
        menu = menu.item(&sub.build()?);
    }
    menu.build()
}

/// Rebuilds the menu bar after the keymap or the Alt/Ctrl mapping changed (titles show the keys).
pub fn refresh<R: Runtime>(app: &AppHandle<R>, keymap: &Keymap, mods: &Modifiers) {
    if let Err(e) = build(app, keymap, mods).and_then(|m| app.set_menu(m)) {
        eprintln!("fxfm: menu: {e}");
    }
}

#[derive(Serialize, Clone)]
struct MenuCommand<'a> {
    id: &'a str,
}

/// Menu id of fxfm › Quit fxfm.
pub const QUIT_ID: &str = "app_quit";

pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let id = event.id().as_ref();
    if id == QUIT_ID {
        crate::quit::request(app);
        return;
    }
    if let Some(c) = COMMANDS.iter().find(|c| c.id == id) {
        if let Err(e) = app.emit_to("main", "menu://command", MenuCommand { id: c.id }) {
            eprintln!("fxfm: menu event: {e}");
        }
    }
}
