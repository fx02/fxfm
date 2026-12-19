//! Search commands that need more than one `Service` call (see `search.rs` for the JSON
//! shapes; the shells call the `Service` methods directly for the rest).

use crate::state::{lock, AppState};
use fxfm_core::config::SETTINGS_FILE;
use fxfm_core::storage;

/// Turns the index on (saves `search.index = true`) and starts the startup-disk scan.
/// Blocking (waits for the data and settings locks).
pub fn search_build(state: &AppState) -> Result<(), String> {
    {
        let data = lock(&state.data);
        let mut cur = lock(&state.settings);
        let mut next = cur.clone();
        next.search.index = Some(true);
        storage::save_json(&data.dir, SETTINGS_FILE, &next).map_err(|e| e.to_string())?;
        *cur = next;
    }
    state.search.build();
    Ok(())
}
