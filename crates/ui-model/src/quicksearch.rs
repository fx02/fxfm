//! Ported from `ui/lib.mjs`: quick search (the keys that start it, the character a key
//! types, the prefix lookup).

use fxfm_core::config::Settings;
use fxfm_core::listing::Entry;

/// What starts the quick search (Options → Quick search).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickSearchMode {
    Command,
    ControlCommand,
    Option,
    Letters,
    Off,
}

impl QuickSearchMode {
    /// The id kept in the settings ("command", "controlCommand", "option", "letters", "off").
    pub fn id(self) -> &'static str {
        match self {
            QuickSearchMode::Command => "command",
            QuickSearchMode::ControlCommand => "controlCommand",
            QuickSearchMode::Option => "option",
            QuickSearchMode::Letters => "letters",
            QuickSearchMode::Off => "off",
        }
    }
}

/// Quick search key choices as (mode, label); the first is the platform default.
#[cfg(target_os = "linux")]
pub const QUICK_SEARCH_KEYS: &[(QuickSearchMode, &str)] = &[
    (QuickSearchMode::Option, "Alt+letters"),
    (QuickSearchMode::Letters, "Letters alone"),
    (QuickSearchMode::Off, "Off"),
];
/// Quick search key choices as (mode, label); the first is the platform default.
#[cfg(not(target_os = "linux"))]
pub const QUICK_SEARCH_KEYS: &[(QuickSearchMode, &str)] = &[
    (QuickSearchMode::Command, "Command+letters"),
    (QuickSearchMode::ControlCommand, "Control+Command+letters"),
    (QuickSearchMode::Option, "Option+letters"),
    (QuickSearchMode::Letters, "Letters alone"),
    (QuickSearchMode::Off, "Off"),
];

/// The quick search key setting of `settings`; unknown values give the platform default.
pub fn quick_search_mode(settings: &Settings) -> QuickSearchMode {
    QUICK_SEARCH_KEYS
        .iter()
        .find(|(m, _)| m.id() == settings.quick_search)
        .map_or(QUICK_SEARCH_KEYS[0].0, |(m, _)| *m)
}

/// A key event as far as the quick search looks at it (DOM `KeyboardEvent` fields).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyEvent {
    /// Physical key ("KeyL", "Digit2", "Period", …).
    pub code: String,
    /// The character the layout types ("l", "č", "¬" under Option …).
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
    pub shift: bool,
}

/// Command shortcuts macOS keeps (Quit, Hide) never type into the quick search.
const QUICK_SEARCH_RESERVED: [&str; 2] = ["KeyQ", "KeyH"];

/// A single UTF-16 unit letter (JS: `k.length === 1 && /\p{L}/u.test(k)`).
fn single_letter(k: &str) -> Option<char> {
    let mut it = k.chars();
    let c = it.next()?;
    (it.next().is_none() && c.len_utf16() == 1 && is_letter(c)).then_some(c)
}

/// Approximates `\p{L}`: alphabetic and not a number (Roman numerals).
pub(crate) fn is_letter(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric()
}

/// The character a key event types into the quick search under `mode`, or None when the
/// event is not a quick search key. Letters and digits come from the physical key (Option
/// changes what `key` reports); other layout characters (č, ž …) from `key`.
pub fn quick_search_char(e: &KeyEvent, mode: QuickSearchMode) -> Option<String> {
    let want = match mode {
        QuickSearchMode::Command => (false, false, true),
        QuickSearchMode::ControlCommand => (true, false, true),
        QuickSearchMode::Option => (false, true, false),
        QuickSearchMode::Letters => (false, false, false),
        QuickSearchMode::Off => return None,
    };
    if (e.ctrl, e.alt, e.meta) != want {
        return None;
    }
    if e.meta && QUICK_SEARCH_RESERVED.contains(&e.code.as_str()) {
        return None;
    }
    if let Some(l) = e.code.strip_prefix("Key") {
        let mut it = l.chars();
        if let (Some(c @ 'A'..='Z'), None) = (it.next(), it.next()) {
            // Non-Latin layouts and Option report other characters; Latin layouts keep theirs (z/y).
            return Some(match single_letter(&e.key) {
                Some(k) if !e.alt => k.to_lowercase().collect(),
                _ => c.to_ascii_lowercase().to_string(),
            });
        }
    }
    if let Some(d) = e.code.strip_prefix("Digit") {
        let mut it = d.chars();
        if let (Some(c @ '0'..='9'), None) = (it.next(), it.next()) {
            return if e.shift { None } else { Some(c.to_string()) };
        }
    }
    if e.code == "Minus" && e.shift && !e.alt {
        return Some("_".into());
    }
    let plain = match e.code.as_str() {
        "Period" => Some("."),
        "Minus" => Some("-"),
        "Space" => Some(" "),
        _ => None,
    };
    if let (Some(p), false) = (plain, e.shift) {
        // Space alone stays the mark key.
        if e.code == "Space" && mode == QuickSearchMode::Letters {
            return None;
        }
        return Some(p.into());
    }
    match single_letter(&e.key) {
        Some(k) if !e.alt => Some(k.to_lowercase().collect()),
        _ => None,
    }
}

