//! What the backend needs from the UI shell it runs in: delivering events to windows, running
//! a closure on the main (UI) thread, and redrawing what shows key bindings.
//!
//! The Tauri shell implements it over `AppHandle`; the native shell will implement it over its
//! own event loop. Until the shell has started, a [`HostCell`] drops events.

use fxfm_core::config::Modifiers;
use fxfm_core::keymap::Keymap;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

pub trait Host: Send + Sync + 'static {
    /// Sends `event` to every window.
    fn emit(&self, event: &str, payload: Value);
    /// Sends `event` to one window (`"main"`, `"find-files"`, `"viewer-3"`…).
    fn emit_to(&self, window: &str, event: &str, payload: Value);
    /// Runs `f` on the UI thread (AppKit objects such as the pasteboard live there).
    /// Returns false when it could not be scheduled.
    fn run_on_main(&self, f: Box<dyn FnOnce() + Send>) -> bool;
    /// The key bindings or the Alt/Ctrl mapping changed (menu titles show the keys).
    fn keys_changed(&self, keymap: &Keymap, modifiers: &Modifiers);
}

/// The shell's host, set once it has started (the state is made before the shell runs).
#[derive(Clone, Default)]
pub struct HostCell(Arc<OnceLock<Arc<dyn Host>>>);

impl HostCell {
    pub fn set(&self, host: Arc<dyn Host>) {
        let _ = self.0.set(host);
    }

    pub fn get(&self) -> Option<&Arc<dyn Host>> {
        self.0.get()
    }

    pub fn emit(&self, event: &str, payload: Value) {
        if let Some(h) = self.get() {
            h.emit(event, payload);
        }
    }

    pub fn emit_to(&self, window: &str, event: &str, payload: Value) {
        if let Some(h) = self.get() {
            h.emit_to(window, event, payload);
        }
    }

    /// Runs `f` on the UI thread and waits for its result; None without a host.
    pub fn on_main<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let h = self.get()?;
        let (tx, rx) = std::sync::mpsc::channel();
        if !h.run_on_main(Box::new(move || drop(tx.send(f())))) {
            return None;
        }
        rx.recv().ok()
    }

    pub fn keys_changed(&self, keymap: &Keymap, modifiers: &Modifiers) {
        if let Some(h) = self.get() {
            h.keys_changed(keymap, modifiers);
        }
    }
}
