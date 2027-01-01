//! Configuration > Options (phase 6), as `configureOptions` in `ui/config.js`: Storage
//! (storage.rs), the editor (F4), Colors (colorcfg.rs), the View section, the right-click menu
//! items, the audio output and Search (optsearch.rs). OK saves; Cancel drops.

use crate::app::App;
use crate::keys::SlintMods;
use crate::OptInfo;
use fxfm_backend::api;
use fxfm_core::config::{EditorConfig, Settings, THUMB_SIZES};
use fxfm_ui_model::audio::{output_options, OutputDevice, OutputOption};
use fxfm_ui_model::contextmenu::CONTEXT_ITEMS;
use fxfm_ui_model::icons::{icon_style, FOLDER_ICONS, ICON_STYLES};
use slint::{ModelRc, SharedString, VecModel};

pub struct OptEdit {
    pub(crate) work: Settings,
    /// 0 system, 1 application, 2 terminal command.
    editor: i32,
    app_path: String,
    fonts: Vec<String>,
    /// None until the device list arrives.
    outputs: Option<Vec<OutputOption>>,
    /// Changed since last shown (a render then rebuilds the lists).
    pub(crate) dirty: bool,
    /// "Define colors by file type" while open.
    pub(crate) types: Option<crate::colorcfg::TypeEdit>,
    /// Add… / Edit… of a file type rule while open.
    pub(crate) rule: Option<crate::colorcfg::RuleEdit>,
    /// The Storage radio: 0 Portable, 1 System.
    pub(crate) storage: i32,
    /// The index state for the Search section (None until it is read).
    pub(crate) search: Option<fxfm_ui_model::results::SearchStatus>,
}

