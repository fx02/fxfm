//! The main window's state on the UI thread: two panels (`fxfm_ui_model::panel`), the active
//! side, settings and keymap, and what each panel shows. Listing and folder sizes run on
//! worker threads; their results come back through the event loop.

use crate::keys::{self, SlintMods};
use crate::{Drive, FKey, MainWindow, PanelInfo, Row, Tab};
use fxfm_backend::state::AppState;
use fxfm_backend::{api, dirwatch::PanelWatch};
use fxfm_core::config::{
    Modifiers, PanelSort as SavedSort, PanelState, SessionState, Settings, Side, WindowGeom,
};
use fxfm_core::listing::{Entry, ListError};
use fxfm_core::volumes::{Volume, VolumeKind};
use fxfm_ui_model::archives::{display_location, RemoteArchives};
use fxfm_ui_model::drives::{disk_for, drive_target, DriveContext};
use fxfm_ui_model::history::HistoryItem;
use fxfm_ui_model::keys::{combo_from_event, modifier_map, IS_LINUX};
use fxfm_ui_model::layout::clamp_split;
use fxfm_ui_model::listing::{
    compile_type_rules, display_name, format_date, format_mode, format_size, free_line,
    fully_visible_rows, icon_kind, local_utc_offset, mark_summary, navigate, row_style, IconKind,
    NavigateOpts, Navigated, Outline, RowState, TypeMatcher,
};
use fxfm_ui_model::location::{is_search_location, join_location};
use fxfm_ui_model::panel::{EnterAction, NavOutcome, NavToken, Panel, PanelEntry, PanelKey};
use fxfm_ui_model::quicksearch::{quick_search_char, quick_search_mode, QuickSearchMode};
use fxfm_ui_model::sort::{panel_sort, PanelSort, SortBy};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// The sort tabs above each list (TC); Unsorted is a command only.
const SORT_TABS: [(&str, SortBy); 4] = [
    ("Name", SortBy::Name),
    ("Ext", SortBy::Ext),
    ("Size", SortBy::Size),
    ("Date", SortBy::Date),
];

/// The sort tabs' hover tips (the webview's titles).
const SORT_TIPS: [&str; 4] = [
    "Sort by name (Ctrl+F3); again: reverse",
    "Sort by extension (Ctrl+F4); again: reverse",
    "Sort by size, largest first (Ctrl+F6); again: reverse",
    "Sort by date/time, newest first (Ctrl+F5); again: reverse",
];

/// The F-key bar (same as the webview's).
const FKEYS: [(&str, &str); 7] = [
    ("F3 View", "cm_view"),
    ("F4 Edit", "cm_edit"),
    ("F5 Copy", "cm_copy"),
    ("F6 Move", "cm_move"),
    ("F7 NewFolder", "cm_mkdir"),
    ("F8 Delete", "cm_delete"),
    ("⌥F4 Exit", "cm_exit"),
];

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

/// Runs `f` on the app (UI thread only); None before start or while the app is busy (a
/// callback that fired from inside another one).
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let rc = APP.with(|a| a.borrow().clone())?;
    let mut app = rc.try_borrow_mut().ok()?;
    let r = f(&mut app);
    app.render();
    Some(r)
}

/// Runs `f` on the UI thread later (from any thread).
pub(crate) fn later(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        with(f);
    });
}

/// What to do after a navigation succeeded.
enum After {
    Nothing,
    /// Back/Forward moved: record it (dir, where the panel was).
    History(i32, HistoryItem),
    /// The first listing at start; on failure the home folder.
    Start,
    /// Alt+Down list: jumped to `back[index]` (where the panel was).
    Jumped(usize, HistoryItem),
}

struct PanelSide {
    panel: Panel,
    /// First row shown.
    top: usize,
    /// The cursor the rows were last drawn for (a moved cursor scrolls into view).
    drawn_cursor: Option<(String, usize)>,
    model: Rc<VecModel<Row>>,
    /// Thumbnails (TC Ctrl+Shift+F1) instead of columns.
    thumbs: bool,
    /// Wheel movement not yet a whole tile row (a trackpad sends a few pixels at a time).
    wheel_rest: f32,
}

pub struct App {
    pub(crate) state: Arc<AppState>,
    pub(crate) ui: slint::Weak<MainWindow>,
    sides: [PanelSide; 2],
    /// Each panel's folder tabs.
    pub(crate) tabs: [crate::tabs::FolderTabs; 2],
    pub(crate) active: usize,
    pub(crate) settings: Settings,
    pub(crate) keymap: BTreeMap<String, String>,
    titles: HashMap<String, String>,
    pub(crate) mods: Modifiers,
    pub(crate) qs_mode: QuickSearchMode,
    qs_miss: Option<String>,
    qs_timer: slint::Timer,
    pub(crate) volumes: Vec<Volume>,
    /// The saved SMB shares and their mounts (drives too).
    pub(crate) shares: Vec<fxfm_ui_model::servers::SmbShare>,
    /// Where the settings live (Options > Storage).
    pub(crate) storage: api::StorageInfo,
    matcher: TypeMatcher,
    pub(crate) row_h: f32,
    pub(crate) home: String,
    split: f64,
    window: Option<WindowGeom>,
    watch: PanelWatch,
    save_timer: slint::Timer,
    message: String,
    /// The strip shows an error: kept until the next key, drawn in the error colour.
    message_error: bool,
    message_timer: slint::Timer,
    pub(crate) archives: RemoteArchives,
    /// Server archives being downloaded (Enter again waits for the first).
    pub(crate) downloading: std::collections::HashSet<String>,
    /// Marked folders waiting for their size, per panel: one at a time (the backend cancels a
    /// panel's running size when the next one starts).
    sizes_waiting: [std::collections::VecDeque<(String, String)>; 2],
    sizing: [bool; 2],
    pub(crate) dialogs: crate::dialog::Dialogs,
    pub(crate) ops: crate::ops::Ops,
    pub(crate) dnd: crate::dnd::Dnd,
    pub(crate) popups: crate::popup::Popups,
    /// The text field with the keys (filter, command line), if any.
    pub(crate) field: crate::fields::Field,
    /// Ctrl+D > Configure… while open.
    pub(crate) hotcfg: Option<crate::hotcfg::HotEdit>,
    /// Configuration > Keyboard while open.
    pub(crate) kbcfg: Option<crate::kbcfg::KbEdit>,
    /// Configuration > Options while open.
    pub(crate) optcfg: Option<crate::optcfg::OptEdit>,
    /// Alt+F5 Pack files while open.
    pub(crate) pack: Option<crate::archive::PackEdit>,
    /// The pack job that just ended added to an existing archive.
    pub(crate) pack_added: bool,
    /// The format the Pack dialog last used (for the session).
    pub(crate) last_pack_format: String,
    /// The password form while open.
    pub(crate) secret: Option<crate::connect::SecretForm>,
    /// The server connection being made.
    pub(crate) connecting: Option<crate::connect::Connecting>,
    /// Ctrl+F while open, and its entry editor.
    pub(crate) srvcfg: Option<crate::srvcfg::SrvEdit>,
    pub(crate) srvedit: Option<crate::srvedit::SrvForm>,
    /// Ctrl+F groups the user closed (folder keys), for the session.
    pub(crate) server_closed: std::collections::HashSet<String>,
    /// Servers the user closed on purpose and has not connected again since: a job still
    /// running on one may report it as lost, which is no news.
    pub(crate) closed_on_purpose: std::collections::HashSet<String>,
    /// Servers with an open "Connection lost" question.
    pub(crate) lost_open: std::collections::HashSet<String>,
    /// Disk path -> the last folder visited on it (TC: each drive keeps a current folder).
    last_on_disk: HashMap<String, String>,
    /// Started from an App Translocation path: the session is not saved (no settings here).
    pub(crate) no_session: bool,
    /// Finder icons by `icon_key` (None: asked, or the system has none).
    icons: HashMap<String, Option<slint::Image>>,
    /// Pictures of image files for the thumbnail view.
    pub(crate) pictures: crate::thumbview::Pictures,
    /// Secondary windows' layouts (Synchronize dirs, Find files), saved with the session.
    pub(crate) layouts: std::collections::BTreeMap<String, serde_json::Value>,
    /// Server root -> the last folder visited there (the drive menu goes back to it).
    pub(crate) last_on_server: HashMap<String, String>,
    /// Bumped to stop waiting for Network's search.
    pub(crate) network_round: u64,
    /// The dialog's focus moved: put Slint's focus there on the next render.
    pub(crate) focus_changed: bool,
    focus_seq: i32,
    focus_target: i32,
    pub(crate) viewers: crate::viewer::Viewers,
    pub(crate) audio: crate::player::PlayerUi,
    pub(crate) stats: Option<crate::tools::StatsView>,
    pub(crate) opsdlg: Option<crate::tools::OpsView>,
    pub(crate) cmdb: Option<crate::cmdbrowse::CmdBrowser>,
    pub(crate) chmod: Option<crate::tools::ChmodEdit>,
    pub(crate) mr: Option<crate::mrename::MrEdit>,
    pub(crate) mr_memory: crate::mrename::MrMemory,
    pub(crate) find: crate::find::FindHost,
    pub(crate) sync: crate::syncdirs::SyncHost,
    /// Each side's results list (Find files, Ctrl+B) while it shows or may show one.
    pub(crate) results: [Option<crate::results::Results>; 2],
    /// Ctrl+B is reading a folder tree.
    pub(crate) branch_busy: bool,
    /// The server archive whose download note is open.
    pub(crate) download_note: Option<String>,
}

fn side_name(i: usize) -> &'static str {
    if i == 0 {
        "left"
    } else {
        "right"
    }
}

fn side_of(i: usize) -> Side {
    if i == 0 {
        Side::Left
    } else {
        Side::Right
    }
}

/// "#rrggbb" (or "#rgb") as a Slint color; black for junk.
pub(crate) fn color(hex: &str) -> slint::Color {
    let h = hex.trim_start_matches('#');
    let v = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0);
    // Byte slicing below needs ASCII ("#é12" would split a character).
    if !h.is_ascii() {
        return slint::Color::from_rgb_u8(0, 0, 0);
    }
    match h.len() {
        6 => slint::Color::from_rgb_u8(v(&h[0..2]), v(&h[2..4]), v(&h[4..6])),
        3 => {
            let d = |i: usize| v(&h[i..i + 1]) * 17;
            slint::Color::from_rgb_u8(d(0), d(1), d(2))
        }
        _ => slint::Color::from_rgb_u8(0, 0, 0),
    }
}

/// The volume containing `location` (longest path prefix).
fn volume_for<'a>(volumes: &'a [Volume], location: &str) -> Option<&'a Volume> {
    volumes
        .iter()
        .filter(|v| {
            let p = v.path.as_str();
            p == "/" || location == p || location.starts_with(&format!("{p}/"))
        })
        .max_by_key(|v| v.path.len())
}

fn saved_sort(s: PanelSort) -> SavedSort {
    SavedSort {
        by: s.by.id().to_string(),
        desc: s.desc,
    }
}

/// Opens `path` with its default app.
pub(crate) fn open_default(path: &str) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut cmd = std::process::Command::new(program);
    cmd.arg(path);
    api::spawn_detached(cmd)
}

