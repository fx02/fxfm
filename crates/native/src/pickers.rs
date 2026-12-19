//! The system's pickers: a folder, an application, a color.
//!
//! macOS: `rfd` for files and folders, the shared color panel (NSColorPanel) for colors. As in
//! the webview's color well, the panel stays open and every change applies at once (read on a
//! timer while the panel is visible).
//!
//! Linux: GTK dialogs on one GTK thread of our own (GTK must only be used from the thread that
//! initialized it), answers come back through the event loop.

use crate::app::App;

/// "#rrggbb" of r, g, b in 0.0..=1.0.
pub fn hex(r: f64, g: f64, b: f64) -> String {
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
}

/// r, g, b in 0.0..=1.0 of "#rrggbb" or "#rgb" (black when unreadable).
pub fn rgb(hex: &str) -> (f64, f64, f64) {
    let h = hex.trim_start_matches('#');
    let v = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0) as f64 / 255.0;
    match h.len() {
        6 => (v(&h[0..2]), v(&h[2..4]), v(&h[4..6])),
        3 => {
            let d = |i: usize| v(&h[i..i + 1]) * 17.0;
            (d(0), d(1), d(2))
        }
        _ => (0.0, 0.0, 0.0),
    }
}

/// What a picked color goes to (called again for every change on macOS).
pub type ColorDone = Box<dyn Fn(&mut App, String) + Send>;

