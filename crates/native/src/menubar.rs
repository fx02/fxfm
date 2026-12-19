//! The menu bar (phase 6): the same menus as the Tauri build, from the command registry
//! (`fxfm_ui_model::menubar`). On macOS it is the system menu bar (Slint's `MenuBar` maps to
//! it), with About and Quit in the application menu; elsewhere Slint draws it in the window.

use crate::app::App;
use crate::{BarEntry, BarMenu};
use fxfm_ui_model::menubar::menu_bar;
use slint::{ModelRc, VecModel};

impl App {
    /// Builds the menus again (at start and after the keys or the Alt/Ctrl mapping changed:
    /// the titles show the keys).
    pub(crate) fn set_menus(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let keymap = self
            .state
            .keymap
            .lock()
            .map(|k| k.clone())
            .unwrap_or_default();
        let menus: Vec<BarMenu> = menu_bar(&keymap, &self.mods)
            .into_iter()
            .map(|(title, items)| {
                let mut entries: Vec<BarEntry> = items
                    .into_iter()
                    .map(|i| BarEntry {
                        title: i.title.into(),
                        id: i.id.into(),
                        enabled: i.enabled,
                    })
                    .collect();
                if entries.is_empty() {
                    entries.push(BarEntry {
                        title: "(empty)".into(),
                        id: "".into(),
                        enabled: false,
                    });
                }
                BarMenu {
                    title: title.into(),
                    items: ModelRc::new(VecModel::from(entries)),
                }
            })
            .collect();
        ui.set_menus(ModelRc::new(VecModel::from(menus)));
    }
}
