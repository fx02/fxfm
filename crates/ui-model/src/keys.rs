//! Ported from `ui/lib.mjs`: the modifier mapping (which Mac key acts as TC's Alt and
//! Ctrl), TC key combos from key events, their labels, and which keys the command line leaves
//! to the panels.

use fxfm_core::config::{MacKey, Modifiers, Settings};
use serde::Deserialize;

/// A key event as the combo logic reads it (the fields of a DOM `keydown`).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyEvent {
    /// The physical key (`KeyboardEvent.code`): "KeyD", "F5", "NumpadAdd"…
    pub code: String,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
    pub meta_key: bool,
    /// The Fn state the event itself carries; `None`: use the native Fn state passed along.
    pub fn_key: Option<bool>,
}

/// The key names of the physical codes that are not letters, digits or F-keys.
fn named(code: &str) -> Option<&'static str> {
    Some(match code {
        "NumpadAdd" => "NumAdd",
        "NumpadSubtract" => "NumSubtract",
        "NumpadMultiply" => "NumMultiply",
        "NumpadEnter" => "Enter",
        "Equal" => "=",
        "Minus" => "-",
        "Backslash" => "\\",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "Space" => "Space",
        "Tab" => "Tab",
        "Enter" => "Enter",
        "Backspace" => "Backspace",
        "Delete" => "Delete",
        "Insert" => "Insert",
        "Escape" => "Escape",
        "PageUp" => "PageUp",
        "PageDown" => "PageDown",
        "Home" => "Home",
        "End" => "End",
        _ => return None,
    })
}

/// True for "F1" … "F12".
fn is_f_key(s: &str) -> bool {
    match s.strip_prefix('F') {
        Some(n) => matches!(
            n,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12"
        ),
        None => false,
    }
}

fn key_from_code(code: &str) -> Option<String> {
    if let Some(l) = code.strip_prefix("Key") {
        if l.len() == 1 && l.as_bytes()[0].is_ascii_uppercase() {
            return Some(l.to_string());
        }
    }
    if let Some(d) = code.strip_prefix("Digit") {
        if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() {
            return Some(d.to_string());
        }
    }
    if is_f_key(code) {
        return Some(code.to_string());
    }
    named(code).map(str::to_string)
}

/// The Alt/Ctrl mapping the TC default has: Option = Alt, Control = Ctrl.
pub const DEFAULT_MODIFIERS: Modifiers = Modifiers {
    alt: MacKey::Option,
    ctrl: MacKey::Control,
};

/// True in the Linux build: key names, words like "Finder" and some defaults follow the
/// platform. The functions below take the platform as a parameter; this is the real one.
pub const IS_LINUX: bool = cfg!(target_os = "linux");

/// "Show in Finder" on macOS, "Show in file manager" on Linux.
/// "Show in Finder" on macOS, "Show in file manager" on Linux (this platform).
pub const SHOW_IN_FILE_MANAGER: &str = show_in_file_manager(IS_LINUX);

pub const fn show_in_file_manager(linux: bool) -> &'static str {
    if linux {
        "Show in file manager"
    } else {
        "Show in Finder"
    }
}

/// Keys that can act as Alt or Ctrl, with their names (on Linux Option is Alt and Command is
/// Super). Fn is a macOS key only: the native monitor tracks it, Linux has no such key.
pub fn mac_keys(linux: bool) -> &'static [(MacKey, &'static str)] {
    if linux {
        &[
            (MacKey::Option, "Alt"),
            (MacKey::Control, "Ctrl"),
            (MacKey::Command, "Super"),
        ]
    } else {
        &[
            (MacKey::Option, "Option"),
            (MacKey::Control, "Control"),
            (MacKey::Command, "Command"),
            (MacKey::Fn, "Fn (globe)"),
        ]
    }
}

/// The id of a Mac key as `settings.json` writes it.
pub fn mac_key_id(k: MacKey) -> &'static str {
    match k {
        MacKey::Option => "option",
        MacKey::Control => "control",
        MacKey::Command => "command",
        MacKey::Fn => "fn",
    }
}

/// The key of an id (see [`mac_key_id`]) that exists on the platform, else `None`.
fn mac_key_of(id: Option<&str>, linux: bool) -> Option<MacKey> {
    let id = id?;
    mac_keys(linux)
        .iter()
        .map(|(k, _)| *k)
        .find(|k| mac_key_id(*k) == id)
}