#[cfg(target_os = "macos")]
mod imp {
    use super::{hex, rgb, ColorDone};
    use crate::app::App;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSColor, NSColorPanel, NSColorSpace};
    use std::cell::RefCell;

    thread_local! {
        /// The open color pick: where changes go, the last color seen, the polling timer.
        static PICK: RefCell<Option<(ColorDone, String, slint::Timer)>> = const { RefCell::new(None) };
    }

    pub fn folder(start: &str, done: impl FnOnce(&mut App, String) + Send + 'static) {
        if let Some(p) = rfd::FileDialog::new().set_directory(start).pick_folder() {
            let p = p.to_string_lossy().into_owned();
            crate::app::later(move |app| done(app, p));
        }
    }

    pub fn file(start: &str, done: impl FnOnce(&mut App, String) + Send + 'static) {
        if let Some(p) = rfd::FileDialog::new().set_directory(start).pick_file() {
            let p = p.to_string_lossy().into_owned();
            crate::app::later(move |app| done(app, p));
        }
    }

    pub fn application(done: impl FnOnce(&mut App, String) + Send + 'static) {
        let picked = rfd::FileDialog::new()
            .set_directory("/Applications")
            .add_filter("Applications", &["app"])
            .pick_file();
        if let Some(p) = picked {
            let p = p.to_string_lossy().into_owned();
            crate::app::later(move |app| done(app, p));
        }
    }

    fn panel_color(panel: &NSColorPanel) -> Option<String> {
        let c = panel
            .color()
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
        Some(hex(c.redComponent(), c.greenComponent(), c.blueComponent()))
    }

    pub fn color(initial: &str, done: ColorDone) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let panel = NSColorPanel::sharedColorPanel(mtm);
        let (r, g, b) = rgb(initial);
        panel.setShowsAlpha(false);
        panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
        panel.makeKeyAndOrderFront(None);
        let start = panel_color(&panel).unwrap_or_else(|| initial.to_string());
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            poll,
        );
        PICK.with(|p| *p.borrow_mut() = Some((done, start, timer)));
    }

    /// The panel's color changed: hand it on; the panel was closed: stop.
    fn poll() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let panel = NSColorPanel::sharedColorPanel(mtm);
        if !panel.isVisible() {
            PICK.with(|p| p.borrow_mut().take());
            return;
        }
        let Some(now) = panel_color(&panel) else {
            return;
        };
        let changed = PICK.with(|p| match &mut *p.borrow_mut() {
            Some((_, last, _)) if *last != now => {
                *last = now.clone();
                true
            }
            _ => false,
        });
        if changed {
            // Taken out while it runs: `done` may borrow the app, which may close the pick.
            let pick = PICK.with(|p| p.borrow_mut().take());
            if let Some((done, last, timer)) = pick {
                crate::app::with(|app| done(app, now));
                PICK.with(|p| {
                    let mut p = p.borrow_mut();
                    if p.is_none() {
                        *p = Some((done, last, timer));
                    }
                });
            }
        }
    }

    /// The dialog the colors belong to closed: the panel goes with it.
    pub fn close_color() {
        if PICK.with(|p| p.borrow_mut().take()).is_some() {
            if let Some(mtm) = MainThreadMarker::new() {
                NSColorPanel::sharedColorPanel(mtm).orderOut(None);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{hex, rgb, ColorDone};
    use crate::app::App;
    use std::ffi::{CStr, CString};
    use std::ptr;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, OnceLock};

    type Job = Box<dyn FnOnce() + Send>;

    /// The GTK thread: initializes GTK once and runs each dialog job in turn.
    fn gtk() -> &'static Mutex<Sender<Job>> {
        static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = channel::<Job>();
            std::thread::spawn(move || {
                // SAFETY: GTK is only ever used from this thread.
                let ok = unsafe { gtk_sys::gtk_init_check(ptr::null_mut(), ptr::null_mut()) } == 1;
                for job in rx {
                    if ok {
                        job();
                    }
                }
            });
            Mutex::new(tx)
        })
    }

    fn run(job: impl FnOnce() + Send + 'static) {
        if let Ok(tx) = gtk().lock() {
            let _ = tx.send(Box::new(job));
        }
    }

    /// Lets GTK finish closing a dialog.
    unsafe fn flush() {
        while gtk_sys::gtk_events_pending() != 0 {
            gtk_sys::gtk_main_iteration();
        }
    }

    fn choose(
        title: &'static str,
        action: gtk_sys::GtkFileChooserAction,
        start: String,
        done: impl FnOnce(&mut App, String) + Send + 'static,
    ) {
        run(move || {
            let title = CString::new(title).unwrap_or_default();
            let accept = CString::new("_Open").unwrap_or_default();
            let start = CString::new(start).unwrap_or_default();
            // SAFETY: plain GTK calls on the GTK thread; the dialog is freed before returning.
            let picked = unsafe {
                let d = gtk_sys::gtk_file_chooser_native_new(
                    title.as_ptr(),
                    ptr::null_mut(),
                    action,
                    accept.as_ptr(),
                    ptr::null(),
                );
                if !start.as_bytes().is_empty() {
                    gtk_sys::gtk_file_chooser_set_current_folder(d.cast(), start.as_ptr());
                }
                let r = gtk_sys::gtk_native_dialog_run(d.cast());
                let mut out = None;
                if r == gtk_sys::GTK_RESPONSE_ACCEPT {
                    let f = gtk_sys::gtk_file_chooser_get_filename(d.cast());
                    if !f.is_null() {
                        out = Some(CStr::from_ptr(f).to_string_lossy().into_owned());
                        glib_sys::g_free(f.cast());
                    }
                }
                gobject_sys::g_object_unref(d.cast());
                flush();
                out
            };
            if let Some(p) = picked {
                crate::app::later(move |app| done(app, p));
            }
        });
    }

    pub fn folder(start: &str, done: impl FnOnce(&mut App, String) + Send + 'static) {
        choose(
            "Choose a folder",
            gtk_sys::GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER,
            start.to_string(),
            done,
        );
    }

    pub fn file(start: &str, done: impl FnOnce(&mut App, String) + Send + 'static) {
        choose(
            "Choose a file",
            gtk_sys::GTK_FILE_CHOOSER_ACTION_OPEN,
            start.to_string(),
            done,
        );
    }

    pub fn application(done: impl FnOnce(&mut App, String) + Send + 'static) {
        choose(
            "Choose the editor",
            gtk_sys::GTK_FILE_CHOOSER_ACTION_OPEN,
            "/usr/bin".into(),
            done,
        );
    }

    pub fn color(initial: &str, done: ColorDone) {
        let (red, green, blue) = rgb(initial);
        run(move || {
            let title = CString::new("Color").unwrap_or_default();
            // SAFETY: as in `choose`.
            let picked = unsafe {
                let d = gtk_sys::gtk_color_chooser_dialog_new(title.as_ptr(), ptr::null_mut());
                gtk_sys::gtk_color_chooser_set_use_alpha(d.cast(), 0);
                let start = gdk_sys::GdkRGBA {
                    red,
                    green,
                    blue,
                    alpha: 1.0,
                };
                gtk_sys::gtk_color_chooser_set_rgba(d.cast(), &start);
                let r = gtk_sys::gtk_dialog_run(d.cast());
                let mut out = None;
                if r == gtk_sys::GTK_RESPONSE_OK {
                    let mut c = start;
                    gtk_sys::gtk_color_chooser_get_rgba(d.cast(), &mut c);
                    out = Some(hex(c.red, c.green, c.blue));
                }
                gtk_sys::gtk_widget_destroy(d);
                flush();
                out
            };
            if let Some(c) = picked {
                crate::app::later(move |app| done(app, c));
            }
        });
    }

    /// GTK's color dialog is modal and closes itself.
    pub fn close_color() {}
}

pub use imp::{application, close_color, color, file, folder};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_rgb_round_trip() {
        assert_eq!(hex(1.0, 0.0, 0.5), "#ff0080");
        let (r, g, b) = rgb("#ff0080");
        assert_eq!(hex(r, g, b), "#ff0080");
        assert_eq!(rgb("#fff"), (1.0, 1.0, 1.0));
        assert_eq!(rgb("nope"), (0.0, 0.0, 0.0));
    }
}
