//! fxfm's UI logic without a toolkit (see Cargo.toml).
//!
//! Ported from `ui/lib.mjs` (its tests from `ui/lib.test.mjs`); the webview-only parts (CSS,
//! messages between webview windows) are left out.

pub mod archives;
pub mod audio;
pub mod cmdline;
pub mod contextmenu;
pub mod dialogs;
pub mod dragdrop;
pub mod drives;
pub mod format;
pub mod history;
pub mod hotlist;
pub mod icons;
pub mod keys;
pub mod layout;
pub mod listing;
pub mod location;
pub mod menubar;
pub mod multirename;
pub mod operations;
pub mod pack;
pub mod panel;
pub mod paste;
pub mod quicksearch;
pub mod remote;
pub mod results;
pub mod serverlist;
pub mod servers;
pub mod sort;
pub mod sync;
pub mod text;
pub mod viewer;
pub mod volumes;
