//! The menu bar's contents from the command registry, shared by both shells: one menu per
//! `CommandDef::menu`, each item titled with its first bound key (`Copy<TAB>F5`), shown with
//! the physical Mac keys of the Alt/Ctrl mapping (`⌥F5`).
//!
//! Command items get no native accelerator: the menu would take the key before the window.

use fxfm_core::config::Modifiers;
use fxfm_core::keymap::{KeyCombo, Keymap, COMMANDS};

/// Menus after the app and Edit menus, in menu-bar order.
pub const MENUS: &[&str] = &[
    "Files",
    "Mark",
    "Commands",
    "Net",
    "Show",
    "Configuration",
    "Help",
];

/// `title<TAB>first key`, or just the title when the command has no key.
pub fn menu_title_with_key<S: AsRef<str>>(title: &str, keys: &[S]) -> String {
    match keys.first() {
        Some(k) => format!("{title}\t{}", k.as_ref()),
        None => title.to_string(),
    }
}

/// Labels of the keys bound to `cmd` (physical keys under `mods`), its still-bound defaults
/// first (in registry order).
pub fn display_keys(
    keymap: &Keymap,
    cmd: &str,
    defaults: &[&str],
    mods: &Modifiers,
) -> Vec<String> {
    let mut bound = keymap.combos_for(cmd);
    let canonical: Vec<KeyCombo> = defaults.iter().filter_map(|d| d.parse().ok()).collect();
    bound.sort_by_key(|k| canonical.iter().position(|d| d == k).unwrap_or(usize::MAX));
    bound.iter().map(|c| c.label(mods)).collect()
}

/// One item of the menu bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BarItem {
    pub id: &'static str,
    /// The title with the key after a tab.
    pub title: String,
    pub enabled: bool,
}

/// The menus after the app menu, in bar order: (title, items). An empty menu has none.
pub fn menu_bar(keymap: &Keymap, mods: &Modifiers) -> Vec<(&'static str, Vec<BarItem>)> {
    MENUS
        .iter()
        .map(|name| {
            let items = COMMANDS
                .iter()
                .filter(|c| c.menu == *name)
                .map(|c| BarItem {
                    id: c.id,
                    title: menu_title_with_key(
                        c.title,
                        &display_keys(keymap, c.id, c.defaults, mods),
                    ),
                    enabled: c.available,
                })
                .collect();
            (*name, items)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_carries_key() {
        assert_eq!(menu_title_with_key("Copy", &["F5"]), "Copy\tF5");
        assert_eq!(menu_title_with_key::<&str>("Options…", &[]), "Options…");
    }

    #[test]
    fn display_keys_prefer_defaults() {
        let def = Modifiers::default();
        let k = Keymap::defaults();
        assert_eq!(
            display_keys(&k, "cm_delete", &["F8", "Delete"], &def),
            ["F8", "Delete"]
        );
        let mut k = Keymap::defaults();
        k.unbind(&"F5".parse().unwrap());
        k.bind(&"Ctrl+K".parse().unwrap(), "cm_copy");
        let ctrl_k = if cfg!(target_os = "macos") {
            "⌃K"
        } else {
            "Ctrl+K"
        };
        assert_eq!(display_keys(&k, "cm_copy", &["F5"], &def), [ctrl_k]);
    }

    #[test]
    fn display_keys_show_the_physical_keys() {
        use fxfm_core::config::MacKey;
        let k = Keymap::defaults();
        let def = Modifiers::default();
        let mac = cfg!(target_os = "macos");
        let alt_f5 = if mac { "⌥F5" } else { "Alt+F5" };
        let cmd_f5 = if mac { "⌘F5" } else { "Super+F5" };
        assert_eq!(
            display_keys(&k, "cm_packfiles", &["Alt+F5"], &def),
            [alt_f5]
        );
        let cmd = Modifiers {
            alt: MacKey::Command,
            ctrl: MacKey::Control,
        };
        assert_eq!(
            display_keys(&k, "cm_packfiles", &["Alt+F5"], &cmd),
            [cmd_f5]
        );
        assert_eq!(
            menu_title_with_key(
                "Pack files…",
                &display_keys(&k, "cm_packfiles", &["Alt+F5"], &cmd)
            ),
            format!("Pack files…\t{cmd_f5}")
        );
    }

    #[test]
    fn every_command_menu_is_in_the_bar() {
        for c in COMMANDS {
            assert!(
                MENUS.contains(&c.menu),
                "{} in unknown menu {}",
                c.id,
                c.menu
            );
        }
    }

    #[test]
    fn menu_bar_has_every_menu_in_order() {
        let bar = menu_bar(&Keymap::defaults(), &Modifiers::default());
        let names: Vec<&str> = bar.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, MENUS);
        let files = &bar[0].1;
        assert!(files
            .iter()
            .any(|i| i.id == "cm_copy" && i.title == "Copy\tF5"));
    }
}
