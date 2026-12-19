//! The physical key of the key event Slint is about to deliver.
//!
//! Slint reports the text a key types, which under Option (and on other layouts) says nothing
//! about the key. On macOS an AppKit event monitor sees every key-down before the window does
//! and records its virtual key code, turned into the DOM `KeyboardEvent.code` name the keymap
//! uses (the physical position on a US keyboard, whatever the layout). It also tracks the Fn
//! key, which can act as TC's Alt or Ctrl. Elsewhere nothing is recorded and the text is used.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::cell::Cell;

thread_local! {
    static LAST: Cell<Option<u16>> = const { Cell::new(None) };
    static FN_DOWN: Cell<bool> = const { Cell::new(false) };
}

/// Virtual key code of the Fn key (`kVK_Function`).
const FN_KEY_CODE: u16 = 63;

/// The DOM code of a macOS virtual key code (ANSI/ISO keyboards).
pub fn dom_code(vk: u16) -> Option<&'static str> {
    Some(match vk {
        0 => "KeyA",
        1 => "KeyS",
        2 => "KeyD",
        3 => "KeyF",
        4 => "KeyH",
        5 => "KeyG",
        6 => "KeyZ",
        7 => "KeyX",
        8 => "KeyC",
        9 => "KeyV",
        10 => "IntlBackslash",
        11 => "KeyB",
        12 => "KeyQ",
        13 => "KeyW",
        14 => "KeyE",
        15 => "KeyR",
        16 => "KeyY",
        17 => "KeyT",
        18 => "Digit1",
        19 => "Digit2",
        20 => "Digit3",
        21 => "Digit4",
        22 => "Digit6",
        23 => "Digit5",
        24 => "Equal",
        25 => "Digit9",
        26 => "Digit7",
        27 => "Minus",
        28 => "Digit8",
        29 => "Digit0",
        30 => "BracketRight",
        31 => "KeyO",
        32 => "KeyU",
        33 => "BracketLeft",
        34 => "KeyI",
        35 => "KeyP",
        36 => "Enter",
        37 => "KeyL",
        38 => "KeyJ",
        39 => "Quote",
        40 => "KeyK",
        41 => "Semicolon",
        42 => "Backslash",
        43 => "Comma",
        44 => "Slash",
        45 => "KeyN",
        46 => "KeyM",
        47 => "Period",
        48 => "Tab",
        49 => "Space",
        50 => "Backquote",
        51 => "Backspace",
        53 => "Escape",
        65 => "NumpadDecimal",
        67 => "NumpadMultiply",
        69 => "NumpadAdd",
        75 => "NumpadDivide",
        76 => "NumpadEnter",
        78 => "NumpadSubtract",
        82 => "Numpad0",
        83 => "Numpad1",
        84 => "Numpad2",
        85 => "Numpad3",
        86 => "Numpad4",
        87 => "Numpad5",
        88 => "Numpad6",
        89 => "Numpad7",
        91 => "Numpad8",
        92 => "Numpad9",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        99 => "F3",
        100 => "F8",
        101 => "F9",
        103 => "F11",
        109 => "F10",
        111 => "F12",
        114 => "Insert",
        115 => "Home",
        116 => "PageUp",
        117 => "Delete",
        118 => "F4",
        119 => "End",
        120 => "F2",
        121 => "PageDown",
        122 => "F1",
        123 => "ArrowLeft",
        124 => "ArrowRight",
        125 => "ArrowDown",
        126 => "ArrowUp",
        _ => return None,
    })
}

/// The physical key of the key-down being delivered now (taken: a second read gives None).
pub fn take_code() -> Option<&'static str> {
    LAST.with(|l| l.take()).and_then(dom_code)
}

/// The Fn key is held.
pub fn fn_held() -> bool {
    FN_DOWN.with(Cell::get)
}

/// The Fn state after a flags-changed event, or None when the event is not about Fn: the Fn
/// key's own event, or any modifier change that shows Fn released while it was down.
fn fn_change(key_code: u16, function_flag: bool, was_down: bool) -> Option<bool> {
    if key_code == FN_KEY_CODE {
        return (function_flag != was_down).then_some(function_flag);
    }
    (was_down && !function_flag).then_some(false)
}

/// Installs the monitor (main thread, once, before the window runs).
#[cfg(target_os = "macos")]
pub fn start() {
    use block2::RcBlock;
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
    use std::ptr::NonNull;

    let block = RcBlock::new(|ev: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor a valid event for the duration of the call.
        let e = unsafe { ev.as_ref() };
        if e.r#type() == NSEventType::KeyDown {
            LAST.with(|l| l.set(Some(e.keyCode())));
        } else {
            let flag = e.modifierFlags().contains(NSEventModifierFlags::Function);
            if let Some(down) = fn_change(e.keyCode(), flag, fn_held()) {
                FN_DOWN.with(|f| f.set(down));
            }
        }
        ev.as_ptr()
    });
    // SAFETY: the handler returns the event it got (a valid pointer).
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::KeyDown | NSEventMask::FlagsChanged,
            &block,
        )
    };
    // The monitor lives as long as the app.
    std::mem::forget(monitor);
}

#[cfg(not(target_os = "macos"))]
pub fn start() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_codes() {
        assert_eq!(dom_code(2), Some("KeyD"));
        assert_eq!(dom_code(99), Some("F3"));
        assert_eq!(dom_code(36), Some("Enter"));
        assert_eq!(dom_code(52), None);
    }

    #[test]
    fn only_the_fn_key_itself_presses_fn() {
        assert_eq!(fn_change(FN_KEY_CODE, true, false), Some(true));
        assert_eq!(fn_change(FN_KEY_CODE, false, true), Some(false));
        assert_eq!(fn_change(56, true, false), None);
        assert_eq!(fn_change(56, false, true), Some(false));
    }
}
