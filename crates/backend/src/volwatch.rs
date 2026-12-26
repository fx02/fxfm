//! Polls mounted volumes: emits `volumes://changed` when the set of paths changes and
//! `volumes://space` (the same list) when only the free space moved, at most every
//! `SPACE_INTERVAL`.

use crate::state::AppState;
use fxfm_core::volumes::{list_volumes, Volume};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const INTERVAL: Duration = Duration::from_secs(2);
/// Free space shown in the panels is at most this old.
const SPACE_INTERVAL: Duration = Duration::from_secs(10);

/// The event for a free-space change only (the panels keep their listing).
pub const SPACE_EVENT: &str = "volumes://space";

fn space(v: &[Volume]) -> Vec<(String, u64, u64)> {
    v.iter()
        .map(|x| (x.path.clone(), x.total, x.free))
        .collect()
}

fn paths(v: &[Volume]) -> BTreeSet<String> {
    v.iter().map(|x| x.path.clone()).collect()
}

/// Starts the polling thread; `state` is the app's (its host gets the events).
pub fn start(state: Arc<AppState>, home: PathBuf) {
    std::thread::spawn(move || {
        let first = list_volumes(&home);
        let mut known = paths(&first);
        let mut known_space = space(&first);
        let mut space_sent = std::time::Instant::now();
        loop {
            std::thread::sleep(INTERVAL);
            let now = list_volumes(&home);
            let set = paths(&now);
            if set != known {
                known = set;
                known_space = space(&now);
                space_sent = std::time::Instant::now();
                if let Ok(v) = serde_json::to_value(now) {
                    state.host.emit("volumes://changed", v);
                }
                // Enabled search volumes that were just mounted get scanned.
                state.search.volumes_changed();
            } else if space_sent.elapsed() >= SPACE_INTERVAL && space(&now) != known_space {
                known_space = space(&now);
                space_sent = std::time::Instant::now();
                if let Ok(v) = serde_json::to_value(now) {
                    state.host.emit(SPACE_EVENT, v);
                }
            }
        }
    });
}
