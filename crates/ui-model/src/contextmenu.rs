//! Ported from `ui/lib.mjs`: the right-click menu of a panel.

/// "Show in Finder" on macOS, "Show in file manager" on Linux.
use crate::keys::SHOW_IN_FILE_MANAGER;

/// One entry of a context menu.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuItem {
    /// (id, label): a command id or an own action.
    Item(&'static str, String),
    /// A separator line.
    Separator,
}

/// Every right-click item in menu order: Some((id, label)) or None for a separator.
pub const CONTEXT_ITEMS: &[Option<(&str, &str)>] = &[
    Some(("open", "Open")),
    Some(("cm_view", "View")),
    Some(("open_with", "Open with…")),
    Some(("quick_look", "Quick Look")),
    Some(("show_in_finder", SHOW_IN_FILE_MANAGER)),
    None,
    Some(("cm_copy_names_to_clip", "Copy name")),
    Some(("cm_copy_full_names_to_clip", "Copy path")),
    Some(("cm_copy_share_links", "Copy network path…")),
    None,
    Some(("cm_cut_to_clipboard", "Cut")),
    Some(("cm_copy_to_clipboard", "Copy")),
    Some(("cm_paste_from_clipboard", "Paste")),
    None,
    Some(("cm_packfiles", "Pack files…")),
    Some(("cm_delete", "Delete")),
    Some(("cm_rename", "Rename")),
    None,
    Some(("cm_chmod", "Change attributes…")),
];

/// Items that need the item on this computer (an archive item shows its archive).
const LOCAL_ONLY: [&str; 1] = ["show_in_finder"];
/// Items only for files on a network volume.
const NETWORK_ONLY: [&str; 1] = ["cm_copy_share_links"];

/// Right-click menu of a panel. `entry`: the row under the pointer, `Some(up)` with `up` true
/// for the `..` row (None: empty space; both give only Paste); `n`: how many items the commands
/// act on; `off`: ids switched off in Options; `local`: the items are on this computer (not on
/// a server); `network`: they are local files on a network volume. Separators never lead,
/// trail or repeat.
pub fn context_menu_items(
    entry: Option<bool>,
    n: usize,
    off: &[&str],
    local: bool,
    network: bool,
) -> Vec<MenuItem> {
    let only_paste = entry.unwrap_or(true);
    let s = if n > 1 { "s" } else { "" };
    let mut out: Vec<MenuItem> = Vec::new();
    for it in CONTEXT_ITEMS {
        let Some((id, label)) = *it else {
            if matches!(out.last(), Some(MenuItem::Item(..))) {
                out.push(MenuItem::Separator);
            }
            continue;
        };
        if off.contains(&id)
            || (only_paste && id != "cm_paste_from_clipboard")
            || (!local && LOCAL_ONLY.contains(&id))
            || (!network && NETWORK_ONLY.contains(&id))
        {
            continue;
        }
        let plural = id == "cm_copy_names_to_clip" || id == "cm_copy_full_names_to_clip";
        out.push(MenuItem::Item(
            id,
            if plural {
                format!("{label}{s}")
            } else {
                label.to_string()
            },
        ));
    }
    while out.last() == Some(&MenuItem::Separator) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(items: &[MenuItem]) -> Vec<&str> {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Item(id, _) => *id,
                MenuItem::Separator => "-",
            })
            .collect()
    }

    fn paste_only() -> Vec<MenuItem> {
        vec![MenuItem::Item("cm_paste_from_clipboard", "Paste".into())]
    }

    #[test]
    fn context_menu_items_all_in_order_empty_space_and_up_only_paste() {
        assert_eq!(
            ids(&context_menu_items(Some(false), 1, &[], true, false)),
            [
                "open",
                "cm_view",
                "open_with",
                "quick_look",
                "show_in_finder",
                "-",
                "cm_copy_names_to_clip",
                "cm_copy_full_names_to_clip",
                "-",
                "cm_cut_to_clipboard",
                "cm_copy_to_clipboard",
                "cm_paste_from_clipboard",
                "-",
                "cm_packfiles",
                "cm_delete",
                "cm_rename",
                "-",
                "cm_chmod",
            ]
        );
        match &context_menu_items(Some(false), 3, &[], true, false)[7] {
            MenuItem::Item(_, label) => assert_eq!(label, "Copy paths"),
            _ => panic!("not an item"),
        }
        assert_eq!(context_menu_items(None, 0, &[], true, false), paste_only());
        assert_eq!(
            context_menu_items(Some(true), 0, &[], true, false),
            paste_only()
        );
        assert_eq!(
            ids(&context_menu_items(Some(false), 1, &[], true, true))[6..10],
            [
                "cm_copy_names_to_clip",
                "cm_copy_full_names_to_clip",
                "cm_copy_share_links",
                "-"
            ]
        );
        assert_eq!(
            context_menu_items(None, 0, &["cm_paste_from_clipboard"], true, false),
            []
        );
    }

    #[test]
    fn context_menu_items_switched_off_items_and_their_lines_go_server_items_lose_the_local_ones() {
        let off = [
            "cm_copy_names_to_clip",
            "cm_copy_full_names_to_clip",
            "cm_chmod",
            "cm_view",
            "open_with",
            "quick_look",
            "show_in_finder",
        ];
        assert_eq!(
            ids(&context_menu_items(Some(false), 1, &off, true, false)),
            [
                "open",
                "-",
                "cm_cut_to_clipboard",
                "cm_copy_to_clipboard",
                "cm_paste_from_clipboard",
                "-",
                "cm_packfiles",
                "cm_delete",
                "cm_rename"
            ]
        );
        assert_eq!(
            ids(&context_menu_items(Some(false), 1, &[], false, false))[..5],
            ["open", "cm_view", "open_with", "quick_look", "-"]
        );
    }
}