/// The Alt/Ctrl mapping of the saved ids; unknown or doubled keys give the default.
pub fn modifier_map_from_ids(alt: Option<&str>, ctrl: Option<&str>, linux: bool) -> Modifiers {
    let alt = mac_key_of(alt, linux).unwrap_or(DEFAULT_MODIFIERS.alt);
    let ctrl = mac_key_of(ctrl, linux).unwrap_or(DEFAULT_MODIFIERS.ctrl);
    if alt == ctrl {
        DEFAULT_MODIFIERS
    } else {
        Modifiers { alt, ctrl }
    }
}

/// The Alt/Ctrl mapping of `settings`; a key the platform lacks or a doubled one gives the default.
pub fn modifier_map(settings: &Settings, linux: bool) -> Modifiers {
    modifier_map_from_ids(
        Some(mac_key_id(settings.modifiers.alt)),
        Some(mac_key_id(settings.modifiers.ctrl)),
        linux,
    )
}

/// Why the chosen Alt and Ctrl keys cannot be saved, or `None`.
pub fn modifier_choice_error(alt: MacKey, ctrl: MacKey, linux: bool) -> Option<String> {
    if alt != ctrl {
        return None;
    }
    let name = mac_keys(linux)
        .iter()
        .find(|(k, _)| *k == alt)
        .map_or(mac_key_id(alt), |(_, n)| n);
    Some(format!(
        "Alt and Ctrl need different keys: {name} is chosen for both."
    ))
}

/// The TC modifiers of a key event under a mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Command key when it is neither Alt nor Ctrl.
    pub cmd: bool,
    /// A held Control or Option that is neither Alt nor Ctrl (it makes no TC combo).
    pub stray: bool,
    /// Any of Control, Option or Command is held.
    pub any: bool,
}

/// The TC modifiers of a key event under `map`. `fn_held` is the native Fn state (WebKit
/// never reports Fn), used unless the event carries its own `fn_key`.
pub fn tc_modifiers(e: &KeyEvent, map: Modifiers, fn_held: bool) -> TcModifiers {
    let fn_down = e.fn_key.unwrap_or(fn_held);
    let held = |k: MacKey| match k {
        MacKey::Control => e.ctrl_key,
        MacKey::Option => e.alt_key,
        MacKey::Command => e.meta_key,
        MacKey::Fn => fn_down,
    };
    let mapped = |k: MacKey| k == map.alt || k == map.ctrl;
    TcModifiers {
        ctrl: held(map.ctrl),
        alt: held(map.alt),
        shift: e.shift_key,
        cmd: e.meta_key && !mapped(MacKey::Command),
        stray: (e.ctrl_key && !mapped(MacKey::Control)) || (e.alt_key && !mapped(MacKey::Option)),
        any: e.ctrl_key || e.alt_key || e.meta_key,
    }
}

/// Why a key event gives no combo.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NoCombo {
    NoKey,
    Stray,
    MacOwned(String),
}

/// Command+these stay with the native menu (Quit, Hide; Option+Command+H Hide Others) even
/// when Command is Alt or Ctrl. The menu has no Close or Minimize item.
const MAC_OWNED: [&str; 2] = ["Q", "H"];

fn key_combo(e: &KeyEvent, map: Modifiers, fn_held: bool) -> Result<String, NoCombo> {
    let key = key_from_code(&e.code).ok_or(NoCombo::NoKey)?;
    let m = tc_modifiers(e, map, fn_held);
    if m.stray {
        return Err(NoCombo::Stray);
    }
    let command_mapped = map.alt == MacKey::Command || map.ctrl == MacKey::Command;
    if e.meta_key && command_mapped && MAC_OWNED.contains(&key.as_str()) {
        return Err(NoCombo::MacOwned(key));
    }
    Ok(format!(
        "{}{}{}{}{}",
        if m.ctrl { "Ctrl+" } else { "" },
        if m.alt { "Alt+" } else { "" },
        if m.shift { "Shift+" } else { "" },
        if m.cmd { "Cmd+" } else { "" },
        key
    ))
}

/// Canonical TC combo string ("Ctrl+Shift+F6") for a keydown event under the Alt/Ctrl `map`,
/// or `None` (a modifier on its own, an unknown key, a Control/Option that is neither Alt nor
/// Ctrl, or a Command shortcut macOS owns while Command is Alt or Ctrl). `fn_held`: the native
/// Fn state.
pub fn combo_from_event(e: &KeyEvent, map: Modifiers, fn_held: bool) -> Option<String> {
    key_combo(e, map, fn_held).ok()
}