impl App {
    /// Shows the window's first state and starts listing the saved folders.
    pub fn start(state: Arc<AppState>, ui: &MainWindow) {
        let boot = api::bootstrap(&state);
        let settings = boot.settings.clone();
        let session = boot.session.clone();
        let show_hidden = session.show_hidden.unwrap_or(true);
        let sort_of = |s: &Option<SavedSort>| {
            panel_sort(
                s.as_ref()
                    .and_then(|s| serde_json::to_value(s).ok())
                    .as_ref(),
            )
        };
        let side = |sort, thumbs| PanelSide {
            panel: Panel::new(sort, show_hidden),
            top: 0,
            drawn_cursor: None,
            model: Rc::new(VecModel::default()),
            thumbs,
            wheel_rest: 0.0,
        };
        let sides = [
            side(sort_of(&session.sort_left), session.thumbs_left),
            side(sort_of(&session.sort_right), session.thumbs_right),
        ];
        ui.set_left_rows(ModelRc::from(sides[0].model.clone()));
        ui.set_right_rows(ModelRc::from(sides[1].model.clone()));
        if let Some(w) = session.window.filter(|w| w.w >= 200 && w.h >= 150) {
            ui.window()
                .set_size(slint::LogicalSize::new(w.w as f32, w.h as f32));
            let (x, y) = (f64::from(w.x), f64::from(w.y));
            if on_screen(ui.window(), x, y, f64::from(w.w), f64::from(w.h)) {
                set_window_place(ui.window(), x, y);
            }
        }
        let mut app = App {
            volumes: api::list_volumes(&state),
            shares: crate::servers::read_shares(&state),
            storage: boot.storage.clone(),
            state,
            ui: ui.as_weak(),
            sides,
            tabs: [
                crate::tabs::FolderTabs::restored(session.tabs_left.clone(), session.tab_left),
                crate::tabs::FolderTabs::restored(session.tabs_right.clone(), session.tab_right),
            ],
            active: if session.active == Side::Right { 1 } else { 0 },
            keymap: boot.keymap.clone(),
            titles: boot
                .commands
                .iter()
                .map(|c| (c.id.clone(), c.title.clone()))
                .collect(),
            mods: modifier_map(&settings, IS_LINUX),
            qs_mode: quick_search_mode(&settings),
            qs_miss: None,
            qs_timer: slint::Timer::default(),
            matcher: compile_type_rules(if settings.colors.by_type {
                &settings.colors.type_rules
            } else {
                &[]
            }),
            row_h: 25.0,
            home: boot.home.clone(),
            split: clamp_split(session.split),
            window: session.window,
            watch: PanelWatch::default(),
            save_timer: slint::Timer::default(),
            message: String::new(),
            message_error: false,
            message_timer: slint::Timer::default(),
            archives: RemoteArchives::new(),
            downloading: Default::default(),
            sizes_waiting: Default::default(),
            sizing: [false; 2],
            dialogs: Default::default(),
            ops: Default::default(),
            dnd: Default::default(),
            popups: Default::default(),
            field: Default::default(),
            hotcfg: None,
            kbcfg: None,
            optcfg: None,
            pack: None,
            pack_added: false,
            last_pack_format: "zip".into(),
            secret: None,
            connecting: None,
            srvcfg: None,
            srvedit: None,
            server_closed: Default::default(),
            closed_on_purpose: Default::default(),
            lost_open: Default::default(),
            last_on_disk: HashMap::new(),
            no_session: false,
            icons: HashMap::new(),
            pictures: Default::default(),
            layouts: session.layouts.clone(),
            last_on_server: HashMap::new(),
            network_round: 0,
            focus_changed: false,
            focus_seq: 0,
            focus_target: 0,
            viewers: Default::default(),
            audio: Default::default(),
            stats: None,
            opsdlg: None,
            cmdb: None,
            chmod: None,
            mr: None,
            mr_memory: Default::default(),
            find: Default::default(),
            sync: Default::default(),
            results: [None, None],
            branch_busy: false,
            download_note: None,
            settings,
        };
        app.apply_settings(ui);
        app.set_menus();
        ui.set_version(env!("CARGO_PKG_VERSION").into());
        let panels = [session.left.clone(), session.right.clone()];
        for (i, p) in panels.into_iter().enumerate() {
            let p = p.unwrap_or(PanelState {
                location: app.home.clone(),
                cursor_name: None,
            });
            app.go_with(i, &p.location, p.cursor_name, true, After::Start);
        }
        APP.with(|a| *a.borrow_mut() = Some(Rc::new(RefCell::new(app))));
        connect(ui);
        with(|_| ());
        let edits: Vec<fxfm_ui_model::archives::PendingEdit> = boot
            .pending_edits
            .iter()
            .map(|e| fxfm_ui_model::archives::PendingEdit {
                location: e.location.clone(),
                local: e.local.clone(),
            })
            .collect();
        with(|app| app.pending_edits(edits));
        with(|app| app.auto_connect_shares());
        with(|app| app.translocation_dialog());
        with(|app| app.first_run_conflict_hint());
    }

    /// First run: warns once when a (default) binding is one macOS takes first.
    fn first_run_conflict_hint(&mut self) {
        if self.settings.conflict_hint_shown {
            return;
        }
        let conflicts = self
            .state
            .keymap
            .lock()
            .map(|k| k.system_conflicts(&self.settings.modifiers))
            .unwrap_or_default();
        if conflicts.is_empty() {
            return;
        }
        self.settings.conflict_hint_shown = true;
        if let Err(e) = api::save_settings(&self.state, self.settings.clone()) {
            eprintln!("fxfm-native: save_settings: {e}");
        }
        let lines = conflicts
            .iter()
            .filter_map(|(c, _)| c.parse::<fxfm_core::keymap::KeyCombo>().ok())
            .map(|c| fxfm_ui_model::dialogs::conflict_message(&c, &self.mods))
            .collect();
        let buttons = vec![
            crate::dialog::Btn::new("Open Keyboard Shortcuts", Some("open")),
            crate::dialog::Btn::new("OK", None),
        ];
        self.ask(
            crate::dialog::Spec::new("Keyboard", lines, buttons),
            |app, a| {
                if a.value == Some("open") {
                    if let Err(e) = api::open_keyboard_settings() {
                        app.show_error(e);
                    }
                }
            },
        );
    }

    /// The first denied folder explains Full Disk Access (once: kept in the settings).
    fn fda_hint(&mut self) {
        if self.settings.fda_hint_shown || !cfg!(target_os = "macos") {
            return;
        }
        self.settings.fda_hint_shown = true;
        if let Err(e) = api::save_settings(&self.state, self.settings.clone()) {
            eprintln!("fxfm-native: save_settings: {e}");
        }
        let lines = vec![
            "fxfm needs Full Disk Access to open some folders (Mail, Messages, Safari, other apps' data).".to_string(),
            "Turn on fxfm in System Settings → Privacy & Security → Full Disk Access, then restart fxfm.".to_string(),
        ];
        let buttons = vec![
            crate::dialog::Btn::new("Open Settings", Some("open")),
            crate::dialog::Btn::new("Later", None),
        ];
        self.ask(
            crate::dialog::Spec::new("Full Disk Access", lines, buttons),
            |app, a| {
                if a.value == Some("open") {
                    if let Err(e) = api::open_fda_settings() {
                        app.show_error(e);
                    }
                }
            },
        );
    }

    /// Started from an App Translocation path: before anything else, offer the quarantine
    /// fix (it restarts fxfm) or a run without the portable settings. Either way this run
    /// keeps no session.
    fn translocation_dialog(&mut self) {
        if !self.state.translocated {
            return;
        }
        self.no_session = true;
        let app_path = std::env::current_exe()
            .ok()
            .and_then(|exe| fxfm_backend::translocation::original_path(&exe))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/path/to/fxfm.app".into());
        let quoted = format!("'{}'", app_path.replace('\'', "'\\''"));
        let lines = vec![
            "macOS started fxfm from a temporary read-only location, so your settings next to the app can't be found.".to_string(),
            "To fix it, fxfm removes the quarantine flag and starts again. The same in Terminal:".to_string(),
            format!("xattr -dr com.apple.quarantine {quoted}"),
        ];
        let buttons = vec![
            crate::dialog::Btn::new("Fix and restart", Some("fix")),
            crate::dialog::Btn::new("Continue without settings", None),
        ];
        self.ask(
            crate::dialog::Spec::new("fxfm", lines, buttons),
            |app, a| {
                if a.value != Some("fix") {
                    return;
                }
                match fxfm_backend::translocation::fix_quarantine() {
                    Ok(()) => {
                        let _ = slint::quit_event_loop();
                    }
                    Err(e) => {
                        app.message("fxfm", &format!("Cannot fix it: {e}"));
                        app.translocation_dialog();
                    }
                }
            },
        );
    }

    pub(crate) fn apply_settings(&mut self, ui: &MainWindow) {
        // F-key bar entries with a modifier show the Mac keys in use (Exit: Alt+F4).
        let mods = modifier_map(&self.settings, IS_LINUX);
        let fkeys: Vec<FKey> = FKEYS
            .iter()
            .map(|(label, cmd)| FKey {
                label: if *cmd == "cm_exit" {
                    let key = fxfm_ui_model::keys::combo_label("Alt+F4", mods, IS_LINUX);
                    format!("{key} Exit").into()
                } else {
                    (*label).into()
                },
                cmd: (*cmd).into(),
            })
            .collect();
        ui.set_fkeys(ModelRc::new(VecModel::from(fkeys)));
        let s = &self.settings;
        self.matcher = compile_type_rules(if s.colors.by_type {
            &s.colors.type_rules
        } else {
            &[]
        });
        let font = s.list_font_px();
        self.row_h = (font * 1.47).round();
        ui.set_font_size(font);
        ui.set_row_h(self.row_h);
        // "" = the system font (Slint's default), as in the webview.
        ui.set_list_font(SharedString::from(crate::fontcheck::family_or_system(
            s.font_family.as_str(),
        )));
        ui.set_chrome_font(s.main_font_px());
        ui.set_main_family(SharedString::from(crate::fontcheck::family_or_system(
            s.main_font_family.as_str(),
        )));
        ui.set_dialog_font(s.dialog_font_px());
        ui.set_dialog_family(SharedString::from(crate::fontcheck::family_or_system(
            s.dialog_font_family.as_str(),
        )));
        // Drawn icons: Finder's fall back to the classic ones until they arrive.
        ui.set_icon_style(match s.icons.as_str() {
            "outline" => 1,
            "emoji" => 2,
            _ => 0,
        });
        ui.set_list_bg(color(&s.colors.background));
        ui.set_show_drives(s.show_drive_bar);
        ui.set_show_head(s.show_panel_header);
        ui.set_show_tabs(s.show_sort_tabs);
        ui.set_show_foot(s.show_panel_footer);
        ui.set_show_fkeys(s.show_fkey_bar);
        ui.set_split(self.split as f32);
    }

    fn panel(&mut self, i: usize) -> &mut Panel {
        &mut self.sides[i].panel
    }

    pub(crate) fn panel_ref(&self, i: usize) -> &Panel {
        &self.sides[i].panel
    }

    pub(crate) fn panel_mut(&mut self, i: usize) -> &mut Panel {
        &mut self.sides[i].panel
    }

    /// Both panels again (after an operation).
    pub(crate) fn refresh_all(&mut self) {
        self.refresh(0);
        self.refresh(1);
    }

    /// The other panel, when it shows something else than side `i`... or the same folder.
    pub(crate) fn refresh_all_but(&mut self, i: usize) {
        self.refresh(1 - i);
    }

    /// Re-lists side `i` (when it still shows `dir`) with the cursor on `name`.
    pub(crate) fn refresh_with_cursor(&mut self, i: usize, dir: &str, name: Option<String>) {
        if self.sides[i].panel.location != dir {
            return;
        }
        let Some(token) = self.sides[i].panel.start_nav(dir, true) else {
            return;
        };
        self.list(i, token, dir.to_string(), name, true, After::Nothing);
    }

    fn active_panel(&mut self) -> &mut Panel {
        let a = self.active;
        self.panel(a)
    }

    fn other(&self) -> usize {
        1 - self.active
    }

    // ------------------------------------------------------------------ navigation

    pub fn go(&mut self, i: usize, target: &str, cursor_name: Option<String>) {
        self.go_with(i, target, cursor_name, true, After::Nothing);
    }

    fn go_with(
        &mut self,
        i: usize,
        target: &str,
        cursor_name: Option<String>,
        history: bool,
        after: After,
    ) {
        let Some(token) = self.panel(i).start_nav(target, false) else {
            return;
        };
        self.list(i, token, target.to_string(), cursor_name, history, after);
    }

    /// Re-lists side `i`'s folder, keeping cursor and marks (not while a navigation runs).
    fn refresh(&mut self, i: usize) {
        let p = self.panel(i);
        if p.location.is_empty() {
            return;
        }
        let location = p.location.clone();
        let cursor = p.cursor_name().map(str::to_string);
        let Some(token) = p.start_nav(&location, true) else {
            return;
        };
        self.list(i, token, location, cursor, true, After::Nothing);
    }

    fn list(
        &mut self,
        i: usize,
        token: NavToken,
        target: String,
        cursor_name: Option<String>,
        history: bool,
        after: After,
    ) {
        if fxfm_ui_model::location::is_search_location(&target) {
            self.list_results(i, token, cursor_name, history);
            return;
        }
        let state = self.state.clone();
        let current = self.panel(i).location.clone();
        std::thread::spawn(move || {
            let list = |loc: &str| api::list_dir(&state, loc, true);
            let nearest =
                |loc: &str| -> Result<String, ListError> { Ok(api::nearest_existing(&state, loc)) };
            let opts = NavigateOpts {
                cursor_name,
                nearest: Some(&nearest),
            };
            let r = navigate(&current, &target, &list, &opts);
            later(move |app| app.listed(i, token, r, history, after, &target));
        });
    }

