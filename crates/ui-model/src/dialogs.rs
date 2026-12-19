//! Ported from `ui/lib.mjs`: modal key timing, name checks, job results, key rows.

use crate::location::{is_remote, join_location, last_component, parse_remote};
use fxfm_core::config::Modifiers;
use fxfm_core::keymap::{CommandDef, KeyCombo};
use std::collections::BTreeMap;

use crate::cmdline::parse_cd;
use crate::hotlist::{flatten_nodes, TreeNode};

/// A modal ignores Enter/Escape (and Space on a button) in its first this many ms.
pub const MODAL_KEY_DELAY: f64 = 150.0;

/// A modal opened this long after an activation key counts as opened by it.
pub const OPENED_BY_KEY_MS: f64 = 1000.0;

/// The last keydown: its `key` and the time `at` (ms) it happened.
#[derive(Debug, Clone, PartialEq)]
pub struct LastKey {
    pub key: String,
    pub at: f64,
}

/// True when the last keydown was Enter, Escape or Space shortly before a modal opened at
/// `opened_at`: only then may that key still be a stray one.
pub fn opened_by_activation_key(last: Option<&LastKey>, opened_at: f64) -> bool {
    last.is_some_and(|l| {
        ["Enter", "Escape", " "].contains(&l.key.as_str()) && opened_at - l.at < OPENED_BY_KEY_MS
    })
}

/// A keydown seen by a modal.
#[derive(Debug, Clone, PartialEq)]
pub struct ModalKey<'a> {
    pub key: &'a str,
    pub repeat: bool,
    pub on_button: bool,
}

/// True when a modal must ignore the key: Enter, Escape or Space on a button (activation /
/// dismissal) in the first MODAL_KEY_DELAY ms, an auto-repeated Enter, or an auto-repeated
/// Space on a button. Typing always passes.
pub fn modal_key_blocked(k: &ModalKey, ms_since_open: f64) -> bool {
    let activates = k.key == "Enter" || (k.key == " " && k.on_button);
    if ms_since_open < MODAL_KEY_DELAY && (activates || k.key == "Escape") {
        return true;
    }
    k.repeat && activates
}

/// Inline rename outcome (no trimming of the name).
#[derive(Debug, Clone, PartialEq)]
pub enum RenameDecision {
    Same,
    Invalid { reason: String },
    Rename { name: String },
    Move { target: String },
}

/// Inline rename: what typing `value` for `original` (in the folder `dir`, if known) means.
pub fn rename_decision(original: &str, value: &str, dir: Option<&str>) -> RenameDecision {
    if value == original {
        return RenameDecision::Same;
    }
    if value.trim().is_empty() {
        return RenameDecision::Invalid {
            reason: "empty name".into(),
        };
    }
    if value.contains('/') {
        // As in TC: a path moves the item ("../a.txt" one folder up, "sub/a.txt" into sub).
        let target = dir.and_then(|d| rename_target(d, original, value));
        let (Some(target), Some(dir)) = (target, dir) else {
            return RenameDecision::Invalid {
                reason: format!("invalid path '{value}'"),
            };
        };
        if target == join_location(dir, original) {
            return RenameDecision::Same;
        }
        return RenameDecision::Move { target };
    }
    if value == "." || value == ".." {
        return RenameDecision::Invalid {
            reason: format!("invalid name '{value}'"),
        };
    }
    RenameDecision::Rename {
        name: value.to_string(),
    }
}