/// Configuration → Keyboard, "Add key": why a real key (not a lone modifier) gives no combo,
/// or `None` when it gives one or is no key at all.
pub fn capture_refusal(e: &KeyEvent, map: Modifiers, linux: bool, fn_held: bool) -> Option<String> {
    match key_combo(e, map, fn_held) {
        Err(NoCombo::MacOwned(key)) => Some(if linux {
            let physical = format!(
                "{}{}{}Super+",
                if e.ctrl_key { "Ctrl+" } else { "" },
                if e.alt_key { "Alt+" } else { "" },
                if e.shift_key { "Shift+" } else { "" }
            );
            format!("{physical}{key} belongs to the desktop.")
        } else {
            let physical = format!(
                "{}{}{}⌘",
                if e.ctrl_key { "⌃" } else { "" },
                if e.alt_key { "⌥" } else { "" },
                if e.shift_key { "⇧" } else { "" }
            );
            format!("{physical}{key} is reserved by macOS.")
        }),
        Err(NoCombo::Stray) => {
            let control = e.ctrl_key && map.alt != MacKey::Control && map.ctrl != MacKey::Control;
            let name = match (control, linux) {
                (true, true) => "Ctrl",
                (true, false) => "Control",
                (false, true) => "Alt",
                (false, false) => "Option",
            };
            Some(format!(
                "{name} is neither Alt nor Ctrl now; choose the Alt and Ctrl keys above."
            ))
        }
        _ => None,
    }
}

/// A canonical combo split into its modifiers and key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Split {
    fnk: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    cmd: bool,
    key: String,
}

fn split_combo(combo: &str) -> Split {
    let mut parts: Vec<&str> = combo.split('+').collect();
    // "Ctrl++" does not occur (the key is "=" / "-" / NumAdd), but a trailing "+" would be the key.
    let key = match parts.pop() {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => "+".to_string(),
    };
    let has = |m: &str| parts.contains(&m);
    Split {
        fnk: has("Fn"),
        ctrl: has("Ctrl"),
        alt: has("Alt"),
        shift: has("Shift"),
        cmd: has("Cmd"),
        key,
    }
}

/// The physical keys of a TC combo under `map`, written like a combo with Ctrl = Control,
/// Alt = Option, Cmd = Command (what macOS's reserved shortcuts are listed in) and a leading
/// "Fn+" when Fn is held.
pub fn physical_combo(combo: &str, map: Modifiers) -> String {
    let c = split_combo(combo);
    let mut held: Vec<MacKey> = Vec::new();
    if c.ctrl {
        held.push(map.ctrl);
    }
    if c.alt {
        held.push(map.alt);
    }
    if c.cmd {
        held.push(MacKey::Command);
    }
    let has = |k: MacKey| held.contains(&k);
    format!(
        "{}{}{}{}{}{}",
        if has(MacKey::Fn) { "Fn+" } else { "" },
        if has(MacKey::Control) { "Ctrl+" } else { "" },
        if has(MacKey::Option) { "Alt+" } else { "" },
        if c.shift { "Shift+" } else { "" },
        if has(MacKey::Command) { "Cmd+" } else { "" },
        c.key
    )
}

/// Label of a TC combo with the keys in use: as macOS menus write it ("⌥F5", "⌃⇧F"), or on
/// Linux as text ("Alt+F5", "Ctrl+Shift+F", Command is Super).
pub fn combo_label(combo: &str, map: Modifiers, linux: bool) -> String {
    let p = split_combo(&physical_combo(combo, map));
    let key = match p.key.as_str() {
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        k => k,
    };
    if linux {
        return format!(
            "{}{}{}{}{}",
            if p.ctrl { "Ctrl+" } else { "" },
            if p.alt { "Alt+" } else { "" },
            if p.shift { "Shift+" } else { "" },
            if p.cmd { "Super+" } else { "" },
            key
        );
    }
    format!(
        "{}{}{}{}{}{}",
        if p.fnk { "fn " } else { "" },
        if p.ctrl { "⌃" } else { "" },
        if p.alt { "⌥" } else { "" },
        if p.shift { "⇧" } else { "" },
        if p.cmd { "⌘" } else { "" },
        key
    )
}

