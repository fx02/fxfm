//! Slint key events as the DOM-style key events `fxfm-ui-model` reads.
//!
//! Slint reports the text a key types (special keys as private-use characters) and its
//! modifiers, not the physical key. On macOS the physical key comes from `physical`; elsewhere
//! (and as a fallback) it is told from the text: letters, digits, control characters
//! (Ctrl+letter) and the special keys.

use fxfm_ui_model::{keys, quicksearch};
use slint::platform::Key;

/// Slint's modifier flags as it names them (on macOS `control` is Command, `meta` Control).
#[derive(Clone, Copy, Debug, Default)]
pub struct SlintMods {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// The real keys: (ctrl, alt, shift, meta) as the DOM names them (`meta`: Command on a Mac).
fn dom_mods(m: SlintMods) -> (bool, bool, bool, bool) {
    if cfg!(target_os = "macos") {
        (m.meta, m.alt, m.shift, m.control)
    } else {
        (m.control, m.alt, m.shift, m.meta)
    }
}

const SPECIAL: [(Key, &str); 25] = [
    (Key::Backspace, "Backspace"),
    (Key::Tab, "Tab"),
    (Key::Backtab, "Tab"),
    (Key::Return, "Enter"),
    (Key::Escape, "Escape"),
    (Key::Delete, "Delete"),
    (Key::Insert, "Insert"),
    (Key::UpArrow, "ArrowUp"),
    (Key::DownArrow, "ArrowDown"),
    (Key::LeftArrow, "ArrowLeft"),
    (Key::RightArrow, "ArrowRight"),
    (Key::PageUp, "PageUp"),
    (Key::PageDown, "PageDown"),
    (Key::Home, "Home"),
    (Key::End, "End"),
    (Key::F1, "F1"),
    (Key::F2, "F2"),
    (Key::F3, "F3"),
    (Key::F4, "F4"),
    (Key::F5, "F5"),
    (Key::F6, "F6"),
    (Key::F7, "F7"),
    (Key::F8, "F8"),
    (Key::F9, "F9"),
    (Key::F10, "F10"),
];

const SPECIAL2: [(Key, &str); 2] = [(Key::F11, "F11"), (Key::F12, "F12")];

/// Slint's own events for the modifier keys themselves (no command key).
const MODIFIER_KEYS: [Key; 9] = [
    Key::Shift,
    Key::ShiftR,
    Key::Control,
    Key::ControlR,
    Key::Alt,
    Key::AltGr,
    Key::Meta,
    Key::MetaR,
    Key::CapsLock,
];

/// True for the event of a modifier key on its own.
pub fn is_modifier_key(text: &str) -> bool {
    let mut cs = text.chars();
    matches!((cs.next(), cs.next()), (Some(c), None) if MODIFIER_KEYS.iter().any(|k| char::from(*k) == c))
}

/// The physical key (`KeyboardEvent.code`) of a Slint key text, when it can be told.
pub fn code_of(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    for (k, code) in SPECIAL.iter().chain(SPECIAL2.iter()) {
        if char::from(*k) == c {
            return Some((*code).to_string());
        }
    }
    let code = match c {
        'a'..='z' | 'A'..='Z' => format!("Key{}", c.to_ascii_uppercase()),
        '0'..='9' => format!("Digit{c}"),
        // Return, Tab, Backspace and Escape are in SPECIAL; other control characters are
        // Ctrl+letter.
        '\r' => "Enter".into(),
        '\u{7f}' => "Backspace".into(),
        '\u{1}'..='\u{1a}' => format!("Key{}", (b'A' + c as u8 - 1) as char),
        ' ' => "Space".into(),
        '-' | '_' => "Minus".into(),
        '=' | '+' => "Equal".into(),
        '\\' | '|' => "Backslash".into(),
        '.' | '>' => "Period".into(),
        ',' | '<' => "Comma".into(),
        _ => return None,
    };
    Some(code)
}

/// The key event for the combo functions.
/// `physical`: the key's DOM code when the platform reports it.
pub fn key_event(text: &str, m: SlintMods, physical: Option<&str>) -> Option<keys::KeyEvent> {
    if is_modifier_key(text) {
        return None;
    }
    let (ctrl, alt, shift, meta) = dom_mods(m);
    Some(keys::KeyEvent {
        code: physical.map(str::to_string).or_else(|| code_of(text))?,
        ctrl_key: ctrl,
        alt_key: alt,
        shift_key: shift,
        meta_key: meta,
        fn_key: None,
    })
}

/// The key event for the quick search: `key` is the character typed (a letter typed with
/// Command or Control comes as itself, or as a control character, which is turned back).
pub fn quick_search_event(
    text: &str,
    m: SlintMods,
    physical: Option<&str>,
) -> Option<quicksearch::KeyEvent> {
    if is_modifier_key(text) {
        return None;
    }
    let (ctrl, alt, shift, meta) = dom_mods(m);
    let code = physical.map(str::to_string).or_else(|| code_of(text))?;
    let mut key = text.to_string();
    if let Some(l) = code.strip_prefix("Key") {
        // Option and control characters: the letter on the key.
        if !text.chars().all(|c| c.is_alphabetic() && c.is_ascii()) && (alt || ctrl) {
            key = if shift {
                l.to_string()
            } else {
                l.to_lowercase()
            };
        }
    }
    if key.chars().any(char::is_control)
        || key
            .chars()
            .any(|c| (c as u32) >= 0xF700 && (c as u32) <= 0xF8FF)
    {
        return None;
    }
    Some(quicksearch::KeyEvent {
        code,
        key,
        ctrl,
        alt,
        meta,
        shift,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_from_text() {
        assert_eq!(code_of("d").as_deref(), Some("KeyD"));
        assert_eq!(code_of("D").as_deref(), Some("KeyD"));
        assert_eq!(code_of("\u{4}").as_deref(), Some("KeyD"));
        assert_eq!(code_of("7").as_deref(), Some("Digit7"));
        assert_eq!(
            code_of(&char::from(Key::F5).to_string()).as_deref(),
            Some("F5")
        );
        assert_eq!(
            code_of(&char::from(Key::UpArrow).to_string()).as_deref(),
            Some("ArrowUp")
        );
        assert_eq!(code_of(" ").as_deref(), Some("Space"));
        assert_eq!(code_of("č"), None);
        assert_eq!(code_of(""), None);
    }

    #[test]
    fn mac_modifiers_are_swapped_back() {
        let e = key_event(
            "x",
            SlintMods {
                meta: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        if cfg!(target_os = "macos") {
            assert!(e.ctrl_key && !e.meta_key);
        } else {
            assert!(e.meta_key && !e.ctrl_key);
        }
    }

    #[test]
    fn quick_search_letters() {
        let alt = SlintMods {
            alt: true,
            ..Default::default()
        };
        let e = quick_search_event("“", alt, Some("KeyD")).unwrap();
        assert_eq!((e.code.as_str(), e.key.as_str()), ("KeyD", "d"));
        assert!(
            quick_search_event("č", SlintMods::default(), None).is_none(),
            "no key known"
        );
        let f5 = char::from(Key::F5).to_string();
        assert!(quick_search_event(&f5, SlintMods::default(), None).is_none());
    }

    #[test]
    fn modifier_keys_alone_are_no_keys() {
        let alt = char::from(Key::Alt).to_string();
        assert!(key_event(
            &alt,
            SlintMods {
                alt: true,
                ..Default::default()
            },
            Some("KeyR")
        )
        .is_none());
        let ctrl = char::from(Key::Control).to_string();
        assert!(is_modifier_key(&ctrl));
        assert!(!is_modifier_key("q"));
    }
}