/// F2 with a path (TC): where `original` in the folder `dir` goes for the typed `value`:
/// relative to `dir` (".." goes up), absolute ("/…") for a local folder; a trailing "/" keeps
/// the name. On a server the path stays on that server. None when it would end above the root,
/// is empty, or is absolute on a server.
pub fn rename_target(dir: &str, original: &str, value: &str) -> Option<String> {
    let r = parse_remote(dir);
    let base: &str = match &r {
        Some(r) if r.path.is_empty() => "/",
        Some(r) => &r.path,
        None => dir,
    };
    if value.starts_with('/') && r.is_some() {
        return None;
    }
    let mut parts: Vec<&str> = if value.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').filter(|p| !p.is_empty()).collect()
    };
    for p in value.split('/') {
        if p.is_empty() || p == "." {
            continue;
        }
        if p == ".." {
            parts.pop()?;
        } else {
            parts.push(p);
        }
    }
    if value.ends_with('/') {
        parts.push(original);
    }
    if parts.is_empty() {
        return None;
    }
    let path = format!("/{}", parts.join("/"));
    Some(match r {
        Some(r) => format!("{}://{}{}", r.scheme, r.server, path),
        None => path,
    })
}

/// First real component of a relative path ("./a/b" -> "a").
pub fn first_component(name: &str) -> &str {
    name.split('/')
        .find(|c| !c.is_empty() && *c != ".")
        .unwrap_or("")
}

/// Error text for a new folder (nested "a/b/c" allowed) or file name, or None when valid: no
/// absolute paths, no ".." and at least one real component.
pub fn new_name_error(name: &str, nested: bool) -> Option<String> {
    if name.starts_with('/') {
        return Some("Absolute paths are not allowed".into());
    }
    if !nested && name.contains('/') {
        return Some("The name must not contain '/'".into());
    }
    if name.split('/').any(|p| p == "..") {
        return Some("'..' is not allowed".into());
    }
    if first_component(name).is_empty() {
        return Some(format!("Invalid name '{name}'"));
    }
    None
}

/// Confirmation before a "Delete permanently" follow-up job.
pub fn permanent_confirm_text(paths: &[String]) -> String {
    if paths.len() == 1 {
        format!("Delete \"{}\" permanently?", last_component(&paths[0]))
    } else {
        format!("Delete {} remaining item(s) permanently?", paths.len())
    }
}

/// The counts of a finished job (`job://done` summary).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobSummary {
    pub done: u64,
    pub skipped: u64,
    pub cancelled: bool,
}

/// A `job://done` payload: the summary of a job that ran, or the error that stopped it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobDone {
    pub summary: Option<JobSummary>,
    pub error: Option<String>,
}

/// A job://done payload of a job that ran to the end (skips allowed).
pub fn job_succeeded(done: &JobDone) -> bool {
    done.summary.as_ref().is_some_and(|s| !s.cancelled) && done.error.is_none()
}

/// An upload-back job (one file) ended with the file in the archive (not skipped after an error).
pub fn upload_succeeded(done: &JobDone) -> bool {
    job_succeeded(done)
        && done
            .summary
            .as_ref()
            .is_some_and(|s| s.done > 0 && s.skipped == 0)
}

/// Start folder of the folder picker: the Command's local `cd` target, else the active
/// panel's location.
pub fn picker_start(command: &str, home: &str, active_location: &str) -> String {
    match parse_cd(command, home) {
        Some(loc) if !is_remote(&loc) => loc,
        _ => active_location.to_string(),
    }
}

/// 1-based position of the node at `path` in the flattened list (what the config dialog
/// shows), or None.
pub fn selected_position<N: TreeNode>(nodes: &[N], path: Option<&[usize]>) -> Option<usize> {
    let path = path?;
    flatten_nodes(nodes)
        .iter()
        .position(|r| r.path == path)
        .map(|i| i + 1)
}

/// What macOS does with each reserved combo (keymap SYSTEM_RESERVED, physical keys).
fn system_use(physical: &str) -> Option<&'static str> {
    Some(match physical {
        "Ctrl+Up" => "Mission Control",
        "Ctrl+Down" => "Application windows",
        "Ctrl+Left" => "Move left a space",
        "Ctrl+Right" => "Move right a space",
        "Ctrl+Space" => "Select the previous input source",
        "Ctrl+Alt+Space" => "Select the next input source",
        _ => return None,
    })
}

