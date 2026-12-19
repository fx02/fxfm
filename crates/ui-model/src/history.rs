//! Ported from `ui/lib.mjs`: the quick filter, folder history and the shortcut table.

use std::collections::BTreeMap;

use fxfm_core::keymap::CommandDef;

use crate::listing::match_mask;
use crate::text::fold;

/// Quick filter (Ctrl+S): `pattern` with `*` or `?` is a mask (several split by ";"),
/// anything else must appear in the name; case does not matter.
pub fn filter_match(name: &str, pattern: &str) -> bool {
    let p = pattern.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if p.is_empty() {
        return true;
    }
    if p.contains(['*', '?']) {
        return match_mask(name, p);
    }
    fold(name).contains(&fold(p))
}

/// Folder history: at most this many places back (and forward).
pub const HISTORY_MAX: usize = 50;

/// One place in the folder history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryItem {
    pub location: String,
    /// The row the cursor was on there.
    pub cursor_name: Option<String>,
}

/// `list` with `item` added at the end (an equal last location is replaced), capped at HISTORY_MAX.
pub fn push_history(list: &[HistoryItem], item: HistoryItem) -> Vec<HistoryItem> {
    let keep = match list.last() {
        Some(l) if l.location == item.location => list.len() - 1,
        _ => list.len(),
    };
    let mut out = list[..keep].to_vec();
    out.push(item);
    let skip = out.len().saturating_sub(HISTORY_MAX);
    out.split_off(skip)
}

/// Help → Keyboard shortcuts: [menu, title, keys] per command in registry order; `keys` are
/// the combos bound to it in `keymap` (combo → id), labelled with `label`, or "—". The combos
/// of one command come in the map's (sorted) order.
pub fn key_table_rows(
    commands: &[CommandDef],
    keymap: &BTreeMap<String, String>,
    label: &dyn Fn(&str) -> String,
) -> Vec<[String; 3]> {
    commands
        .iter()
        .map(|c| {
            let keys: Vec<String> = keymap
                .iter()
                .filter(|(_, id)| id.as_str() == c.id)
                .map(|(k, _)| label(k))
                .collect();
            [
                c.menu.to_string(),
                c.title.to_string(),
                if keys.is_empty() {
                    "—".to_string()
                } else {
                    keys.join(", ")
                },
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_match_text_inside_the_name_or_masks_with_star_and_question_mark() {
        assert!(filter_match("Report.PDF", "port"));
        assert!(filter_match("Report.PDF", "*.pdf"));
        assert!(filter_match("a.txt", "*.pdf;*.txt"));
        assert!(!filter_match("a.txt", "*.pdf"));
        assert!(!filter_match("a.txt", "b"));
        assert!(filter_match("a.txt", "  "));
    }

    #[test]
    fn match_mask_as_tc_does() {
        // The JS matchMask test.
        assert!(match_mask("index.PHP", "*.php"));
        assert!(match_mask("čćžšđ.txt", "*.txt"));
        // NFD file name (as macOS may store it) against an NFC mask
        assert!(match_mask("c\u{30c}apek.txt", "č*.txt"));
        assert!(match_mask("Makefile", "*.*"));
        assert!(match_mask("a.sh", "*.php;*.sh"));
        assert!(match_mask("a.sh", "*.php *.sh"));
        assert!(!match_mask("a.txt", "*.php;*.sh"));
        assert!(match_mask("ab.md", "a?.md"));
        assert!(!match_mask("abc.md", "a?.md"));
        assert!(match_mask("a+b(1).md", "a+b(?).md"));
        assert!(!match_mask("x.md", ""));
    }

    fn item(l: &str, c: Option<&str>) -> HistoryItem {
        HistoryItem {
            location: l.into(),
            cursor_name: c.map(String::from),
        }
    }

    #[test]
    fn push_history_appends_replaces_an_equal_last_place_keeps_history_max() {
        let mut h = push_history(&[], item("/a", None));
        h = push_history(&h, item("/b", Some("x")));
        h = push_history(&h, item("/b", Some("y")));
        assert_eq!(h, [item("/a", None), item("/b", Some("y"))]);
        for i in 0..60 {
            h = push_history(&h, item(&format!("/{i}"), None));
        }
        assert_eq!(h.len(), HISTORY_MAX);
        assert_eq!(h.last().unwrap().location, "/59");
    }

    #[test]
    fn key_table_rows_every_command_with_its_bound_keys_or_a_dash() {
        let cmds = [
            CommandDef {
                id: "cm_copy",
                menu: "Files",
                title: "Copy",
                defaults: &[],
                available: true,
            },
            CommandDef {
                id: "cm_x",
                menu: "Help",
                title: "X",
                defaults: &[],
                available: true,
            },
        ];
        let km: BTreeMap<String, String> = [
            ("F5", "cm_copy"),
            ("Shift+F5", "cm_copy"),
            ("F6", "cm_move"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let rows = key_table_rows(&cmds, &km, &|k| format!("[{k}]"));
        let s = |a: &str, b: &str, c: &str| [a.to_string(), b.to_string(), c.to_string()];
        assert_eq!(
            rows,
            [s("Files", "Copy", "[F5], [Shift+F5]"), s("Help", "X", "—")]
        );
    }
}