/// True when a key pressed in the command line belongs to the panels, as in TC: F-keys,
/// Ctrl/Alt combos and vertical cursor keys. Plain characters, Backspace, Delete, Left/Right,
/// Home/End and Space stay in the input.
pub fn cmdline_key_goes_to_panel(combo: Option<&str>) -> bool {
    let combo = match combo {
        Some(c) if !c.is_empty() => c,
        _ => return false,
    };
    // Alt+Left/Right (Option+arrows on a Mac) move the caret by word in the field.
    let alt_rest = combo.strip_prefix("Alt+");
    if let Some(rest) = alt_rest {
        let rest = rest.strip_prefix("Shift+").unwrap_or(rest);
        if rest == "Left" || rest == "Right" {
            return false;
        }
    }
    if alt_rest.is_some() || combo.starts_with("Ctrl+") {
        return combo != "Ctrl+Enter";
    }
    let key = combo.strip_prefix("Shift+").unwrap_or(combo);
    if is_f_key(key) {
        return true;
    }
    ["Up", "Down", "PageUp", "PageDown", "Tab"].contains(&combo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(code: &str) -> KeyEvent {
        KeyEvent {
            code: code.into(),
            ..KeyEvent::default()
        }
    }
    fn ctrl(mut e: KeyEvent) -> KeyEvent {
        e.ctrl_key = true;
        e
    }
    fn alt(mut e: KeyEvent) -> KeyEvent {
        e.alt_key = true;
        e
    }
    fn shift(mut e: KeyEvent) -> KeyEvent {
        e.shift_key = true;
        e
    }
    fn meta(mut e: KeyEvent) -> KeyEvent {
        e.meta_key = true;
        e
    }
    const CMD_CTRL: Modifiers = Modifiers {
        alt: MacKey::Option,
        ctrl: MacKey::Command,
    };
    const SWAPPED: Modifiers = Modifiers {
        alt: MacKey::Control,
        ctrl: MacKey::Option,
    };
    const CMD_ALT: Modifiers = Modifiers {
        alt: MacKey::Command,
        ctrl: MacKey::Control,
    };
    const FN_ALT: Modifiers = Modifiers {
        alt: MacKey::Fn,
        ctrl: MacKey::Control,
    };
    const D: Modifiers = DEFAULT_MODIFIERS;

    fn combo(e: KeyEvent, map: Modifiers) -> Option<String> {
        combo_from_event(&e, map, false)
    }
    fn combo_s(e: KeyEvent, map: Modifiers) -> Option<&'static str> {
        combo(e, map).map(|s| &*Box::leak(s.into_boxed_str()))
    }

    #[test]
    fn combo_from_event_matches_fixture() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/keycombos.json"
        );
        let text = std::fs::read_to_string(path).unwrap();
        #[derive(Deserialize)]
        struct Case {
            event: KeyEvent,
            combo: Option<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(&text).unwrap();
        assert!(cases.len() >= 20);
        for c in cases {
            assert_eq!(
                combo_from_event(&c.event, D, false),
                c.combo,
                "{:?}",
                c.event
            );
        }
    }

    #[test]
    fn combo_from_event_ignores_pure_modifiers_and_unknown_codes() {
        assert_eq!(combo(shift(ev("ShiftLeft")), D), None);
        assert_eq!(combo(meta(ev("MetaRight")), D), None);
        assert_eq!(combo(ev("IntlRo"), D), None);
    }

    #[test]
    fn modifier_map_defaults_saved_choice_unusable_values() {
        let ids = |a, c| modifier_map_from_ids(a, c, false);
        assert_eq!(ids(None, None), D);
        assert_eq!(ids(Some("option"), Some("command")), CMD_CTRL);
        assert_eq!(ids(Some("hyper"), Some("command")), CMD_CTRL);
        assert_eq!(ids(Some("command"), Some("command")), D);
        assert_eq!(ids(Some("fn"), Some("control")), FN_ALT);
        // Fn does not exist on Linux.
        assert_eq!(modifier_map_from_ids(Some("fn"), Some("control"), true), D);
        let mut s = Settings::default();
        assert_eq!(modifier_map(&s, false), D);
        s.modifiers = CMD_CTRL;
        assert_eq!(modifier_map(&s, false), CMD_CTRL);
    }

    #[test]
    fn combo_with_the_default_map_is_the_physical_tc_mapping() {
        assert_eq!(combo_s(alt(ev("F5")), D), Some("Alt+F5"));
        assert_eq!(combo_s(ctrl(ev("KeyD")), D), Some("Ctrl+D"));
        assert_eq!(combo_s(meta(ev("KeyD")), D), Some("Cmd+D"));
        assert_eq!(combo_s(meta(ev("KeyQ")), D), Some("Cmd+Q"));
    }

    #[test]
    fn combo_command_as_ctrl() {
        assert_eq!(combo_s(meta(ev("KeyD")), CMD_CTRL), Some("Ctrl+D"));
        assert_eq!(combo_s(alt(ev("F5")), CMD_CTRL), Some("Alt+F5"));
        // Command no longer gives Cmd+, and the unmapped Control gives no command at all.
        assert_eq!(combo_s(ctrl(ev("KeyD")), CMD_CTRL), None);
        assert_eq!(combo_s(ev("F5"), CMD_CTRL), Some("F5"));
        assert_eq!(combo_s(shift(ev("F6")), CMD_CTRL), Some("Shift+F6"));
        // Keys the native menu owns stay with it (Quit, Hide, Hide Others) ...
        for code in ["KeyQ", "KeyH"] {
            assert_eq!(combo_s(meta(ev(code)), CMD_CTRL), None, "{code}");
        }
        assert_eq!(combo_s(alt(meta(ev("KeyH"))), CMD_CTRL), None);
        // ... the rest are TC keys (the menu has no Close or Minimize).
        assert_eq!(combo_s(meta(ev("KeyW")), CMD_CTRL), Some("Ctrl+W"));
        assert_eq!(combo_s(meta(ev("KeyM")), CMD_CTRL), Some("Ctrl+M"));
        assert_eq!(combo_s(meta(ev("KeyW")), CMD_ALT), Some("Alt+W"));
    }

    #[test]
    fn capture_refusal_explains_keys_that_give_no_combo() {
        let r = |e: KeyEvent, m, linux| capture_refusal(&e, m, linux, false);
        assert_eq!(
            r(meta(ev("KeyQ")), CMD_CTRL, false).as_deref(),
            Some("⌘Q is reserved by macOS.")
        );
        assert_eq!(
            r(alt(meta(ev("KeyH"))), CMD_CTRL, false).as_deref(),
            Some("⌥⌘H is reserved by macOS.")
        );
        assert!(r(ctrl(ev("KeyD")), CMD_CTRL, false)
            .unwrap()
            .starts_with("Control is neither Alt nor Ctrl"));
        assert!(r(alt(ev("KeyD")), CMD_ALT, false)
            .unwrap()
            .starts_with("Option is neither"));
        assert_eq!(r(meta(ev("KeyD")), CMD_CTRL, false), None);
        assert_eq!(r(shift(ev("ShiftLeft")), CMD_CTRL, false), None);
        assert_eq!(r(meta(ev("KeyQ")), D, false), None);
        // Linux wording.
        assert_eq!(
            r(alt(meta(ev("KeyH"))), CMD_CTRL, true).as_deref(),
            Some("Alt+Super+H belongs to the desktop.")
        );
        assert!(r(ctrl(ev("KeyD")), CMD_CTRL, true)
            .unwrap()
            .starts_with("Ctrl is neither Alt nor Ctrl"));
    }

    #[test]
    fn combo_control_as_alt_and_option_as_ctrl_swapped() {
        assert_eq!(combo_s(ctrl(ev("F5")), SWAPPED), Some("Alt+F5"));
        assert_eq!(combo_s(alt(ev("KeyD")), SWAPPED), Some("Ctrl+D"));
        assert_eq!(
            combo_s(alt(ctrl(ev("Space"))), SWAPPED),
            Some("Ctrl+Alt+Space")
        );
        // The unmapped Command still gives Cmd+.
        assert_eq!(combo_s(meta(ev("KeyD")), SWAPPED), Some("Cmd+D"));
        assert_eq!(combo_s(meta(ev("KeyQ")), SWAPPED), Some("Cmd+Q"));
    }

    #[test]
    fn combo_command_as_alt() {
        assert_eq!(combo_s(meta(ev("F5")), CMD_ALT), Some("Alt+F5"));
        assert_eq!(combo_s(alt(ev("F5")), CMD_ALT), None);
        assert_eq!(combo_s(ctrl(ev("KeyD")), CMD_ALT), Some("Ctrl+D"));
    }

    #[test]
    fn tc_modifiers_of_events() {
        let t = |e: KeyEvent, m| tc_modifiers(&e, m, false);
        assert_eq!(
            t(meta(ev("KeyW")), CMD_CTRL),
            TcModifiers {
                ctrl: true,
                alt: false,
                shift: false,
                cmd: false,
                stray: false,
                any: true
            }
        );
        assert_eq!(
            t(ctrl(ev("KeyW")), CMD_CTRL),
            TcModifiers {
                ctrl: false,
                alt: false,
                shift: false,
                cmd: false,
                stray: true,
                any: true
            }
        );
        assert!(!t(ev("KeyW"), D).any);
        assert!(!t(shift(ev("KeyW")), D).any);
    }

    #[test]
    fn fn_as_alt_the_native_fn_state_makes_the_combo() {
        let f5 = ev("F5");
        assert_eq!(combo_from_event(&f5, FN_ALT, false), Some("F5".into()));
        assert_eq!(combo_from_event(&f5, FN_ALT, true), Some("Alt+F5".into()));
        // Option is neither Alt nor Ctrl now: a stray key.
        assert_eq!(combo_from_event(&alt(ev("F5")), FN_ALT, true), None);
        // Fn held while Fn is not mapped changes nothing.
        assert_eq!(combo_from_event(&f5, D, true), Some("F5".into()));
        let with_fn = KeyEvent {
            fn_key: Some(true),
            ..ev("F5")
        };
        assert_eq!(
            combo_from_event(&with_fn, FN_ALT, false),
            Some("Alt+F5".into())
        );
        assert_eq!(combo_label("Alt+F5", FN_ALT, false), "fn F5");
        assert_eq!(physical_combo("Ctrl+Alt+X", FN_ALT), "Fn+Ctrl+X");
        let fn_ctrl = Modifiers {
            alt: MacKey::Option,
            ctrl: MacKey::Fn,
        };
        assert_eq!(combo_label("Ctrl+Alt+X", fn_ctrl, false), "fn ⌥X");
    }

    #[test]
    fn combo_label_and_physical_combo_show_the_keys_in_use() {
        let l = |c, m| combo_label(c, m, false);
        assert_eq!(l("Alt+F5", D), "⌥F5");
        assert_eq!(l("Alt+F5", CMD_ALT), "⌘F5");
        assert_eq!(l("Ctrl+Shift+F", D), "⌃⇧F");
        assert_eq!(l("Ctrl+D", CMD_CTRL), "⌘D");
        assert_eq!(l("Ctrl+Alt+Space", SWAPPED), "⌃⌥Space");
        assert_eq!(l("Ctrl+Down", D), "⌃↓");
        assert_eq!(l("F3", D), "F3");
        assert_eq!(l("Cmd+Q", D), "⌘Q");
        assert_eq!(physical_combo("Ctrl+D", SWAPPED), "Alt+D");
        assert_eq!(physical_combo("Alt+Up", SWAPPED), "Ctrl+Up");
        assert_eq!(physical_combo("Ctrl+Shift+F", CMD_CTRL), "Shift+Cmd+F");
        // Linux writes text, Command is Super.
        assert_eq!(combo_label("Ctrl+Shift+F", D, true), "Ctrl+Shift+F");
        assert_eq!(combo_label("Cmd+Q", D, true), "Super+Q");
    }

    #[test]
    fn modifier_choice_error_refuses_one_key_for_both() {
        assert_eq!(
            modifier_choice_error(MacKey::Option, MacKey::Control, false),
            None
        );
        assert_eq!(
            modifier_choice_error(MacKey::Command, MacKey::Command, false).as_deref(),
            Some("Alt and Ctrl need different keys: Command is chosen for both.")
        );
    }

    #[test]
    fn cmdline_key_goes_to_panel_cases() {
        for k in [
            "F3", "F5", "Shift+F6", "F12", "Ctrl+D", "Ctrl+R", "Alt+F1", "Up", "Down", "PageDown",
            "Tab",
        ] {
            assert!(cmdline_key_goes_to_panel(Some(k)), "{k}");
        }
        for k in [
            "A",
            "Shift+A",
            "1",
            "Space",
            "Backspace",
            "Delete",
            "Left",
            "Right",
            "Home",
            "End",
            "Enter",
            "Ctrl+Enter",
            "Escape",
            "Alt+Left",
            "Alt+Shift+Right",
        ] {
            assert!(!cmdline_key_goes_to_panel(Some(k)), "{k}");
        }
        assert!(!cmdline_key_goes_to_panel(None));
    }
}