fn strings(v: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

/// The right-click items that can be switched off (no separators).
fn menu_items() -> impl Iterator<Item = (&'static str, &'static str)> {
    CONTEXT_ITEMS.iter().flatten().copied()
}

/// The font list: the system font (""), then every installed family, plus any saved family
/// that is not installed (so a choice is never silently lost).
fn font_list(
    saved: &[&str],
    installed: Vec<String>,
    drawable: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut v = vec![String::new()];
    v.extend(installed.into_iter().filter(|f| drawable(f)));
    for f in saved {
        if !f.is_empty() && drawable(f) && !v.iter().any(|x| x == f) {
            v.push(f.to_string());
        }
    }
    v
}

/// A size field's text: empty for 0 (auto).
fn size_text(n: u32) -> String {
    if n == 0 {
        String::new()
    } else {
        n.to_string()
    }
}

/// A size field's value: 0 (auto) when empty, None when it is not a number.
fn size_value(t: &str) -> Option<u32> {
    let t = t.trim();
    if t.is_empty() {
        return Some(0);
    }
    t.parse::<u32>().ok().map(|n| {
        n.clamp(
            *fxfm_core::config::FONT_SIZES.start(),
            *fxfm_core::config::FONT_SIZES.end(),
        )
    })
}

fn font_index(fonts: &[String], family: &str) -> i32 {
    fonts.iter().position(|f| f == family).unwrap_or(0) as i32
}

/// The sizes an empty main or dialog size field stands for, from the sizes typed so far.
fn auto_sizes(w: &Settings, ui: &crate::MainWindow) -> (f32, f32) {
    let mut s = w.clone();
    if let Some(n) = size_value(&ui.get_opt_font_size()).filter(|n| *n > 0) {
        s.font_size = n;
    }
    s.main_font_size = size_value(&ui.get_opt_main_size()).unwrap_or(0);
    s.dialog_font_size = 0;
    (s.main_font_px(), s.main_font_px())
}

impl App {
    /// Install font file…: copies a font into the user's fonts folder.
    fn opt_install_font(&mut self) {
        let start = std::env::var("HOME")
            .map(|h| format!("{h}/Downloads"))
            .unwrap_or_default();
        crate::pickers::file(&start, |app, path| {
            let Some(dir) = fxfm_backend::fonts::user_font_dir() else {
                return app.message("Install font", "No home folder.");
            };
            match fxfm_backend::fonts::install_font(std::path::Path::new(&path), &dir) {
                Ok(dest) => app.message(
                    "Install font",
                    &format!(
                        "Installed {}. Restart fxfm to choose it under Fonts.",
                        dest.display()
                    ),
                ),
                Err(e) => app.message("Install font", &e),
            }
        });
    }

    pub(crate) fn configure_options(&mut self) {
        let work = self.settings.clone();
        let (editor, app_path, term) = match &work.editor {
            EditorConfig::System => (0, String::new(), String::new()),
            EditorConfig::App { path } => (1, path.clone(), String::new()),
            EditorConfig::Terminal { command } => (2, String::new(), command.clone()),
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_opt_term(term.into());
            ui.set_opt_font_size(work.font_size.to_string().into());
            ui.set_opt_main_size(size_text(work.main_font_size).into());
            ui.set_opt_dialog_size(size_text(work.dialog_font_size).into());
        }
        let fonts = font_list(
            &[
                &work.font_family,
                &work.main_font_family,
                &work.dialog_font_family,
            ],
            fxfm_backend::fonts::all_fonts(),
            crate::fontcheck::drawable,
        );
        self.optcfg = Some(OptEdit {
            work,
            editor,
            app_path,
            fonts,
            outputs: None,
            dirty: true,
            types: None,
            rule: None,
            storage: i32::from(self.storage.mode != fxfm_core::storage::StorageMode::Portable),
            search: None,
        });
        self.opt_search_fields();
        self.opt_search_reload();
        // The device list can take a moment (Core Audio): read it off the UI thread.
        std::thread::spawn(|| {
            let devices: Vec<OutputDevice> = fxfm_backend::audio::audio_outputs()
                .into_iter()
                .map(|d| OutputDevice {
                    name: d.name,
                    id: d.id,
                })
                .collect();
            crate::app::later(move |app| {
                if let Some(o) = &mut app.optcfg {
                    let saved = o.work.audio_output.clone();
                    o.outputs = Some(output_options(&devices, saved.as_deref()));
                    o.dirty = true;
                }
            });
        });
        self.focus_changed = true;
    }

    fn opt_close(&mut self) {
        crate::pickers::close_color();
        self.optcfg = None;
        self.focus_changed = true;
    }

    /// A control changed: `id` names it, `n` is the new index or 0/1 for a check box.
    pub fn opt_set(&mut self, id: &str, n: i32) {
        if id.starts_with("s-") {
            return self.opt_search_set(id, n != 0);
        }
        let Some(o) = &mut self.optcfg else {
            return;
        };
        o.dirty = true;
        let w = &mut o.work;
        let on = n != 0;
        let i = n.max(0) as usize;
        match id {
            "editor" => o.editor = n,
            "storage" => o.storage = n.clamp(0, 1),
            "family" => w.font_family = o.fonts.get(i).cloned().unwrap_or_default(),
            "main-family" => w.main_font_family = o.fonts.get(i).cloned().unwrap_or_default(),
            "dialog-family" => w.dialog_font_family = o.fonts.get(i).cloned().unwrap_or_default(),
            "install-font" => self.opt_install_font(),
            "icons" => w.icons = ICON_STYLES.get(i).map_or("finder", |s| s.0).to_string(),
            "thumbs" => w.thumb_size = THUMB_SIZES.get(i).copied().unwrap_or(0),
            "folder" => {
                w.folder_icon = match FOLDER_ICONS.get(i) {
                    Some((id, _)) if *id != "GenericFolderIcon" => id.to_string(),
                    _ => String::new(),
                }
            }
            "cmdline" => w.show_command_line = on,
            "fkeys" => w.show_fkey_bar = on,
            "drives" => w.show_drive_bar = on,
            "head" => w.show_panel_header = on,
            "tabs" => w.show_sort_tabs = on,
            "foot" => w.show_panel_footer = on,
            "output" => {
                if let Some(v) = o.outputs.as_ref().and_then(|l| l.get(i)) {
                    w.audio_output = (!v.value.is_empty()).then(|| v.value.clone());
                }
            }
            _ => {
                // "menu:<i>": a right-click item.
                if let Some(k) = id
                    .strip_prefix("menu:")
                    .and_then(|k| k.parse::<usize>().ok())
                {
                    if let Some((item, _)) = menu_items().nth(k) {
                        w.context_menu_off.retain(|x| x != item);
                        if !on {
                            w.context_menu_off.push(item.to_string());
                        }
                    }
                }
            }
        }
    }

    pub fn opt_button(&mut self, id: &str) {
        match id {
            "cancel" => self.opt_close(),
            "choose" => {
                crate::pickers::application(|app, p| {
                    if let Some(o) = &mut app.optcfg {
                        o.app_path = p;
                        o.editor = 1;
                        o.dirty = true;
                    }
                });
            }
            "ok" => self.opt_ok(),
            s if s.starts_with("s-") => self.opt_search_button(s),
            "storage-apply" => {
                if let Some(sel) = self.optcfg.as_ref().map(|o| o.storage) {
                    self.storage_apply(sel);
                }
            }
            _ => {}
        }
    }

    fn opt_ok(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.opt_search_numbers();
        let Some(o) = &mut self.optcfg else {
            return;
        };
        let term = ui.get_opt_term().trim().to_string();
        if o.editor == 1 && o.app_path.is_empty() {
            return self.message("Options", "Choose the editor application.");
        }
        if o.editor == 2 && term.is_empty() {
            return self.message("Options", "Enter the terminal command.");
        }
        let mut work = o.work.clone();
        work.editor = match o.editor {
            1 => EditorConfig::App {
                path: o.app_path.clone(),
            },
            2 => EditorConfig::Terminal { command: term },
            _ => EditorConfig::System,
        };
        match size_value(&ui.get_opt_font_size()) {
            Some(0) => work.font_size = Settings::default().font_size,
            Some(n) => work.font_size = n,
            None => return self.message("Options", "Enter the file list font size (8–40)."),
        }
        let Some(main) = size_value(&ui.get_opt_main_size()) else {
            return self.message(
                "Options",
                "Enter the main window font size (8–40), or leave it empty.",
            );
        };
        let Some(dialog) = size_value(&ui.get_opt_dialog_size()) else {
            return self.message(
                "Options",
                "Enter the dialog font size (8–40), or leave it empty.",
            );
        };
        work.main_font_size = main;
        work.dialog_font_size = dialog;
        match api::save_settings(&self.state, work.clone()) {
            Ok(_) => {
                self.settings = work;
                self.apply_settings(&ui);
                self.opt_close();
            }
            Err(e) => self.message("Error", &format!("Cannot save settings: {e}")),
        }
    }

    pub fn opt_key(&mut self, text: &str, m: SlintMods) -> bool {
        if self.dialogs.is_open() {
            return false;
        }
        if let Some(used) = self.types_key(text, m) {
            return used;
        }
        match text {
            "\u{1b}" => self.opt_close(),
            "\n" | "\r" => self.opt_ok(),
            _ => return false,
        }
        true
    }

    /// Puts the dialog on screen; the focus target while it is open.
    pub(crate) fn render_optcfg(&mut self) -> Option<i32> {
        let ui = self.ui.upgrade()?;
        let (storage_dir, storage_note, portable_ok) = self.storage_texts();
        let system_dir = self.storage.system_dir.clone();
        let system_dir = system_dir
            .strip_prefix(&self.home)
            .map_or(system_dir.clone(), |r| format!("~{r}"));
        let Some(o) = &mut self.optcfg else {
            if ui.get_optcfg().open {
                ui.set_optcfg(OptInfo::default());
                // Back to defaults, so the next open sets every Combo and Check again.
                ui.set_optcolors(Default::default());
                ui.set_typecfg(Default::default());
                ui.set_rulecfg(Default::default());
                ui.set_opt_search(Default::default());
            }
            return None;
        };
        let target = if o.rule.is_some() {
            12
        } else if o.types.is_some() {
            11
        } else {
            10
        };
        if !std::mem::take(&mut o.dirty) {
            return Some(target);
        }
        let w = &o.work;
        let style = icon_style(Some(&w.icons));
        let folder = FOLDER_ICONS
            .iter()
            .position(|(id, _)| *id == w.folder_icon)
            .unwrap_or(0);
        let (outputs, output) = match &o.outputs {
            Some(l) => {
                let cur = w.audio_output.clone().unwrap_or_default();
                (
                    l.iter().map(|x| x.label.clone()).collect(),
                    l.iter().position(|x| x.value == cur).unwrap_or(0),
                )
            }
            None => (
                vec![w.audio_output.clone().unwrap_or("System default".into())],
                0,
            ),
        };
        let off = &w.context_menu_off;
        let info = OptInfo {
            open: true,
            storage: o.storage,
            storage_dir: storage_dir.into(),
            storage_note: storage_note.into(),
            portable_ok,
            portable_label: if cfg!(target_os = "linux") {
                "Portable (fxfm-data next to fxfm)".into()
            } else {
                "Portable (fxfm-data next to fxfm.app)".into()
            },
            system_label: format!("System ({system_dir})").into(),
            editor: o.editor,
            app_path: o.app_path.as_str().into(),
            fonts: strings(o.fonts.iter().map(|f| {
                if f.is_empty() {
                    "System".to_string()
                } else {
                    f.clone()
                }
            })),
            family: font_index(&o.fonts, &w.font_family),
            main_family: font_index(&o.fonts, &w.main_font_family),
            dialog_family: font_index(&o.fonts, &w.dialog_font_family),
            list_name: w.font_family.as_str().into(),
            main_name: w.main_font_family.as_str().into(),
            dialog_name: w.dialog_font_family.as_str().into(),
            main_auto: auto_sizes(w, &ui).0,
            dialog_auto: auto_sizes(w, &ui).1,
            icon_names: strings(ICON_STYLES.iter().map(|s| s.1.to_string())),
            icons: ICON_STYLES.iter().position(|s| s.0 == style).unwrap_or(0) as i32,
            folder_names: strings(FOLDER_ICONS.iter().map(|s| s.1.to_string())),
            folder: folder as i32,
            folder_on: style == "finder" && !cfg!(target_os = "linux"),
            thumb_names: strings(THUMB_SIZES.iter().map(|&n| match n {
                0 => format!(
                    "Follow the file list font ({} pt)",
                    (w.list_font_px() * 6.0).round()
                ),
                n => format!("{n} pt"),
            })),
            thumb: THUMB_SIZES
                .iter()
                .position(|&n| n == w.thumb_size)
                .unwrap_or(0) as i32,
            linux: cfg!(target_os = "linux"),
            cmdline: w.show_command_line,
            fkeys: w.show_fkey_bar,
            drives: w.show_drive_bar,
            head: w.show_panel_header,
            tabs: w.show_sort_tabs,
            foot: w.show_panel_footer,
            menu_names: strings(menu_items().map(|(_, l)| l.to_string())),
            menu_on: ModelRc::new(VecModel::from(
                menu_items()
                    .map(|(id, _)| !off.iter().any(|x| x == id))
                    .collect::<Vec<bool>>(),
            )),
            outputs: strings(outputs),
            output: output as i32,
            outputs_ready: o.outputs.is_some(),
        };
        ui.set_optcfg(info);
        ui.set_opt_search(self.opt_search_info());
        self.render_colors();
        Some(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_list_starts_with_the_system_font_and_keeps_the_saved_one() {
        let all = |_: &str| true;
        let l = font_list(&["Monaco"], vec!["Menlo".into(), "Monaco".into()], all);
        assert_eq!(l, vec!["", "Menlo", "Monaco"]);
        assert_eq!(
            font_list(&[""], vec!["Menlo".into()], all),
            vec!["", "Menlo"]
        );
        assert_eq!(
            font_list(&["Gone", ""], vec!["Arial".into()], all),
            vec!["", "Arial", "Gone"]
        );
        // A family the renderer cannot draw is left out, installed or saved.
        let no_bitmap = |f: &str| f != "Bitmap";
        assert_eq!(
            font_list(
                &["Bitmap"],
                vec!["Bitmap".into(), "Menlo".into()],
                no_bitmap
            ),
            vec!["", "Menlo"]
        );
        assert_eq!(size_value(""), Some(0));
        assert_eq!(size_value(" 99 "), Some(40));
        assert_eq!(size_value("x"), None);
        assert_eq!(size_text(0), "");
    }

    #[test]
    fn menu_items_skip_separators() {
        assert!(menu_items().all(|(id, _)| !id.is_empty()));
        assert_eq!(menu_items().count(), CONTEXT_ITEMS.iter().flatten().count());
    }
}