    fn listed(
        &mut self,
        i: usize,
        token: NavToken,
        r: Result<Navigated, ListError>,
        history: bool,
        after: After,
        target: &str,
    ) {
        let before = self.panel(i).location.clone();
        match self.panel(i).finish_nav(token, r, history) {
            NavOutcome::Superseded => {}
            NavOutcome::Failed(e) => {
                let inner = match &e {
                    ListError::NotFound(m)
                    | ListError::PermissionDenied(m)
                    | ListError::NotADirectory(m)
                    | ListError::Io(m) => m.clone(),
                };
                // A listing that needs a password: ask, then list again.
                let again = target.to_string();
                let shown = format!("{target}: {e}");
                if self.ask_password(&inner, move |app, ok| {
                    if ok {
                        app.go(i, &again, None);
                    } else {
                        app.show_message(shown);
                    }
                }) {
                    return;
                }
                if matches!(after, After::Start) && self.panel(i).location.is_empty() {
                    let home = self.home.clone();
                    self.go(i, &home, None);
                } else {
                    self.show_error(format!("{target}: {e}"));
                }
                if matches!(e, ListError::PermissionDenied(_)) {
                    self.fda_hint();
                }
            }
            NavOutcome::Done => {
                match after {
                    After::History(dir, here) => self.panel(i).history_moved(dir, here),
                    After::Jumped(index, here) => self.panel(i).history_jumped(index, here),
                    _ => {}
                }
                let loc = self.panel(i).location.clone();
                if loc != before && self.field == crate::fields::Field::Filter(i) {
                    self.field = crate::fields::Field::None;
                    self.focus_changed = true;
                }
                if let Some(root) = fxfm_ui_model::location::remote_root(&loc) {
                    self.last_on_server.insert(root, loc.clone());
                }
                if let Some(d) = disk_for(&self.volumes, &loc) {
                    self.last_on_disk.insert(d.path.clone(), loc.clone());
                }
                // Away from a results list: it is gone (Back does not return to it).
                self.results[i] = None;
                if loc != before {
                    self.sides[i].top = 0;
                    let _ =
                        self.watch
                            .watch_panel_folder(&self.state.host, side_name(i), Some(loc));
                }
                self.schedule_save();
            }
        }
    }

    /// A results list was put on side `i` (from a folder).
    pub(crate) fn results_shown(&mut self, i: usize) {
        self.sides[i].top = 0;
        let _ = self
            .watch
            .watch_panel_folder(&self.state.host, side_name(i), None);
        self.schedule_save();
    }

    fn go_parent(&mut self, i: usize) {
        let back = self.results_back(i);
        if let Some(t) = self.sides[i]
            .panel
            .parent_target(&self.archives, back.as_ref())
        {
            self.go(i, &t.location, t.cursor_name);
        }
    }

    /// Root of the current volume ("/" for the home folder and the boot disk).
    fn go_root(&mut self, i: usize) {
        let here = self.sides[i].panel.location.clone();
        let root = match volume_for(&self.volumes, &here) {
            Some(v) if v.kind != VolumeKind::Home => v.path.clone(),
            _ => "/".to_string(),
        };
        self.go(i, &root, None);
    }

    fn go_history(&mut self, dir: i32) {
        let a = self.active;
        let p = &self.sides[a].panel;
        let Some(to) = p.history_target(dir) else {
            return;
        };
        let here = HistoryItem {
            location: p.location.clone(),
            cursor_name: p.cursor_name().map(str::to_string),
        };
        self.go_with(
            a,
            &to.location,
            to.cursor_name,
            false,
            After::History(dir, here),
        );
    }

    /// Alt+Down list: goes to `back[index]` of side `i`.
    pub(crate) fn go_back_to(&mut self, i: usize, index: usize) {
        let p = &self.sides[i].panel;
        let Some(to) = p.back.get(index).cloned() else {
            return;
        };
        let here = HistoryItem {
            location: p.location.clone(),
            cursor_name: p.cursor_name().map(str::to_string),
        };
        self.go_with(
            i,
            &to.location,
            to.cursor_name,
            false,
            After::Jumped(index, here),
        );
    }

    /// A drive from the drive bar or menu: its current folder (see `drive_target`).
    pub(crate) fn go_drive(&mut self, i: usize, path: &str) {
        let Some(vol) = self.volumes.iter().find(|v| v.path == path) else {
            self.go(i, path, None);
            return;
        };
        let to = drive_target(
            vol,
            &DriveContext {
                volumes: &self.volumes,
                here: &self.sides[i].panel.location,
                other: &self.sides[1 - i].panel.location,
                last: &self.last_on_disk,
            },
        );
        self.go(i, &to, None);
    }

    pub(crate) fn enter_side(&mut self, i: usize) {
        self.enter(i);
    }

    fn enter(&mut self, i: usize) {
        let back = self.results_back(i);
        match self.sides[i]
            .panel
            .enter_action(&self.archives, back.as_ref())
        {
            EnterAction::Nothing => {}
            EnterAction::Go {
                location,
                cursor_name,
            } => self.go(i, &location, cursor_name),
            // A disk image (.img): entered when it is an ISO/UDF image (Office ships them so),
            // else opened with its application.
            EnterAction::OpenDefault(path)
                if path.to_lowercase().ends_with(".img")
                    && fxfm_ui_model::location::parse_remote(&path).is_none() =>
            {
                self.open_by_content_or(i, path, true)
            }
            EnterAction::OpenDefault(path) => self.open_default_copy(i, path, false),
            // A link on a server: opened as a file; when it is a folder, entered.
            EnterAction::OpenLink(path) => self.open_default_copy(i, path, true),
            EnterAction::RemoteArchive(path) => self.enter_remote_archive(i, path, false),
            EnterAction::Message(m) => self.show_message(m),
        }
    }

