//! Polls mounted volumes and emits `volumes://changed` when the set of paths changes.

use crate::state::AppState;
use fxfm_core::volumes::{list_volumes, Volume};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const INTERVAL: Duration = Duration::from_secs(2);

fn paths(v: &[Volume]) -> BTreeSet<String> {
    v.iter().map(|x| x.path.clone()).collect()
}

/// Starts the polling thread; `state` is the app's (its host gets the events).
pub fn start(state: Arc<AppState>, home: PathBuf) {
    std::thread::spawn(move || {
        let mut known = paths(&list_volumes(&home));
        loop {
            std::thread::sleep(INTERVAL);
            let now = list_volumes(&home);
            let set = paths(&now);
            if set != known {
                known = set;
                if let Ok(v) = serde_json::to_value(now) {
                    state.host.emit("volumes://changed", v);
                }
                // Enabled search volumes that were just mounted get scanned.
                state.search.volumes_changed();
            }
        }
    });
}