/// A row the quick search looks at: the `..` row never matches.
pub trait QuickSearchRow {
    /// True for the `..` row.
    fn is_up(&self) -> bool;
    /// The row's name.
    fn row_name(&self) -> &str;
}

impl QuickSearchRow for Entry {
    fn is_up(&self) -> bool {
        false
    }
    fn row_name(&self) -> &str {
        &self.name
    }
}

/// Index of an entry whose name starts with `text` (case-insensitive), or None. `dir` 0: the
/// first from the top; 1 / -1: the next / previous after `from`, wrapping. The ".." entry
/// never matches.
pub fn quick_search_find<E: QuickSearchRow>(
    entries: &[E],
    text: &str,
    from: usize,
    dir: i32,
) -> Option<usize> {
    let t = fold(text);
    let n = entries.len();
    let hit = |i: usize| !entries[i].is_up() && fold(entries[i].row_name()).starts_with(&t);
    if n == 0 || t.is_empty() {
        return None;
    }
    if dir == 0 {
        return (0..n).find(|&i| hit(i));
    }
    let n = n as i64;
    (1..=n)
        .map(|s| (from as i64 + dir as i64 * s).rem_euclid(n) as usize)
        .find(|&i| hit(i))
}

use crate::text::fold;

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: &str, key: &str, mods: &str) -> KeyEvent {
        KeyEvent {
            code: code.into(),
            key: key.into(),
            ctrl: mods.contains('c'),
            alt: mods.contains('a'),
            meta: mods.contains('m'),
            shift: mods.contains('s'),
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn quick_search_mode_defaults_to_command_and_rejects_unknown_values() {
        let mut s = Settings {
            quick_search: String::new(),
            ..Settings::default()
        };
        assert_eq!(quick_search_mode(&s), QuickSearchMode::Command);
        s.quick_search = "bogus".into();
        assert_eq!(quick_search_mode(&s), QuickSearchMode::Command);
        s.quick_search = "off".into();
        assert_eq!(quick_search_mode(&s), QuickSearchMode::Off);
        s.quick_search = "letters".into();
        assert_eq!(quick_search_mode(&s), QuickSearchMode::Letters);
    }

    #[test]
    fn quick_search_chars_follow_the_chosen_keys() {
        use QuickSearchMode::*;
        let q = |e: KeyEvent, m| quick_search_char(&e, m);
        let some = |s: &str| Some(s.to_string());
        assert_eq!(q(k("KeyL", "l", "m"), Command), some("l"));
        assert_eq!(q(k("KeyL", "L", "ms"), Command), some("l"));
        assert_eq!(q(k("KeyL", "l", ""), Command), None);
        assert_eq!(q(k("KeyL", "l", "ma"), Command), None);
        assert_eq!(q(k("KeyQ", "q", "m"), Command), None);
        assert_eq!(q(k("KeyH", "h", "m"), Command), None);
        assert_eq!(q(k("KeyL", "l", "mc"), ControlCommand), some("l"));
        assert_eq!(q(k("KeyL", "¬", "a"), Option), some("l"));
        assert_eq!(q(k("KeyL", "l", ""), Letters), some("l"));
        assert_eq!(q(k("Space", " ", ""), Letters), None);
        assert_eq!(q(k("KeyL", "l", "m"), Off), None);
        // Layout characters: z/y swap on a Croatian layout, č from its own key.
        assert_eq!(q(k("KeyY", "z", "m"), Command), some("z"));
        assert_eq!(q(k("Semicolon", "č", "m"), Command), some("č"));
        assert_eq!(q(k("Digit2", "2", "m"), Command), some("2"));
        assert_eq!(q(k("Period", ".", "m"), Command), some("."));
        assert_eq!(q(k("Minus", "_", "ms"), Command), some("_"));
        assert_eq!(q(k("F5", "F5", "m"), Command), None);
    }

    struct Row(bool, &'static str);
    impl QuickSearchRow for Row {
        fn is_up(&self) -> bool {
            self.0
        }
        fn row_name(&self) -> &str {
            self.1
        }
    }

    #[test]
    fn quick_search_finds_name_prefixes_skips_up_and_wraps() {
        let es = [
            Row(true, ".."),
            Row(false, "Apps"),
            Row(false, "lib"),
            Row(false, "Logs"),
            Row(false, "Čitaj"),
            Row(false, "lzma"),
        ];
        assert_eq!(quick_search_find(&es, "l", 0, 0), Some(2));
        assert_eq!(quick_search_find(&es, "LO", 0, 0), Some(3));
        assert_eq!(quick_search_find(&es, ".", 0, 0), None);
        assert_eq!(quick_search_find(&es, "č", 0, 0), Some(4));
        assert_eq!(quick_search_find(&es, "x", 0, 0), None);
        assert_eq!(quick_search_find(&es, "l", 2, 1), Some(3));
        assert_eq!(quick_search_find(&es, "l", 5, 1), Some(2));
        assert_eq!(quick_search_find(&es, "l", 2, -1), Some(5));
        assert_eq!(quick_search_find::<Row>(&[], "l", 0, 0), None);
    }
}