    /// Enter on an archive on a server: a tracked local copy is downloaded (changes are
    /// offered for upload back, `edit://changed`) and entered; [..] at its root goes back.
    fn enter_remote_archive(&mut self, i: usize, path: String, by_content: bool) {
        if !self.downloading.insert(path.clone()) {
            return;
        }
        let state = self.state.clone();
        let parent = self.panel_ref(i).location.clone();
        let note = format!(
            "Downloading {}…",
            fxfm_ui_model::location::last_component(&path)
        );
        self.show_message(note.clone());
        // After 300 ms a note with the bytes so far and Cancel (also Esc), as in the webview.
        let p = path.clone();
        let n = note.clone();
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            with(|app| {
                if !app.downloading.contains(&p) {
                    return;
                }
                let mut spec = crate::dialog::Spec::new(
                    "Download",
                    vec![n],
                    vec![crate::dialog::Btn::new("Cancel", None)],
                );
                spec.job = Some(DOWNLOAD_NOTE);
                app.download_note = Some(p.clone());
                app.ask(spec, move |_, _| api::cancel_download(p));
            });
        });
        std::thread::spawn(move || {
            let r = api::open_remote_archive(&state, &path, by_content);
            later(move |app| {
                app.downloading.remove(&path);
                if app.download_note.as_deref() == Some(path.as_str()) {
                    app.download_note = None;
                    app.close_job_dialogs(DOWNLOAD_NOTE);
                }
                if !app.message_error && app.message == note {
                    app.show_message(String::new());
                }
                match r {
                    // Only if the panel is still where Enter was pressed.
                    Ok(local) if app.panel_ref(i).location == parent => {
                        if by_content {
                            fxfm_ui_model::location::add_content_archive(&local);
                        }
                        app.archives.insert(local.clone(), parent);
                        app.go(i, &local, None);
                    }
                    Ok(_) => {}
                    Err(e) if e == api::NOT_AN_ARCHIVE => {}
                    Err(e) if e == "Download cancelled" => app.show_message(format!(
                        "Download of {} cancelled",
                        fxfm_ui_model::location::last_component(&path)
                    )),
                    Err(e) => app.show_error(format!("Cannot open {path}: {e}")),
                }
            });
        });
    }

    /// `download://progress`: the bytes so far in the open download note.
    fn download_progress(&mut self, p: &serde_json::Value) {
        let loc = p.get("location").and_then(|v| v.as_str()).unwrap_or("");
        if self.download_note.as_deref() != Some(loc) {
            return;
        }
        let n = |k: &str| p.get(k).and_then(serde_json::Value::as_i64).unwrap_or(0);
        let (done, total) = (n("done"), n("total"));
        let name = fxfm_ui_model::location::last_component(loc);
        let mut line = format!(
            "Downloading {name}… {} / {} bytes",
            fxfm_ui_model::format::group_thousands(done),
            fxfm_ui_model::format::group_thousands(total)
        );
        if total > 0 {
            line.push_str(&format!(" ({} %)", (done * 100 / total).min(100)));
        }
        if let Some(spec) = self
            .dialogs
            .front_mut()
            .filter(|d| d.job == Some(DOWNLOAD_NOTE))
        {
            spec.lines = vec![line];
        }
    }

    /// Panel `i`'s folder for the command line: a results list uses the folder it came from.
    pub(crate) fn work_folder(&self, i: usize) -> String {
        let p = &self.sides[i].panel.location;
        let back = self.results[i].as_ref().map(|r| r.back.location.as_str());
        if back.is_some() || fxfm_ui_model::location::is_search_location(p) {
            return back
                .filter(|l| !l.is_empty())
                .unwrap_or(self.home.as_str())
                .to_string();
        }
        p.clone()
    }

    /// Panel `i`'s folder for the hotlist: as `work_folder`, and the server folder for the
    /// local copy of an archive on a server.
    pub(crate) fn hotlist_folder(&self, i: usize) -> String {
        let work = self.work_folder(i);
        fxfm_ui_model::archives::remote_archive_of(&work, &self.archives).map_or(work, |a| a.parent)
    }

    /// The server `location` is on, also inside the local copy of one of its archives.
    pub(crate) fn server_of(&self, location: &str) -> Option<String> {
        let archive = fxfm_ui_model::archives::remote_archive_of(location, &self.archives);
        let loc = archive.as_ref().map_or(location, |a| a.parent.as_str());
        fxfm_ui_model::location::parse_remote(loc).map(|r| r.server)
    }

    /// Forgets the archive copies of server `name` (disconnecting removes the copies).
    pub(crate) fn forget_archives(&mut self, name: &str) {
        self.archives.retain(|_, parent| {
            fxfm_ui_model::location::parse_remote(parent).is_none_or(|r| r.server != name)
        });
    }

    /// Opens `path` with its default app; a file in an archive or on a server is copied out
    /// first (asking an archive's password). `link`: a server link, entered when it is a folder.
    pub(crate) fn open_default_copy(&mut self, i: usize, path: String, link: bool) {
        self.with_local_copy(i, path, link, |app, local| {
            if let Err(e) = open_default(&local) {
                app.show_error(format!("Cannot open: {e}"));
            }
        });
    }

    /// Runs `then` with a path on this computer for `path`: itself when local, else a copy
    /// taken out of its archive or downloaded from its server (asking for an archive
    /// password when one is needed). `link`: a server folder link goes into the folder.
    pub(crate) fn with_local_copy(
        &mut self,
        i: usize,
        path: String,
        link: bool,
        then: impl FnOnce(&mut App, String) + Send + 'static,
    ) {
        if !api::needs_copy(&path) {
            return then(self, path);
        }
        let state = self.state.clone();
        let here = self.panel_ref(i).location.clone();
        let opening = format!(
            "Opening {}…",
            fxfm_ui_model::location::last_component(&path)
        );
        self.show_message(opening.clone());
        std::thread::spawn(move || {
            let r = api::view_copy(&state, &path);
            later(move |app| {
                // "Opening…" goes when done; any other message stays.
                if !app.message_error && app.message == opening {
                    app.show_message(String::new());
                }
                match r {
                    Ok(local) => then(app, local.to_string_lossy().into_owned()),
                    Err(e) if link && e == fxfm_ui_model::remote::REMOTE_FOLDER_REFUSED => {
                        if app.panel_ref(i).location == here {
                            app.go(i, &path, None);
                        }
                    }
                    Err(e) => {
                        let again = path.clone();
                        let asked = app.ask_password(&e, move |app, ok| {
                            if ok {
                                app.with_local_copy(i, again, link, then);
                            }
                        });
                        if !asked {
                            app.show_error(format!("Cannot open: {e}"));
                        }
                    }
                }
            });
        });
    }

    /// Ctrl+PgDn: as Enter for folders and archives; a file with another name (local, inside
    /// an archive or on a server) opens as an archive when its content is one (TC: "also self
    /// extracting .EXE archives").
    fn open_archive(&mut self, i: usize) {
        let back = self.results_back(i);
        match self.sides[i]
            .panel
            .enter_action(&self.archives, back.as_ref())
        {
            EnterAction::OpenDefault(path) => {
                if fxfm_ui_model::location::parse_remote(&path).is_some() {
                    return self.enter_remote_archive(i, path, true);
                }
                self.open_by_content_or(i, path, false);
            }
            _ => self.enter(i),
        }
    }

    /// Ctrl+PgDn on a local file or one inside an archive, off the UI thread (an archive
    /// entry is taken out first); asks for the archive's password when it needs one.
    /// `or_default`: a file that is no archive opens with its application instead.
    fn open_by_content_or(&mut self, i: usize, path: String, or_default: bool) {
        let state = self.state.clone();
        let here = self.panel_ref(i).location.clone();
        std::thread::spawn(move || {
            let r = api::open_archive_by_content(&state, &path);
            later(move |app| match r {
                Ok(true) if app.panel_ref(i).location == here => {
                    fxfm_ui_model::location::add_content_archive(&path);
                    app.go(i, &path, None);
                }
                Ok(false) if or_default => app.open_default_copy(i, path, false),
                Ok(_) => {}
                Err(e) => {
                    let again = path.clone();
                    let asked = app.ask_password(&e, move |app, ok| {
                        if ok {
                            app.open_by_content_or(i, again, or_default);
                        }
                    });
                    if !asked {
                        app.show_error(e);
                    }
                }
            });
        });
    }

    // ------------------------------------------------------------------ events

    /// An event from the backend (`Host::emit`).
    pub fn on_event(&mut self, event: &str, payload: serde_json::Value) {
        match event {
            "folder://changed" => {
                let Some(path) = payload.get("path").and_then(|p| p.as_str()) else {
                    return;
                };
                for i in 0..2 {
                    if self.sides[i].panel.location == path {
                        self.refresh(i);
                    }
                }
            }
            e if e.starts_with("job://") => self.job_event(e, payload),
            "edit://changed" => self.edit_changed(&payload),
            "download://progress" => self.download_progress(&payload),
            fxfm_backend::audio::STATE_EVENT => self.audio_event(payload),
            "search://batch" => self.find_event(event, payload),
            "search://status" => {
                if let Ok(s) = serde_json::from_value(payload.clone()) {
                    self.opt_search_status(s);
                }
                self.find_event(event, payload);
            }
            fxfm_backend::remote::CONNECTIONS_CHANGED => {
                let lost: Vec<String> = payload
                    .get("lost")
                    .and_then(|l| serde_json::from_value(l.clone()).ok())
                    .unwrap_or_default();
                self.servers_lost(&lost);
            }
            fxfm_backend::dragdrop::ENDED_EVENT => self.drag_ended(&payload),
            "volumes://changed" | fxfm_backend::volwatch::SPACE_EVENT => {
                if let Ok(v) = serde_json::from_value::<Vec<Volume>>(payload) {
                    self.volumes = v;
                }
            }
            _ => {}
        }
    }

    /// Reads the drive list again (a share was mounted or unmounted).
    pub(crate) fn refresh_volumes(&mut self) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let v = api::list_volumes(&state);
            let s = crate::servers::read_shares(&state);
            crate::app::later(move |app| {
                app.volumes = v;
                app.shares = s;
            });
        });
    }

    // ------------------------------------------------------------------ commands

    fn dispatch(&mut self, id: &str) {
        let a = self.active;
        match id {
            "cm_switch_panel" => self.set_active(self.other()),
            "cm_command_browser" => self.show_command_browser(),
            "cm_src_full" | "cm_src_thumbs" => {
                let on = id == "cm_src_thumbs";
                let s = &mut self.sides[self.active];
                if s.thumbs != on {
                    s.thumbs = on;
                    s.drawn_cursor = None;
                    self.schedule_save();
                }
            }
            "cm_new_tab" => self.tab_new(),
            "cm_close_tab" => self.tab_close(a, None),
            "cm_next_tab" => self.tab_step(1),
            "cm_prev_tab" => self.tab_step(-1),
            "cm_parent" => self.go_parent(a),
            "cm_open_archive" => self.open_archive(a),
            "cm_root" => self.go_root(a),
            "cm_mark" => {
                if let Some(dir) = self.active_panel().toggle_mark() {
                    self.size_folder(a, dir);
                }
            }
            "cm_invert" => self.active_panel().invert_marks(),
            "cm_mark_all" => self.active_panel().mark_all(),
            "cm_refresh" => {
                self.volumes = api::list_volumes(&self.state);
                self.refresh(a);
            }
            "cm_target_equal_source" => {
                let loc = self.sides[a].panel.location.clone();
                self.go(self.other(), &loc, None);
            }
            "cm_swap_panels" => {
                let l = &self.sides[0].panel;
                let r = &self.sides[1].panel;
                let (ll, lc) = (l.location.clone(), l.cursor_name().map(str::to_string));
                let (rl, rc) = (r.location.clone(), r.cursor_name().map(str::to_string));
                // As in TC, each panel's sort goes with its contents.
                let (ls, rs) = (l.sort, r.sort);
                self.sides[0].panel.sort = rs;
                self.sides[1].panel.sort = ls;
                self.results.swap(0, 1);
                // The folder tabs go with their panel's contents too.
                self.tabs.swap(0, 1);
                // Both show results: the location stays, so marks (by name) would stay too.
                if is_search_location(&ll) && is_search_location(&rl) {
                    self.sides[0].panel.clear_marks();
                    self.sides[1].panel.clear_marks();
                }
                self.go(0, &rl, rc);
                self.go(1, &ll, lc);
            }
            "cm_sort_by_name" => self.active_panel().sort_by(SortBy::Name),
            "cm_sort_by_ext" => self.active_panel().sort_by(SortBy::Ext),
            "cm_sort_by_size" => self.active_panel().sort_by(SortBy::Size),
            "cm_sort_by_date" => self.active_panel().sort_by(SortBy::Date),
            "cm_unsorted" => self.active_panel().sort_by(SortBy::None),
            "cm_reverse_order" => {
                let p = self.active_panel();
                let s = PanelSort {
                    by: p.sort.by,
                    desc: !p.sort.desc,
                };
                p.set_sort(s);
            }
            "cm_toggle_hidden" => {
                let on = !self.sides[0].panel.show_hidden;
                for s in &mut self.sides {
                    s.panel.set_show_hidden(on);
                }
            }
            "cm_back" => self.go_history(-1),
            "cm_forward" => self.go_history(1),
            "cm_exit" => self.exit(),
            "cm_copy" => self.copy_move("copy"),
            "cm_move" => self.copy_move("move"),
            "cm_delete" => self.delete_items(true),
            "cm_delete_permanent" => self.delete_items(false),
            "cm_mkdir" => {
                if !self.not_in_results() {
                    self.create_new(true);
                }
            }
            "cm_edit_new" => {
                if !self.not_in_results() {
                    self.create_new(false);
                }
            }
            "cm_rename" => {
                if !self.not_in_results() {
                    self.rename();
                }
            }
            "cm_view" => self.view_or_play(),
            "cm_stats" => self.show_stats(),
            "cm_operations" => self.show_operations(),
            "cm_chmod" => self.chmod_dialog(),
            "cm_multi_rename" => self.multi_rename(),
            "cm_search" => self.open_search(),
            "cm_sync_dirs" => self.sync_dirs(),
            "cm_feed_listbox" => self.feed_listbox(),
            "cm_edit" => self.edit(),
            "cm_undo" => self.undo_last(),
            "cm_copy_names_to_clip" => self.copy_names(false),
            "cm_copy_full_names_to_clip" => self.copy_names(true),
            "cm_copy_to_clipboard" => self.clip_files("copy"),
            "cm_cut_to_clipboard" => self.clip_files("move"),
            "cm_paste_from_clipboard" => self.paste_files(),
            "cm_drive_left" => self.drive_menu(0),
            "cm_drive_right" => self.drive_menu(1),
            "cm_history_list" => self.history_menu(),
            "cm_quick_filter" => self.open_filter(),
            "cm_hotlist" => self.hotlist_menu(),
            "cm_config_keyboard" => self.configure_keyboard(),
            "cm_config_options" => self.configure_options(),
            "cm_packfiles" => {
                if !self.not_in_results() {
                    self.pack_files();
                }
            }
            "cm_branch_view" => self.branch_view(),
            "cm_copy_share_links" => self.share_links_menu(),
            "cm_connect" => self.show_connect(),
            "cm_disconnect" => self.disconnect_active(),
            "cm_help_keys" => {
                let mods = self.mods;
                let label = |k: &str| {
                    k.parse::<fxfm_core::keymap::KeyCombo>()
                        .map(|c| c.label(&mods))
                        .unwrap_or_else(|_| k.to_string())
                };
                let rows = fxfm_ui_model::history::key_table_rows(
                    fxfm_core::keymap::COMMANDS,
                    &self.keymap,
                    &label,
                );
                self.show_table("Keyboard shortcuts", ["Menu", "Command", "Keys"], rows);
            }
            "cm_cmdline_focus" => self.focus_cmdline(),
            "cm_context_menu" => {
                let c = self.sides[a].panel.cursor;
                self.context_menu(a, Some(c), None);
            }
            "cm_mark_mask" => self.mark_by_mask(true),
            "cm_unmark_mask" => self.mark_by_mask(false),
            other => {
                let title = self.titles.get(other).cloned().unwrap_or(other.to_string());
                self.show_message(format!("Not in the native build yet: {title}"));
            }
        }
        if id.starts_with("cm_sort") || id == "cm_unsorted" || id == "cm_reverse_order" {
            self.schedule_save();
        }
        if id == "cm_toggle_hidden" || id == "cm_switch_panel" {
            self.schedule_save();
        }
    }

    pub(crate) fn set_active(&mut self, i: usize) {
        if self.active != i {
            self.sides[self.active].panel.quick_search_end();
            self.active = i;
            self.schedule_save();
        }
    }

    /// Computes a newly marked folder's size in the background (after the ones marked before).
    pub(crate) fn size_folder(&mut self, i: usize, dir: PanelEntry) {
        let location = self.sides[i].panel.location.clone();
        let waiting = &mut self.sizes_waiting[i];
        // Folders of a folder the panel has left are not sized any more.
        waiting.retain(|(l, _)| *l == location);
        if !waiting.iter().any(|(_, n)| *n == dir.entry.name) {
            waiting.push_back((location, dir.entry.name));
        }
        if !self.sizing[i] {
            self.size_next(i);
        }
    }

    fn size_next(&mut self, i: usize) {
        let Some((location, name)) = self.sizes_waiting[i].pop_front() else {
            self.sizing[i] = false;
            return;
        };
        self.sizing[i] = true;
        let state = self.state.clone();
        let path = join_location(&location, &name);
        std::thread::spawn(move || {
            let r = api::dir_size(&state, &path, side_of(i));
            later(move |app| {
                if let Ok((bytes, _)) = r {
                    app.sides[i].panel.set_dir_size(&location, &name, bytes);
                }
                app.size_next(i);
            });
        });
    }

    pub(crate) fn show_message(&mut self, text: String) {
        self.message = text;
        self.message_error = false;
        self.message_timer
            .start(slint::TimerMode::SingleShot, Duration::from_secs(6), || {
                with(|a| a.message.clear());
            });
    }

    /// An error stays until the next key, so it cannot pass unnoticed.
    pub(crate) fn show_error(&mut self, text: String) {
        self.message = text;
        self.message_error = true;
        self.message_timer.stop();
    }

    // ------------------------------------------------------------------ keys

    /// A key from the window; true when it was used.
    pub fn key(&mut self, text: &str, m: SlintMods) -> bool {
        // A key that reached the panels while a dialog or the progress window is up.
        if self.dialogs.is_open() {
            return self.dialog_key(text, m);
        }
        if self.popups.is_open() {
            return self.popup_key(text, m);
        }
        // A key for the panels: an error shown before it has been seen.
        if self.message_error {
            self.message_error = false;
            self.message.clear();
        }
        if self.hotcfg.is_some()
            || self.kbcfg.is_some()
            || self.optcfg.is_some()
            || self.pack.is_some()
            || self.secret.is_some()
            || self.srvcfg.is_some()
            || self.srvedit.is_some()
            || self.opsdlg.is_some()
            || self.chmod.is_some()
            || self.mr.is_some()
            || self.cmdb.is_some()
        {
            return false;
        }
        if self.focus_target == 3 {
            return self.progress_key(text, m);
        }
        let physical = crate::physical::take_code();
        let fn_held = crate::physical::fn_held();
        let combo = keys::key_event(text, m, physical)
            .and_then(|e| combo_from_event(&e, self.mods, fn_held));
        if std::env::var_os("FXFM_KEYLOG").is_some() {
            eprintln!(
                "fxfm-native: key {:?} {physical:?} {m:?} -> {combo:?}",
                text.escape_unicode().to_string()
            );
        }
        if self.quick_search_key(text, m, physical, combo.as_deref()) {
            return true;
        }
        let Some(combo) = combo else {
            return false;
        };
        if combo == "Escape" && self.escape_stops_branch() {
            return true;
        }
        if combo == "Escape" {
            let cmd = self
                .ui
                .upgrade()
                .map(|u| u.get_cmd_text().to_string())
                .unwrap_or_default();
            if self.escape_stops_audio(&cmd) {
                return true;
            }
        }
        // TC: with text in the command line, Enter runs it.
        if combo == "Enter" && self.enter_runs_cmdline() {
            return true;
        }
        if let Some(id) = self.keymap.get(&combo).cloned() {
            self.dispatch(&id);
            return true;
        }
        self.panel_key(&combo)
    }

    /// The command bound to `combo`.
    pub(crate) fn keymap_command(&self, combo: &str) -> Option<String> {
        self.keymap.get(combo).cloned()
    }

    pub(crate) fn panel_combo(&mut self, combo: &str) -> bool {
        self.panel_key(combo)
    }

    fn panel_key(&mut self, combo: &str) -> bool {
        let k = match combo {
            "Up" => PanelKey::Up,
            "Down" => PanelKey::Down,
            "PageUp" => PanelKey::PageUp,
            "PageDown" => PanelKey::PageDown,
            "Home" => PanelKey::Home,
            "End" => PanelKey::End,
            "Left" => PanelKey::Left,
            "Right" => PanelKey::Right,
            "Enter" => {
                self.enter(self.active);
                return true;
            }
            _ => return false,
        };
        let a = self.active;
        if self.sides[a].thumbs {
            let g = self.grid(a);
            let p = &mut self.sides[a].panel;
            let to = g.key(k, p.cursor, p.entries.len());
            p.set_cursor(to as i64);
            return true;
        }
        let (rows_h, top) = (self.list_height(a), self.sides[a].top);
        let row_h = self.row_h as f64;
        let page = ((rows_h / row_h).floor() as usize).saturating_sub(1).max(1);
        let n = self.sides[a].panel.entries.len();
        let visible = fully_visible_rows(top as f64 * row_h, row_h, rows_h, n);
        self.active_panel().key(k, page, visible);
        true
    }

    /// Quick search (TC Alt+letters); bound keys win over typing.
    fn quick_search_key(
        &mut self,
        text: &str,
        m: SlintMods,
        physical: Option<&str>,
        combo: Option<&str>,
    ) -> bool {
        let searching = self.active_panel().quick_search_text().is_some();
        if searching {
            let up = char::from(slint::platform::Key::UpArrow).to_string();
            let down = char::from(slint::platform::Key::DownArrow).to_string();
            let esc = char::from(slint::platform::Key::Escape).to_string();
            let back = char::from(slint::platform::Key::Backspace).to_string();
            if text == esc {
                self.quick_search_end();
                return true;
            }
            if text == back {
                self.active_panel().quick_search_back();
                self.qs_miss = None;
                self.quick_search_timer();
                return true;
            }
            if !m.shift && (text == up || text == down) {
                self.active_panel()
                    .quick_search_step(if text == up { -1 } else { 1 });
                self.quick_search_timer();
                return true;
            }
        }
        let bound = combo.is_some_and(|c| self.keymap.contains_key(c));
        let mut ch = keys::quick_search_event(text, m, physical)
            .and_then(|e| quick_search_char(&e, self.qs_mode));
        // Letters the US layout lacks (č, ž…): typed as they are when letters search alone.
        if ch.is_none()
            && self.qs_mode == QuickSearchMode::Letters
            && !(m.control || m.alt || m.meta)
            && keys::code_of(text).is_none()
        {
            let mut cs = text.chars();
            if let (Some(c), None) = (cs.next(), cs.next()) {
                if c.is_alphabetic() {
                    ch = Some(c.to_lowercase().collect());
                }
            }
        }
        if let (Some(ch), false) = (ch, bound) {
            self.qs_miss = self.active_panel().quick_search_type(&ch);
            self.quick_search_timer();
            return true;
        }
        if searching {
            self.quick_search_end();
        }
        false
    }

    pub(crate) fn quick_search_end(&mut self) {
        self.active_panel().quick_search_end();
        self.qs_miss = None;
        self.qs_timer.stop();
    }

    /// The box closes after 3 s without typing.
    fn quick_search_timer(&mut self) {
        self.qs_timer
            .start(slint::TimerMode::SingleShot, Duration::from_secs(3), || {
                with(|a| a.quick_search_end());
            });
    }

    // ------------------------------------------------------------------ mouse

    /// Rows (or tiles) side `i` has on screen now.
    pub(crate) fn sides_shown(&self, i: usize) -> usize {
        self.sides[i].model.row_count()
    }

    /// The entry index of visible row `row` of side `i`, if there is one.
    pub(crate) fn row_index(&self, i: usize, row: i32) -> Option<usize> {
        let k = self.sides[i].top + usize::try_from(row).ok()?;
        (k < self.sides[i].panel.entries.len()).then_some(k)
    }

    /// Brings the window to the front (a drop from another app leaves that app in front).
    pub(crate) fn focus_window(&self) {
        use slint::winit_030::WinitWindowAccessor;
        if let Some(ui) = self.ui.upgrade() {
            ui.window().with_winit_window(|w| w.focus_window());
        }
    }

    pub fn row_pressed(&mut self, i: usize, row: i32, ctrl: bool, shift: bool) {
        self.set_active(i);
        if row < 0 {
            return;
        }
        let idx = self.sides[i].top + row as usize;
        let p = &mut self.sides[i].panel;
        if idx >= p.entries.len() {
            return;
        }
        if shift {
            let c = p.cursor;
            p.mark_range(c, idx);
        } else if ctrl {
            p.toggle_at(idx);
        }
        p.set_cursor(idx as i64);
        // A clicked tile stays where it is: scrolling a part-shown row into view would put
        // another tile under the pointer for the second click of a double click.
        if self.sides[i].thumbs {
            let s = &mut self.sides[i];
            s.drawn_cursor = Some((s.panel.location.clone(), s.panel.cursor));
        }
    }

    pub fn row_double(&mut self, i: usize, row: i32) {
        let idx = self.sides[i].top + row.max(0) as usize;
        if idx < self.sides[i].panel.entries.len() {
            self.sides[i].panel.set_cursor(idx as i64);
            self.enter(i);
        }
    }

    pub fn wheel(&mut self, i: usize, delta: f32) {
        if self.sides[i].thumbs {
            let g = self.grid(i);
            // Two tile rows for each tile height the wheel moves, as in the list.
            let step = (g.tile_h / 2.0).max(1.0);
            let s = &mut self.sides[i];
            s.wheel_rest -= delta;
            let rows = (s.wheel_rest / step).trunc();
            s.wheel_rest -= rows * step;
            let tiles = rows as i64 * g.cols as i64;
            s.top = (s.top as i64 + tiles).max(0) as usize / g.cols * g.cols;
            return;
        }
        let rows = (-delta / self.row_h * 3.0).round() as i64;
        let s = &mut self.sides[i];
        s.top = (s.top as i64 + rows).max(0) as usize;
    }

    /// Side `i`'s thumbnail grid at the current list size and font.
    pub(crate) fn grid(&self, i: usize) -> crate::thumbview::Grid {
        let (_, _, w, h) = self.list_rect(i);
        crate::thumbview::Grid::new(
            w,
            h,
            self.settings.list_font_px(),
            self.row_h,
            self.settings.thumb_px(),
        )
    }

    /// Side `i` shows thumbnails.
    pub(crate) fn thumbs(&self, i: usize) -> bool {
        self.sides[i].thumbs
    }

    pub fn tab_clicked(&mut self, i: usize, tab: usize) {
        self.set_active(i);
        if let Some((_, by)) = SORT_TABS.get(tab) {
            self.sides[i].panel.sort_by(*by);
            self.schedule_save();
        }
    }

    pub fn drive_clicked(&mut self, i: usize, d: usize) {
        self.set_active(i);
        let drives = self.drives();
        if let Some(v) = drives.get(d).cloned() {
            self.pick_drive(i, &v);
        } else if let Some(c) =
            fxfm_backend::remote::list_connections(&self.state).get(d - drives.len())
        {
            let root = c.root.clone();
            self.go(i, &root, None);
        }
    }

    pub fn up(&mut self, i: usize) {
        self.set_active(i);
        self.go_parent(i);
    }

    pub fn root_dir(&mut self, i: usize) {
        self.set_active(i);
        self.go_root(i);
    }

    pub fn activate(&mut self, i: usize) {
        self.set_active(i);
    }

    pub fn command(&mut self, id: &str) {
        if id.is_empty() || self.dialogs.is_open() {
            return;
        }
        self.popup_close();
        self.dispatch(id);
    }

    /// As in TC: a right click on the splitter offers fixed splits.
    pub fn split_menu(&mut self, x: f32, y: f32) {
        if self.dialogs.is_open() || self.popups.is_open() {
            return;
        }
        let now = (self.split * 100.0).round() as i32;
        let splits = [20, 30, 40, 50, 60, 70, 80];
        let lines = splits
            .iter()
            .map(|&p| {
                let mark = if p == now { "  ✓" } else { "" };
                crate::popup::Line::item(format!("{p} / {}{mark}", 100 - p))
            })
            .collect();
        let sel = splits.iter().position(|&p| p == now).unwrap_or(3);
        self.popup((x, y), lines, sel, move |app, picked| {
            app.split_changed(splits[picked[0]] as f32 / 100.0);
        });
    }

    pub fn split_changed(&mut self, f: f32) {
        self.split = clamp_split(Some(f as f64));
        if let Some(ui) = self.ui.upgrade() {
            ui.set_split(self.split as f32);
        }
        self.schedule_save();
    }

    // ------------------------------------------------------------------ session

    /// Panel `i` as a folder tab (as the session keeps it).
    pub(crate) fn live_tab(&self, i: usize) -> fxfm_core::config::SavedTab {
        let p = &self.sides[i].panel;
        // A tab still opening (its listing has not come): the panel shows the old folder,
        // which must not be written into the new tab.
        if let Some(target) = p.pending_target() {
            let t = &self.tabs[i];
            if let Some(s) = t.list.get(t.cur).filter(|s| s.location == target) {
                return s.clone();
            }
            return fxfm_core::config::SavedTab {
                location: target.to_string(),
                cursor_name: None,
                sort: Some(saved_sort(p.sort)),
            };
        }
        let back = self.session_back(i);
        let s = fxfm_ui_model::results::session_location(
            &p.location,
            p.cursor_name(),
            back.as_ref(),
            &self.archives,
        );
        fxfm_core::config::SavedTab {
            location: s
                .as_ref()
                .map_or(p.location.clone(), |s| s.location.clone()),
            cursor_name: s.and_then(|s| s.cursor_name),
            sort: Some(saved_sort(p.sort)),
        }
    }

    /// Shows folder tab `t` in panel `i`: its sort, folder and cursor.
    pub(crate) fn load_tab(&mut self, i: usize, t: fxfm_core::config::SavedTab) {
        if let Some(sort) = &t.sort {
            self.sides[i].panel.sort = panel_sort(serde_json::to_value(sort).ok().as_ref());
        }
        let loc = if t.location.is_empty() {
            self.home.clone()
        } else {
            t.location
        };
        self.go(i, &loc, t.cursor_name);
    }

    fn session(&self) -> SessionState {
        let panel = |i: usize| {
            let p = &self.sides[i].panel;
            let back = self.session_back(i);
            fxfm_ui_model::results::session_location(
                &p.location,
                p.cursor_name(),
                back.as_ref(),
                &self.archives,
            )
            .map(|s| PanelState {
                location: s.location,
                cursor_name: s.cursor_name,
            })
        };
        let (tabs_left, tab_left) = self.tabs[0].saved(self.live_tab(0));
        let (tabs_right, tab_right) = self.tabs[1].saved(self.live_tab(1));
        SessionState {
            tabs_left,
            tabs_right,
            tab_left,
            tab_right,
            left: panel(0),
            right: panel(1),
            active: side_of(self.active),
            window: self.window,
            show_hidden: Some(self.sides[0].panel.show_hidden),
            split: Some(self.split),
            sort_left: Some(saved_sort(self.sides[0].panel.sort)),
            sort_right: Some(saved_sort(self.sides[1].panel.sort)),
            thumbs_left: self.sides[0].thumbs,
            thumbs_right: self.sides[1].thumbs,
            layouts: self.layouts.clone(),
        }
    }

    /// Remembers the session now and writes it a second later (one write for a burst).
    pub(crate) fn schedule_save(&mut self) {
        api::set_session(&self.state, self.session());
        self.save_timer
            .start(slint::TimerMode::SingleShot, Duration::from_secs(1), || {
                with(|a| a.save_now());
            });
    }

    /// Writes the session (with the window's place and size).
    pub fn save_now(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            if let Some((pos, w, h)) = window_place(ui.window()) {
                let (x, y) = pos
                    .map(|(x, y)| (x.round() as i32, y.round() as i32))
                    .or_else(|| self.window.as_ref().map(|g| (g.x, g.y)))
                    .unwrap_or((0, 0));
                self.window = Some(WindowGeom {
                    x,
                    y,
                    w: w.round() as u32,
                    h: h.round() as u32,
                });
            }
        }
        if self.no_session {
            return;
        }
        self.sync_keep_layout();
        self.find_keep_layout();
        if let Err(e) = api::save_session(&self.state, self.session()) {
            eprintln!("fxfm-native: saving session: {e}");
        }
    }

    // ------------------------------------------------------------------ drawing

    /// Side `i`'s list in window coordinates: x, y, width, height.
    pub(crate) fn list_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        let Some(ui) = self.ui.upgrade() else {
            return (0.0, 0.0, 0.0, 0.0);
        };
        if i == 0 {
            (
                ui.get_left_list_x(),
                ui.get_left_list_y(),
                ui.get_left_list_width(),
                ui.get_left_list_height(),
            )
        } else {
            (
                ui.get_right_list_x(),
                ui.get_right_list_y(),
                ui.get_right_list_width(),
                ui.get_right_list_height(),
            )
        }
    }

    /// Side `i`'s top-left corner in window coordinates.
    pub(crate) fn panel_corner(&self, i: usize) -> (f32, f32) {
        let Some(ui) = self.ui.upgrade() else {
            return (0.0, 0.0);
        };
        if i == 0 {
            (ui.get_left_x(), ui.get_left_y())
        } else {
            (ui.get_right_x(), ui.get_right_y())
        }
    }

    /// The first row side `i` shows.
    pub(crate) fn side_top(&self, i: usize) -> usize {
        self.sides[i].top
    }

    /// Below side `i`'s drive box (without the panel header: the panel's top-left corner).
    pub(crate) fn combo_point(&self, i: usize) -> (f32, f32) {
        let Some(ui) = self.ui.upgrade() else {
            return (0.0, 0.0);
        };
        let (cx, cy, px, py) = if i == 0 {
            (
                ui.get_left_combo_x(),
                ui.get_left_combo_y(),
                ui.get_left_x(),
                ui.get_left_y(),
            )
        } else {
            (
                ui.get_right_combo_x(),
                ui.get_right_combo_y(),
                ui.get_right_x(),
                ui.get_right_y(),
            )
        };
        if self.settings.show_panel_header {
            (cx, cy + 2.0)
        } else {
            (px, py)
        }
    }

    fn list_height(&self, i: usize) -> f64 {
        let Some(ui) = self.ui.upgrade() else {
            return 0.0;
        };
        (if i == 0 {
            ui.get_left_list_height()
        } else {
            ui.get_right_list_height()
        }) as f64
    }

    /// Puts the current state on screen (only changed rows are touched).
    pub fn render(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.render_player(&ui);
        for i in 0..2 {
            let info = self.render_side(i);
            if i == 0 {
                ui.set_left(info);
            } else {
                ui.set_right(info);
            }
        }
        ui.set_message(SharedString::from(self.message.as_str()));
        ui.set_message_error(self.message_error);
        ui.set_show_cmdline(self.settings.show_command_line);
        let here = &self.sides[self.active].panel.location;
        let info = self.search_info(self.active);
        let prompt = format!("{}>", display_location(here, &self.archives, info.as_ref()));
        if ui.get_prompt().as_str() != prompt {
            ui.set_prompt(prompt.into());
        }
        // Where keys go: the front dialog, else the progress window, else the panels.
        let progress = self.render_ops();
        let popup = self.render_popup();
        let hotcfg = self.render_hotcfg();
        let kbcfg = self.render_kbcfg();
        let optcfg = self.render_optcfg();
        let pack = self.render_pack();
        let secret = self.render_secret();
        let srvform = self.render_srvform();
        let srvcfg = self.render_srvcfg();
        let opsdlg = self.render_opsdlg();
        let cmdb = self.render_cmdb();
        let chmod = self.render_chmod();
        let mr = self.render_mr();
        let (target, sel) = match self.render_dialog() {
            Some(t) => t,
            // Drawn over Options (Storage opens it), so it takes the keys first.
            None if secret => (14, (0, 0)),
            None if cmdb => (22, (0, 0)),
            None if mr => (19, (0, 0)),
            None if chmod => (18, (0, 0)),
            None if opsdlg => (17, (0, 0)),
            None if hotcfg => (8, (0, 0)),
            None if kbcfg => (9, (0, 0)),
            None if optcfg.is_some() => (optcfg.unwrap_or(10), (0, 0)),
            None if srvform => (16, (0, 0)),
            None if srvcfg => (15, (0, 0)),
            None if pack => (13, (0, 0)),
            None if popup => (4, (0, 0)),
            None if progress => (3, (0, 0)),
            None => (self.field.target().unwrap_or(0), (0, 0)),
        };
        if target != self.focus_target || self.focus_changed {
            self.focus_target = target;
            self.focus_changed = false;
            self.focus_seq += 1;
            ui.set_focus_target(target);
            ui.set_sel_start(sel.0 as i32);
            ui.set_sel_end(sel.1 as i32);
            ui.set_focus_seq(self.focus_seq);
        }
    }

    /// Asks the system for the icons of `keys` (once each); the rows redraw when they arrive.
    fn fetch_icons(&mut self, keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        for k in &keys {
            self.icons.insert(k.clone(), None);
        }
        let decode = |png: &[u8]| -> Option<slint::Image> {
            let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .ok()?
                .into_rgba8();
            let (w, h) = img.dimensions();
            let buf =
                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(img.as_raw(), w, h);
            Some(slint::Image::from_rgba8(buf))
        };
        #[cfg(target_os = "linux")]
        {
            // GTK's icon theme only on the UI thread.
            later(move |app| {
                for k in keys {
                    let img = fxfm_backend::icons::icon_png(&k).and_then(|p| decode(&p));
                    app.icons.insert(k, img);
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        std::thread::spawn(move || {
            let pngs: Vec<(String, Option<Vec<u8>>)> = keys
                .into_iter()
                .map(|k| {
                    let png = fxfm_backend::icons::icon_png(&k);
                    (k, png)
                })
                .collect();
            later(move |app| {
                for (k, png) in pngs {
                    let img = png.and_then(|p| decode(&p));
                    app.icons.insert(k, img);
                }
            });
        });
    }

    fn render_side(&mut self, i: usize) -> PanelInfo {
        let row_h = self.row_h as f64;
        let list_h = self.list_height(i);
        let rows = ((list_h / row_h).floor() as usize).max(1);
        let active = i == self.active;
        let grid = self.grid(i);
        let colors = &self.settings.colors;
        let s = &mut self.sides[i];
        let thumbs = s.thumbs;
        let p = &s.panel;
        let n = p.entries.len();
        // A moved cursor (or another folder) scrolls the cursor into view.
        let now = Some((p.location.clone(), p.cursor));
        if s.drawn_cursor != now {
            s.drawn_cursor = now;
            if thumbs {
                s.top = grid.scroll(s.top, p.cursor, n);
            } else if p.cursor < s.top {
                s.top = p.cursor;
            } else if p.cursor >= s.top + rows {
                s.top = p.cursor + 1 - rows;
            }
        }
        let end = if thumbs {
            s.top = grid.scroll(s.top, s.top, n);
            (s.top + grid.page() + grid.cols).min(n)
        } else {
            s.top = s.top.min(n.saturating_sub(rows));
            (s.top + rows + 1).min(n)
        };
        // Local folders and archives on this computer (not servers).
        let local = thumbs && p.location.starts_with('/');
        let pictures = &self.pictures;
        let px = crate::thumbview::picture_px(grid.picture);
        let mut wanted: Vec<(String, String)> = Vec::new();
        let mut shown: std::collections::HashSet<String> = Default::default();
        let finder = self.settings.icons == "finder";
        let icon_opts = fxfm_ui_model::icons::IconOptions {
            home: self.home.clone(),
            folder_icon: self.settings.folder_icon.clone(),
        };
        let icons = &self.icons;
        let mut missing: Vec<String> = Vec::new();
        let want: Vec<Row> = (s.top..end)
            .map(|k| {
                let e = &p.entries[k];
                let key = finder
                    .then(|| {
                        fxfm_ui_model::icons::icon_key(
                            &fxfm_ui_model::icons::IconEntry {
                                name: e.entry.name.clone(),
                                is_dir: e.entry.is_dir,
                                up: e.up,
                            },
                            &p.location,
                            &icon_opts,
                        )
                    })
                    .flatten();
                let picture = (local
                    && !e.up
                    && !e.entry.is_dir
                    && fxfm_backend::thumbs::is_image(&e.entry.name)
                    && e.entry.size <= fxfm_backend::thumbs::MAX_FILE_BYTES)
                    .then(|| {
                        let path = join_location(&p.location, &e.entry.name);
                        let key = crate::thumbview::picture_key(
                            &path,
                            e.entry.size,
                            Some(e.entry.mtime),
                            px,
                        );
                        let img = match pictures.get(&key) {
                            Some(img) => img.clone(),
                            None => {
                                wanted.push((key.clone(), path));
                                None
                            }
                        };
                        shown.insert(key);
                        img
                    })
                    .flatten();
                let picture_shown = picture.is_some();
                let img = match key {
                    _ if picture.is_some() => picture,
                    Some(key) => match icons.get(&key) {
                        Some(img) => img.clone(),
                        None => {
                            if !missing.contains(&key) {
                                missing.push(key);
                            }
                            None
                        }
                    },
                    None => None,
                };
                let marked = !e.up && p.marked.contains(&e.entry.name);
                let st = row_style(
                    e,
                    RowState {
                        marked,
                        cursor: k == p.cursor,
                        active,
                        index: k,
                    },
                    colors,
                    &self.matcher,
                );
                let (outline, frame) = match &st.outline {
                    Outline::None => (0, slint::Color::default()),
                    Outline::Solid(c) => (1, color(c)),
                    Outline::InactiveDashed => (2, slint::Color::default()),
                };
                Row {
                    text: if e.up {
                        "[..]".into()
                    } else {
                        display_name(&e.entry).into()
                    },
                    icon: if e.up {
                        0
                    } else if e.entry.is_dir {
                        1
                    } else {
                        match icon_kind(&e.entry) {
                            IconKind::Archive => 3,
                            IconKind::Media => 4,
                            IconKind::None if is_pdf(&e.entry.name) => 5,
                            IconKind::None => 2,
                        }
                    },
                    fg: color(&st.color),
                    bg: color(&st.background),
                    outline,
                    frame,
                    bold: marked,
                    cursor: k == p.cursor,
                    has_img: img.is_some(),
                    picture: picture_shown,
                    img: img.unwrap_or_default(),
                }
            })
            .collect();
        self.fetch_icons(missing);
        self.fetch_pictures(i, shown, wanted, px);
        let s = &mut self.sides[i];
        let m = &s.model;
        if m.row_count() != want.len() {
            m.set_vec(want);
        } else {
            for (k, r) in want.into_iter().enumerate() {
                if m.row_data(k).as_ref() != Some(&r) {
                    m.set_row_data(k, r);
                }
            }
        }
        self.info(i, active)
    }

    fn info(&self, i: usize, active: bool) -> PanelInfo {
        let p = &self.sides[i].panel;
        let vol = volume_for(&self.volumes, &p.location);
        // Inside the copy of a server archive: still that server.
        let server = self.server_of(&p.location);
        let (combo, free) = match vol {
            // On a server: its name instead of a disk, its address instead of the free space.
            _ if server.is_some() => {
                let name = server.unwrap_or_default();
                let display = fxfm_backend::remote::list_connections(&self.state)
                    .into_iter()
                    .find(|c| c.name == name)
                    .map_or(String::new(), |c| format!("[{}]", c.display));
                (name, display)
            }
            Some(v) => {
                // The home folder lives on the boot disk: show that disk's label.
                let label = if v.kind == VolumeKind::Home {
                    self.volumes
                        .iter()
                        .find(|r| r.kind == VolumeKind::Root)
                        .map_or(v.name.as_str(), |r| r.name.as_str())
                } else {
                    v.name.as_str()
                };
                (v.name.clone(), free_line(label, v.free, v.total))
            }
            None => (String::new(), String::new()),
        };
        let cur = if p.location.is_empty() {
            String::new()
        } else {
            join_location(
                &display_location(&p.location, &self.archives, self.search_info(i).as_ref()),
                "*.*",
            )
        };
        let unsorted = (p.sort.by == SortBy::None).then(|| {
            format!(
                "Unsorted{} (Ctrl+F7)",
                if p.sort.desc { ", reversed" } else { "" }
            )
        });
        let tabs: Vec<Tab> = SORT_TABS
            .iter()
            .zip(SORT_TIPS)
            .map(|((label, by), tip)| {
                let on = p.sort.by == *by;
                let arrow = if !on {
                    ""
                } else if p.sort.desc {
                    " ▼"
                } else {
                    " ▲"
                };
                Tab {
                    label: format!("{label}{arrow}").into(),
                    on,
                    tip: unsorted.clone().unwrap_or_else(|| tip.to_string()).into(),
                }
            })
            .collect();
        let here_server = self.server_of(&p.location);
        let mut drives: Vec<Drive> = self
            .drives()
            .iter()
            .map(|v| Drive {
                label: v.name.as_str().into(),
                on: here_server.is_none() && vol.is_some_and(|c| c.path == v.path),
                tip: if v.smb.is_some() && v.mounted == Some(false) {
                    "Not mounted: click to mount the share".into()
                } else {
                    v.path.as_str().into()
                },
            })
            .collect();
        // One button per open connection; it opens the server's root.
        drives.extend(
            fxfm_backend::remote::list_connections(&self.state)
                .into_iter()
                .map(|c| Drive {
                    on: here_server.as_deref() == Some(c.name.as_str()),
                    label: c.name.into(),
                    tip: c.display.into(),
                }),
        );
        let (mut name, mut size, mut date, mut mode) =
            (String::new(), String::new(), String::new(), String::new());
        if let Some(m) = &p.message {
            name = m.clone();
        } else if !p.marked.is_empty() {
            name = mark_summary(&p.entries, &p.marked, &p.dir_sizes);
        } else if let Some(e) = p.cursor_entry() {
            if e.up {
                name = "[..]".into();
                size = "<DIR>".into();
            } else {
                let en: &Entry = &e.entry;
                name = display_name(en);
                size = match p.dir_sizes.get(&en.name) {
                    Some(b) if en.is_dir => fxfm_ui_model::format::group_thousands(*b as i64),
                    _ => format_size(en),
                };
                date = format_date(en.mtime, local_utc_offset(en.mtime));
                mode = format_mode(en.mode, en.is_dir, en.is_symlink);
            }
        }
        let qs = p.quick_search_text();
        let shown_qs = match (&self.qs_miss, qs) {
            (Some(m), _) if active => m.clone(),
            (_, Some(t)) => t.to_string(),
            _ => String::new(),
        };
        let lit = self.dnd.lit.filter(|(side, _)| *side == i);
        let drop_row = lit
            .and_then(|(_, k)| k)
            .and_then(|k| i32::try_from(k.checked_sub(self.sides[i].top)?).ok())
            .unwrap_or(-1);
        let rename_row = self
            .ops
            .rename
            .as_ref()
            .filter(|r| r.side == i && self.field == crate::fields::Field::Rename(i))
            .and_then(|r| {
                let p = &self.sides[i].panel;
                let k = p
                    .entries
                    .iter()
                    .position(|e| !e.up && e.entry.name == r.name)?;
                i32::try_from(k.checked_sub(self.sides[i].top)?).ok()
            })
            .unwrap_or(-1);
        let grid = self.grid(i);
        PanelInfo {
            active,
            thumbs: self.sides[i].thumbs,
            cols: grid.cols as i32,
            tile_w: grid.tile_w,
            tile_h: grid.tile_h,
            picture: grid.picture,
            rename_row,
            drop_lit: lit.is_some(),
            drop_row,
            combo: combo.into(),
            free: free.into(),
            cur: cur.into(),
            tabs: ModelRc::new(VecModel::from(tabs)),
            folder_tabs: ModelRc::new(VecModel::from(self.tab_strip(i))),
            unsorted: p.sort.by == SortBy::None,
            drives: ModelRc::new(VecModel::from(drives)),
            st_name: name.into(),
            st_size: size.into(),
            st_date: date.into(),
            st_mode: mode.into(),
            qs: shown_qs.into(),
            qs_on: qs.is_some(),
            qs_miss: active && self.qs_miss.is_some(),
            filter_on: !p.filter.is_empty() || self.field == crate::fields::Field::Filter(i),
            filter_count: p
                .filter_count()
                .map(|(shown, all)| format!("{shown} of {all}"))
                .unwrap_or_default()
                .into(),
        }
    }
}

/// Wires the window's callbacks to the app.
fn connect(ui: &MainWindow) {
    ui.on_key(|text, control, alt, shift, meta| {
        with(|a| {
            a.key(
                &text,
                SlintMods {
                    control,
                    alt,
                    shift,
                    meta,
                },
            )
        })
        .unwrap_or(false)
    });
    let mods = |control, alt, shift, meta| SlintMods {
        control,
        alt,
        shift,
        meta,
    };
    ui.on_dialog_key(move |text, c, a, s, m| {
        with(|app| app.dialog_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_dialog_button(|i| {
        with(|a| a.dialog_button(i.max(0) as usize));
    });
    ui.on_progress_key(move |text, c, a, s, m| {
        with(|app| app.progress_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_progress_cancel(|| {
        with(|a| a.progress_cancel());
    });
    ui.on_progress_background(|| {
        with(|a| a.progress_background());
    });
    ui.on_strip_clicked(|| {
        with(|a| a.strip_clicked());
    });
    ui.on_strip_clear(|| {
        with(|a| a.strip_clear());
    });
    ui.on_ops_key(|t, c, a, s, m| {
        let m = crate::keys::SlintMods {
            control: c,
            alt: a,
            shift: s,
            meta: m,
        };
        with(|app| app.ops_key(&t, m)).unwrap_or(false)
    });
    ui.on_chmod_key(|t, c, a, s, m| {
        let m = crate::keys::SlintMods {
            control: c,
            alt: a,
            shift: s,
            meta: m,
        };
        with(|app| app.chmod_key(&t, m)).unwrap_or(false)
    });
    ui.on_mr_key(|t, c, a, s, m| {
        let m = crate::keys::SlintMods {
            control: c,
            alt: a,
            shift: s,
            meta: m,
        };
        with(|app| app.mr_key(&t, m)).unwrap_or(false)
    });
    ui.on_mr_changed(|| {
        with(|a| a.mr_changed());
    });
    ui.on_mr_set(|w, n| {
        with(|a| a.mr_set(&w, n));
    });
    ui.on_mr_act(|w| {
        with(|a| a.mr_act(&w));
    });
    ui.on_chmod_toggle(|i, on| {
        with(|a| a.chmod_toggle(i, on));
    });
    ui.on_chmod_edited(|t| {
        with(|a| a.chmod_edited(&t));
    });
    ui.on_chmod_act(|w| {
        with(|a| a.chmod_act(&w));
    });
    ui.on_cmdb_key(|t, c, a, s, m| {
        let m = crate::keys::SlintMods {
            control: c,
            alt: a,
            shift: s,
            meta: m,
        };
        with(|app| app.cmdb_key(&t, m)).unwrap_or(false)
    });
    ui.on_cmdb_edited(|t| {
        with(|a| a.cmdb_edited(&t));
    });
    ui.on_cmdb_pick(|i| {
        with(|a| a.cmdb_pick(i));
    });
    ui.on_cmdb_act(|w| {
        with(|a| a.cmdb_act(&w));
    });
    ui.on_ops_pick(|i| {
        with(|a| a.ops_pick(i));
    });
    ui.on_ops_act(|w| {
        with(|a| a.ops_act(&w));
    });
    ui.on_player_pause(|| {
        with(|a| a.player_pause());
    });
    ui.on_player_close(|| {
        with(|a| a.player_close());
    });
    ui.on_player_seek(|r| {
        with(|a| a.player_seek(r));
    });
    ui.on_player_volume(|v, done| {
        with(|a| a.player_volume(v, done));
    });
    ui.on_player_output(|i| {
        with(|a| a.player_output(i));
    });
    ui.on_command(|id| {
        with(|a| a.command(&id));
    });
    ui.on_row_pressed(|i, row, ctrl, shift| {
        with(|a| a.row_pressed(i as usize, row, ctrl, shift));
    });
    ui.on_popup_key(move |text, c, a, s, m| {
        with(|app| app.popup_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_popup_hover(|l, i| {
        with(|a| a.popup_hover(l.max(0) as usize, i.max(0) as usize));
    });
    ui.on_popup_pick(|l, i| {
        with(|a| a.popup_pick(l.max(0) as usize, i.max(0) as usize));
    });
    ui.on_popup_close(|| {
        with(|a| a.popup_close());
    });
    ui.on_row_menu(|i, row, x, y| {
        with(|a| {
            let i = i as usize;
            let index = a.row_index(i, row);
            if let Some(k) = index {
                a.panel_mut(i).set_cursor(k as i64);
            }
            a.context_menu(i, index, Some((x, y)));
        });
    });
    ui.on_filter_edited(|i, text| {
        with(|a| a.filter_edited(i as usize, &text));
    });
    ui.on_filter_key(move |i, text, c, a, s, m| {
        with(|app| app.filter_key(i as usize, &text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_rename_key(move |i, text, c, a, s, m| {
        with(|app| app.rename_key(i as usize, &text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_cmd_key(move |text, c, a, s, m| {
        with(|app| app.cmdline_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_field_focused(|t, on| {
        use crate::fields::Field;
        let f = match t {
            5 => Field::Filter(0),
            6 => Field::Filter(1),
            20 => Field::Rename(0),
            21 => Field::Rename(1),
            _ => Field::Cmdline,
        };
        with(|a| a.field_focused(f, on));
    });
    ui.on_hot_key(move |text, c, a, s, m, on_list| {
        with(|app| app.hot_key(&text, mods(c, a, s, m), on_list)).unwrap_or(false)
    });
    ui.on_hot_select(|i| {
        with(|a| a.hot_select(i.max(0) as usize));
    });
    ui.on_hot_drop(|from, to| {
        with(|a| a.hot_drop(from.max(0) as usize, to.max(0) as usize));
    });
    ui.on_hot_double(|i| {
        with(|a| a.hot_double(i.max(0) as usize));
    });
    ui.on_hot_button(|id| {
        with(|a| a.hot_button(&id));
    });
    ui.on_hot_cmd_edited(|t| {
        with(|a| a.hot_field_edited(false, &t));
    });
    ui.on_hot_target_edited(|t| {
        with(|a| a.hot_field_edited(true, &t));
    });
    ui.on_hot_hide_changed(|| {
        with(|a| a.hot_hide_changed());
    });
    ui.on_kb_key(move |text, c, a, s, m| {
        with(|app| app.kb_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_kb_button(|id| {
        with(|a| a.kb_button(&id));
    });
    ui.on_kb_remove(|combo| {
        with(|a| a.kb_remove(&combo));
    });
    ui.on_kb_add(|i| {
        with(|a| a.kb_add(i.max(0) as usize));
    });
    ui.on_kb_mods_changed(|a, c, q| {
        with(|app| app.kb_mods_changed(a.max(0) as usize, c.max(0) as usize, q.max(0) as usize));
    });
    ui.on_opt_key(move |text, c, a, s, m| {
        with(|app| app.opt_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_opt_set(|id, n| {
        with(|a| a.opt_set(&id, n));
    });
    ui.on_opt_button(|id| {
        with(|a| a.opt_button(&id));
    });
    ui.on_color_set(|id, on| {
        with(|a| a.color_set(&id, on));
    });
    ui.on_types_button(|id| {
        with(|a| a.types_button(&id));
    });
    ui.on_types_select(|i| {
        with(|a| a.types_select(i.max(0) as usize));
    });
    ui.on_types_drop(|from, to| {
        with(|a| a.types_drop(from.max(0) as usize, to.max(0) as usize));
    });
    ui.on_types_double(|i| {
        with(|a| {
            a.types_select(i.max(0) as usize);
            a.types_button("edit");
        });
    });
    ui.on_rule_button(|id| {
        with(|a| a.rule_button(&id));
    });
    ui.on_pack_key(move |text, c, a, s, m| {
        with(|app| app.pack_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_secret_key(move |text, c, a, s, m| {
        with(|app| app.secret_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_secret_set(|id, n| {
        with(|a| a.secret_set(&id, n));
    });
    ui.on_srv_key(move |text, c, a, s, m, l| {
        with(|app| app.srv_key(&text, mods(c, a, s, m), l)).unwrap_or(false)
    });
    ui.on_srv_drop(|from, to| {
        with(|a| a.srv_drop(from.max(0) as usize, to.max(0) as usize));
    });
    ui.on_srv_row(|i, d| {
        with(|a| a.srv_row(i, d));
    });
    ui.on_srv_button(|id| {
        with(|a| a.srv_button(&id));
    });
    ui.on_srv_layout_done(|| {
        with(|a| a.srv_keep_layout());
    });
    ui.on_sf_key_pressed(move |text, c, a, s, m| {
        with(|app| app.srvform_key(&text, mods(c, a, s, m))).unwrap_or(false)
    });
    ui.on_sf_set(|id, n| {
        with(|a| a.srvform_set(&id, n));
    });
    ui.on_pack_set(|id, n| {
        with(|a| a.pack_set(&id, n));
    });
    ui.on_combo_clicked(|i| {
        with(|a| {
            a.set_active(i as usize);
            a.drive_menu(i as usize);
        });
    });
    ui.on_row_drag(|i, row| {
        with(|a| a.row_drag(i as usize, row));
    });
    {
        use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
        ui.window().on_winit_window_event(|w, ev| {
            crate::physical::note_winit(ev);
            crate::dnd::note_pointer(ev, f64::from(w.scale_factor()));
            match ev {
                WindowEvent::DroppedFile(p) => {
                    let p = p.to_string_lossy().into_owned();
                    let _ = slint::invoke_from_event_loop(move || {
                        with(|a| a.file_dropped(p));
                    });
                }
                WindowEvent::HoveredFile(p) => {
                    let p = p.to_string_lossy().into_owned();
                    let _ = slint::invoke_from_event_loop(move || {
                        with(|a| a.file_hovered(p));
                    });
                }
                WindowEvent::HoveredFileCancelled => {
                    let _ = slint::invoke_from_event_loop(|| {
                        with(|a| a.hover_ended());
                    });
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }
    ui.on_row_double(|i, row| {
        with(|a| a.row_double(i as usize, row));
    });
    ui.on_wheel(|i, d| {
        with(|a| a.wheel(i as usize, d));
    });
    ui.on_tab_clicked(|i, t| {
        with(|a| a.tab_clicked(i as usize, t.max(0) as usize));
    });
    ui.on_folder_tab(|i, t| {
        with(|a| a.tab_switch(i as usize, t.max(0) as usize));
    });
    ui.on_folder_tab_close(|i, t| {
        with(|a| a.tab_close(i as usize, Some(t.max(0) as usize)));
    });
    ui.on_drive_clicked(|i, d| {
        with(|a| a.drive_clicked(i as usize, d.max(0) as usize));
    });
    ui.on_up(|i| {
        with(|a| a.up(i as usize));
    });
    ui.on_root_dir(|i| {
        with(|a| a.root_dir(i as usize));
    });
    ui.on_activate(|i| {
        with(|a| a.activate(i as usize));
    });
    ui.on_split_menu(|x, y| {
        with(|a| a.split_menu(x, y));
    });
    ui.on_split_changed(|f| {
        with(|a| a.split_changed(f));
    });
    ui.on_resized(|| {
        // Heights are read while drawing; a resize only needs a redraw (later: layout first).
        let _ = slint::invoke_from_event_loop(|| {
            with(|_| ());
        });
    });
}

/// A window's origin, when the platform tells it (Wayland does not).
/// The server-archive download note's dialogs are closed through this pseudo job id.
const DOWNLOAD_NOTE: u64 = u64::MAX - 8;

pub(crate) type Origin = Option<(f64, f64)>;

/// A window's place and size, logical pixels, in the terms `set_window_place` takes. Measured
/// on macOS: Slint's `set_position` puts the frame where asked, but Slint's `position` and
/// winit's `outer_position` read the title bar's height (28 px) less, so windows crept up at
/// every start. winit's `inner_position` reads what `set_position` takes; elsewhere Slint
/// places the outer frame, as `outer_position` reads it.
pub(crate) fn window_place(w: &slint::Window) -> Option<(Origin, f64, f64)> {
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|ww| {
        let scale = ww.scale_factor();
        // macOS: Slint's set_position takes the content origin (measured); elsewhere it
        // places the outer frame. Wayland tells no position at all: the size is still kept.
        #[cfg(target_os = "macos")]
        let pos = ww.inner_position();
        #[cfg(not(target_os = "macos"))]
        let pos = ww.outer_position();
        let pos = pos.ok().map(|p| {
            let p = p.to_logical::<f64>(scale);
            (p.x, p.y)
        });
        let size = ww.inner_size().to_logical::<f64>(scale);
        (size.width > 0.0 && size.height > 0.0).then_some((pos, size.width, size.height))
    })
    .flatten()
}

/// Puts a window at `x`, `y` as read by `window_place`.
pub(crate) fn set_window_place(w: &slint::Window, x: f64, y: f64) {
    w.set_position(slint::LogicalPosition::new(x as f32, y as f32));
}

/// A window's place and size for a saved layout.
pub(crate) fn window_geom(w: &slint::Window) -> Option<serde_json::Value> {
    window_place(w).map(|(pos, width, height)| match pos {
        Some((x, y)) => serde_json::json!({
            "x": x.round(), "y": y.round(),
            "width": width.round(), "height": height.round(),
        }),
        None => serde_json::json!({ "width": width.round(), "height": height.round() }),
    })
}

/// Puts a window at a saved place and size (from `window_geom`); nothing when not saved.
pub(crate) fn apply_window_geom(w: &slint::Window, saved: Option<&serde_json::Value>) {
    let Some(g) = saved else {
        return;
    };
    let n = |k: &str| g.get(k).and_then(serde_json::Value::as_f64);
    if let (Some(width), Some(height)) = (n("width"), n("height")) {
        if width >= 200.0 && height >= 150.0 {
            w.set_size(slint::LogicalSize::new(width as f32, height as f32));
        }
    }
    if let (Some(x), Some(y)) = (n("x"), n("y")) {
        let (width, height) = (n("width").unwrap_or(400.0), n("height").unwrap_or(300.0));
        if on_screen(w, x, y, width, height) {
            set_window_place(w, x, y);
        }
    }
}

/// False when a saved place lies on no connected screen (a monitor was unplugged): the
/// window is then left where the system puts it. True when the screens cannot be read.
fn on_screen(w: &slint::Window, x: f64, y: f64, width: f64, height: f64) -> bool {
    use fxfm_ui_model::listing::{rect_on_screen, Rect};
    let screens = screen_rects(w);
    if screens.is_empty() {
        return true;
    }
    let r = Rect {
        x,
        y,
        w: width,
        h: height,
    };
    let ok = rect_on_screen(&r, &screens);
    if !ok {
        eprintln!("fxfm-native: saved window place {x},{y} is on no screen, not used");
    }
    ok
}

/// Height of a window's title bar, which `window_place` leaves out of the size and the
/// place (macOS); 0 elsewhere, where the place is the outer frame's.
#[cfg(target_os = "macos")]
pub(crate) const TITLE_BAR: f32 = 28.0;
#[cfg(not(target_os = "macos"))]
pub(crate) const TITLE_BAR: f32 = 0.0;

/// Where a window `w` × `h` at `x`, `y` (as `window_place` reads it) goes to lie inside
/// `area`; a window larger than the area keeps to its top left.
pub(crate) fn keep_on(
    area: &fxfm_ui_model::listing::Rect,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    title: f64,
) -> (f64, f64) {
    let x = x.min(area.x + area.w - w).max(area.x);
    let y = y.min(area.y + area.h - h).max(area.y + title);
    (x, y)
}

/// The usable part (without menu bar and Dock) of the screen holding the middle of `w`.
#[cfg(target_os = "macos")]
pub(crate) fn work_area(w: &slint::Window) -> Option<fxfm_ui_model::listing::Rect> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let top = screens.iter().next()?.frame().size.height;
    let (pos, ww, wh) = window_place(w)?;
    let (cx, cy) = pos.map_or((0.0, 0.0), |(x, y)| (x + ww / 2.0, y + wh / 2.0));
    // AppKit counts y up from the bottom of the first (menu bar) screen.
    macro_rules! flip {
        ($f:expr) => {{
            let f = $f;
            fxfm_ui_model::listing::Rect {
                x: f.origin.x,
                y: top - (f.origin.y + f.size.height),
                w: f.size.width,
                h: f.size.height,
            }
        }};
    }
    let all: Vec<_> = screens
        .iter()
        .map(|s| (flip!(s.frame()), flip!(s.visibleFrame())))
        .collect();
    all.iter()
        .find(|(f, _)| cx >= f.x && cx < f.x + f.w && cy >= f.y && cy < f.y + f.h)
        .or(all.first())
        .map(|(_, v)| *v)
}

/// The screen holding `w`, as winit reports it (the panels of the desktop are not known).
#[cfg(not(target_os = "macos"))]
pub(crate) fn work_area(w: &slint::Window) -> Option<fxfm_ui_model::listing::Rect> {
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|ww| {
        let m = ww.current_monitor()?;
        let s = m.scale_factor();
        let p = m.position().to_logical::<f64>(s);
        let z = m.size().to_logical::<f64>(s);
        Some(fxfm_ui_model::listing::Rect {
            x: p.x,
            y: p.y,
            w: z.width,
            h: z.height,
        })
    })
    .flatten()
}

/// The connected screens, logical pixels, top-left origin as `set_window_place` takes.
#[cfg(target_os = "macos")]
fn screen_rects(_w: &slint::Window) -> Vec<fxfm_ui_model::listing::Rect> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let screens = NSScreen::screens(mtm);
    // AppKit counts y up from the bottom of the first (menu bar) screen.
    let Some(top) = screens.iter().next().map(|s| s.frame().size.height) else {
        return Vec::new();
    };
    screens
        .iter()
        .map(|s| {
            let f = s.frame();
            fxfm_ui_model::listing::Rect {
                x: f.origin.x,
                y: top - (f.origin.y + f.size.height),
                w: f.size.width,
                h: f.size.height,
            }
        })
        .collect()
}

/// The connected screens as winit reports them (none before the window exists).
#[cfg(not(target_os = "macos"))]
fn screen_rects(w: &slint::Window) -> Vec<fxfm_ui_model::listing::Rect> {
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|ww| {
        ww.available_monitors()
            .map(|m| {
                let s = m.scale_factor();
                let p = m.position().to_logical::<f64>(s);
                let z = m.size().to_logical::<f64>(s);
                fxfm_ui_model::listing::Rect {
                    x: p.x,
                    y: p.y,
                    w: z.width,
                    h: z.height,
                }
            })
            .collect()
    })
    .unwrap_or_default()
}

/// A PDF file, by name (its own emoji in the Emoji icon style).
fn is_pdf(name: &str) -> bool {
    name.len() > 4
        && name
            .get(name.len() - 4..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".pdf"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn color_takes_hex_and_never_panics() {
        assert_eq!(
            super::color("#ff0080"),
            slint::Color::from_rgb_u8(255, 0, 128)
        );
        assert_eq!(super::color("#f08"), slint::Color::from_rgb_u8(255, 0, 136));
        let black = slint::Color::from_rgb_u8(0, 0, 0);
        assert_eq!(super::color("#é1234"), black);
        assert_eq!(super::color("#ab"), black);
    }
}
