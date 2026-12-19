//! fxfm's backend: everything the UI shells share (see `host` for what they provide).

pub mod api;
pub mod audio;
pub mod branchview;
pub mod clipboard;
pub mod dirsync;
pub mod dirwatch;
pub mod dragdrop;
pub mod editwatch;
pub mod fonts;
#[cfg(target_os = "macos")]
pub mod fsevents;
pub mod host;
pub mod icons;
pub mod jobs;
pub mod keychain;
pub mod launch;
pub mod openwith;
pub mod pdf;
pub mod remote;
pub mod search;
pub mod smb;
pub mod state;
pub mod stats;
pub mod translocation;
pub mod volwatch;