/// Warning for a binding (TC combo) macOS takes before fxfm sees it, with the keys in use
/// under `map`.
pub fn conflict_message(combo: &KeyCombo, map: &Modifiers) -> String {
    let label = combo.label(map);
    if cfg!(target_os = "linux") {
        return format!(
            "The desktop may use {label} itself; choose another key if it does not reach fxfm."
        );
    }
    // A combo that needs Fn has "Fn+" in front in JS and so matches no reserved one.
    let use_ = if combo.uses_fn(map) {
        None
    } else {
        system_use(&combo.physical(map).to_string())
    }
    .unwrap_or("a system shortcut");
    format!("macOS uses {label} for {use_}. Turn it off in System Settings → Keyboard → Keyboard Shortcuts or choose another key.")
}

/// One row of Configuration → Keyboard.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyRow {
    pub id: String,
    /// "Files › Copy".
    pub label: String,
    /// Sorted combos.
    pub keys: Vec<String>,
}

/// Configuration → Keyboard rows, in registry order, with keys sorted. `keymap` is combo →
/// command id; ids not in `commands` are ignored.
pub fn key_rows(commands: &[CommandDef], keymap: &BTreeMap<String, String>) -> Vec<KeyRow> {
    commands
        .iter()
        .map(|c| {
            let mut keys: Vec<String> = keymap
                .iter()
                .filter(|(_, id)| id.as_str() == c.id)
                .map(|(combo, _)| combo.clone())
                .collect();
            keys.sort();
            KeyRow {
                id: c.id.to_string(),
                label: format!("{} › {}", c.menu, c.title),
                keys,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::hotlist::{HotItem, HotNode};

    fn k(key: &str, repeat: bool, on_button: bool) -> ModalKey<'_> {
        ModalKey {
            key,
            repeat,
            on_button,
        }
    }

    #[test]
    fn modal_key_blocked_early_and_repeat() {
        assert!(modal_key_blocked(&k("Enter", false, false), 50.0));
        assert!(modal_key_blocked(&k("Escape", false, false), 149.0));
        assert!(!modal_key_blocked(&k("Enter", false, false), 150.0));
        assert!(modal_key_blocked(&k("Enter", true, false), 5000.0));
        assert!(modal_key_blocked(&k(" ", true, true), 5000.0));
        assert!(!modal_key_blocked(&k(" ", true, false), 5000.0));
        assert!(!modal_key_blocked(&k("a", true, false), 5000.0));
        assert!(!modal_key_blocked(&k("Escape", false, false), 5000.0));
    }

    #[test]
    fn modal_key_blocked_typing_passes() {
        for key in [
            "a",
            "Z",
            "1",
            "Backspace",
            "Delete",
            "ArrowLeft",
            "Home",
            "Tab",
        ] {
            assert!(!modal_key_blocked(&k(key, false, false), 0.0), "{key}");
        }
        assert!(!modal_key_blocked(&k(" ", false, false), 10.0));
        assert!(modal_key_blocked(&k(" ", false, true), 10.0));
        assert!(!modal_key_blocked(&k(" ", false, true), 150.0));
        assert!(modal_key_blocked(&k("Enter", false, false), 10.0));
        assert!(modal_key_blocked(&k("Escape", false, false), 10.0));
    }

    #[test]
    fn opened_by_activation_key_cases() {
        let l = |key: &str, at: f64| {
            Some(LastKey {
                key: key.into(),
                at,
            })
        };
        assert!(opened_by_activation_key(
            l("Enter", 1000.0).as_ref(),
            1100.0
        ));
        assert!(opened_by_activation_key(
            l("Escape", 1000.0).as_ref(),
            1999.0
        ));
        assert!(!opened_by_activation_key(l("F5", 1000.0).as_ref(), 1001.0));
        assert!(!opened_by_activation_key(
            l("Enter", 1000.0).as_ref(),
            2000.0
        ));
        assert!(!opened_by_activation_key(None, 5.0));
    }

    fn rename(name: &str) -> RenameDecision {
        RenameDecision::Rename { name: name.into() }
    }

    #[test]
    fn rename_decision_compares_untrimmed() {
        assert_eq!(
            rename_decision(" a.txt ", " a.txt ", None),
            RenameDecision::Same
        );
        assert_eq!(rename_decision(" a.txt ", "a.txt", None), rename("a.txt"));
        assert_eq!(rename_decision("a", "b ", None), rename("b "));
        assert!(matches!(
            rename_decision("a", "   ", None),
            RenameDecision::Invalid { .. }
        ));
        assert!(matches!(
            rename_decision("a", "", None),
            RenameDecision::Invalid { .. }
        ));
        assert!(matches!(
            rename_decision("a", "x/y", None),
            RenameDecision::Invalid { .. }
        ));
    }

    #[test]
    fn rename_target_and_decision_with_path() {
        let t = |dir: &str, v: &str| rename_target(dir, "a.txt", v);
        assert_eq!(t("/x/y", "../a.txt").as_deref(), Some("/x/a.txt"));
        assert_eq!(t("/x/y", "../../b.txt").as_deref(), Some("/b.txt"));
        assert_eq!(t("/x/y", "sub/a.txt").as_deref(), Some("/x/y/sub/a.txt"));
        assert_eq!(t("/x/y", "../").as_deref(), Some("/x/a.txt"));
        assert_eq!(t("/x/y", "./sub/").as_deref(), Some("/x/y/sub/a.txt"));
        assert_eq!(t("/x/y", "/tmp/c.txt").as_deref(), Some("/tmp/c.txt"));
        assert_eq!(t("/x", "../../a.txt"), None);
        assert_eq!(
            t("sftp://web/var/www", "../a.txt").as_deref(),
            Some("sftp://web/var/a.txt")
        );
        assert_eq!(t("sftp://web/var/www", "/etc/a.txt"), None);
        assert_eq!(
            rename_decision("a.txt", "../a.txt", Some("/x/y")),
            RenameDecision::Move {
                target: "/x/a.txt".into()
            }
        );
        assert_eq!(
            rename_decision("a.txt", "./a.txt", Some("/x/y")),
            RenameDecision::Same
        );
        assert!(matches!(
            rename_decision("a.txt", "../../../a", Some("/x")),
            RenameDecision::Invalid { .. }
        ));
        assert_eq!(
            rename_decision("a.txt", "b.txt", Some("/x")),
            rename("b.txt")
        );
    }

    #[test]
    fn new_name_error_cases() {
        assert_eq!(new_name_error("a/b/c", true), None);
        assert_eq!(new_name_error("new folder", true), None);
        assert!(new_name_error("/abs", true).is_some());
        assert!(new_name_error("a/../b", true).is_some());
        assert!(new_name_error("..", true).is_some());
        assert!(new_name_error(".", true).is_some());
        assert!(new_name_error("./", true).is_some());
        assert_eq!(new_name_error("x.txt", false), None);
        assert!(new_name_error("a/b", false).is_some());
        assert!(new_name_error("..", false).is_some());
        assert_eq!(first_component("./a/b"), "a");
        assert_eq!(first_component("a//b"), "a");
    }

    #[test]
    fn permanent_confirm_text_names_single_item() {
        assert_eq!(
            permanent_confirm_text(&["/x/a.txt".into()]),
            "Delete \"a.txt\" permanently?"
        );
        assert_eq!(
            permanent_confirm_text(&["/x/a".into(), "/x/b".into()]),
            "Delete 2 remaining item(s) permanently?"
        );
    }

    fn done(done: u64, skipped: u64, cancelled: bool) -> JobDone {
        JobDone {
            summary: Some(JobSummary {
                done,
                skipped,
                cancelled,
            }),
            error: None,
        }
    }

    #[test]
    fn job_succeeded_cases() {
        assert!(job_succeeded(&done(2, 1, false)));
        assert!(!job_succeeded(&done(0, 0, true)));
        assert!(!job_succeeded(&JobDone {
            summary: None,
            error: Some("x".into())
        }));
    }

    #[test]
    fn upload_succeeded_cases() {
        assert!(upload_succeeded(&done(1, 0, false)));
        assert!(!upload_succeeded(&done(0, 1, false)));
        assert!(!upload_succeeded(&done(0, 0, false)));
        assert!(!upload_succeeded(&done(1, 0, true)));
        assert!(!upload_succeeded(&JobDone {
            summary: None,
            error: Some("x".into())
        }));
    }

    #[test]
    fn selected_position_is_flat_index() {
        let item = |t: &str| {
            HotNode::Item(HotItem {
                title: t.into(),
                command: String::new(),
                target: String::new(),
            })
        };
        let n = vec![
            HotNode::Submenu {
                title: "S".into(),
                children: vec![item("b")],
            },
            item("d"),
        ];
        assert_eq!(selected_position(&n, Some(&[0])), Some(1));
        assert_eq!(selected_position(&n, Some(&[0, 0])), Some(2));
        assert_eq!(selected_position(&n, Some(&[1])), Some(3));
        assert_eq!(selected_position(&n, None), None);
    }

    #[test]
    fn picker_start_cases() {
        assert_eq!(
            picker_start("cd ~/Downloads", "/Users/x", "/tmp"),
            "/Users/x/Downloads"
        );
        assert_eq!(picker_start("cd sftp://h/x", "/Users/x", "/tmp"), "/tmp");
        assert_eq!(picker_start("ls", "/Users/x", "/tmp"), "/tmp");
        assert_eq!(picker_start("", "/Users/x", "/tmp"), "/tmp");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn conflict_message_names_the_feature() {
        use fxfm_core::config::MacKey;
        let c = |s: &str| s.parse::<KeyCombo>().unwrap();
        let d = Modifiers::default();
        assert_eq!(
            conflict_message(&c("Ctrl+Up"), &d),
            "macOS uses ⌃↑ for Mission Control. Turn it off in System Settings → Keyboard → Keyboard Shortcuts or choose another key."
        );
        // Control as TC Alt: TC Alt+Up is the reserved Control+Up.
        let swapped = Modifiers {
            alt: MacKey::Control,
            ctrl: MacKey::Option,
        };
        assert!(conflict_message(&c("Alt+Up"), &swapped)
            .starts_with("macOS uses ⌃↑ for Mission Control."));
        assert!(conflict_message(&c("Ctrl+Space"), &d)
            .starts_with("macOS uses ⌃Space for Select the previous input source."));
        assert!(conflict_message(&c("Ctrl+F12"), &d)
            .starts_with("macOS uses ⌃F12 for a system shortcut."));
    }

    #[test]
    fn key_rows_registry_order() {
        let cmd = |id, menu, title| CommandDef {
            id,
            menu,
            title,
            defaults: &[],
            available: true,
        };
        let commands = [
            cmd("cm_copy", "Files", "Copy"),
            cmd("cm_rename", "Files", "Rename"),
            cmd("cm_root", "Commands", "Root directory"),
        ];
        let km: BTreeMap<String, String> = [
            ("Shift+F6", "cm_rename"),
            ("F2", "cm_rename"),
            ("F5", "cm_copy"),
            ("F9", "cm_gone"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let row = |id: &str, label: &str, keys: &[&str]| KeyRow {
            id: id.into(),
            label: label.into(),
            keys: keys.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            key_rows(&commands, &km),
            vec![
                row("cm_copy", "Files › Copy", &["F5"]),
                row("cm_rename", "Files › Rename", &["F2", "Shift+F6"]),
                row("cm_root", "Commands › Root directory", &[]),
            ]
        );
    }
}
