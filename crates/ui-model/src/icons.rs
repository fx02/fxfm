//! Ported from `ui/lib.mjs`: which icon a panel row gets.

use crate::location::{archive_of, is_search_location, join_location, parse_remote};

/// A plain local folder: not on a server, not inside an archive (by name, like `archive_of`), not search results.
pub fn is_local_folder(location: &str) -> bool {
    parse_remote(location).is_none()
        && archive_of(location).is_none()
        && !is_search_location(location)
}

/// Folder icons of macOS (`CoreTypes.bundle`, read from the Mac at run time) offered in
/// Options -> View -> Folder icon: (icon name, label). The Sidebar ones are one-color glyphs drawn
/// in the panel's font color.
pub const FOLDER_ICONS: [(&str, &str); 13] = [
    ("GenericFolderIcon", "Folder (Finder)"),
    ("OpenFolderIcon", "Open folder"),
    ("SmartFolderIcon", "Smart folder"),
    ("BurnableFolderIcon", "Burn folder"),
    ("GroupFolder", "Group folder"),
    ("SystemFolderIcon", "System folder"),
    ("LibraryFolderIcon", "Library folder"),
    ("DeveloperFolderIcon", "Developer folder"),
    ("UsersFolderIcon", "Users folder"),
    ("PublicFolderIcon", "Public folder"),
    ("UtilitiesFolder", "Utilities folder"),
    ("SidebarGenericFolder", "Sidebar folder (one color)"),
    ("SidebarSmartFolder", "Sidebar smart folder (one color)"),
];

/// Finder's own icons of the special folders: (path below home or absolute, full icon, sidebar glyph).
const SPECIAL_FOLDERS: [(&str, &str, &str); 15] = [
    ("Desktop", "DesktopFolderIcon", "SidebarDesktopFolder"),
    ("Documents", "DocumentsFolderIcon", "SidebarDocumentsFolder"),
    ("Downloads", "DownloadsFolder", "SidebarDownloadsFolder"),
    ("Movies", "MovieFolderIcon", "SidebarMoviesFolder"),
    ("Music", "MusicFolderIcon", "SidebarMusicFolder"),
    ("Pictures", "PicturesFolderIcon", "SidebarPicturesFolder"),
    ("Public", "PublicFolderIcon", "SidebarGenericFolder"),
    ("Library", "LibraryFolderIcon", "SidebarGenericFolder"),
    (
        "Applications",
        "ApplicationsFolderIcon",
        "SidebarApplicationsFolder",
    ),
    ("Sites", "SitesFolderIcon", "SidebarGenericFolder"),
    (
        "/Applications",
        "ApplicationsFolderIcon",
        "SidebarApplicationsFolder",
    ),
    (
        "/Applications/Utilities",
        "UtilitiesFolder",
        "SidebarUtilitiesFolder",
    ),
    ("/Library", "LibraryFolderIcon", "SidebarGenericFolder"),
    ("/System", "SystemFolderIcon", "SidebarGenericFolder"),
    ("/Users", "UsersFolderIcon", "SidebarGenericFolder"),
];

/// The system icon of special folder `path` (home's Desktop, /Applications, the home itself...),
/// or None. `home` empty = unknown.
pub fn special_folder_icon(path: &str, home: &str, sidebar: bool) -> Option<&'static str> {
    if !home.is_empty() && path == home {
        return Some(if sidebar {
            "SidebarHomeFolder"
        } else {
            "HomeFolderIcon"
        });
    }
    for (p, full, glyph) in SPECIAL_FOLDERS {
        let at = if p.starts_with('/') {
            Some(p.to_string())
        } else if home.is_empty() {
            None
        } else {
            Some(format!("{home}/{p}"))
        };
        if at.as_deref() == Some(path) {
            return Some(if sidebar { glyph } else { full });
        }
    }
    None
}

/// Row icon styles for Options -> View: macOS's own icons (default) or emoji.
pub const ICON_STYLES: [(&str, &str); 4] = [
    (
        "finder",
        if cfg!(target_os = "linux") {
            "System icons"
        } else {
            "Finder (macOS icons)"
        },
    ),
    ("classic", "Classic (yellow folders)"),
    ("outline", "Outline (line icons)"),
    ("emoji", "Emoji"),
];

/// The icon style of the settings' `icons` value; unknown values give "finder".
pub fn icon_style(icons: Option<&str>) -> &'static str {
    ICON_STYLES
        .iter()
        .find(|(id, _)| Some(*id) == icons)
        .map_or("finder", |(id, _)| id)
}

/// A panel row, as far as its icon goes.
#[derive(Debug, Clone, PartialEq)]
pub struct IconEntry {
    pub name: String,
    pub is_dir: bool,
    /// The ".." row.
    pub up: bool,
}

/// Options of [`icon_key`]: the home folder and the chosen Options -> View folder icon (both
/// empty when unknown / not set).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IconOptions {
    pub home: String,
    pub folder_icon: String,
}

/// The `file_icons` key for a row in the folder `location`, or None for "..": an application
/// (or other bundle) in a local folder uses its own icon, other folders the folder icon, files
/// the icon of their extension.
pub fn icon_key(entry: &IconEntry, location: &str, o: &IconOptions) -> Option<String> {
    if entry.up {
        return None;
    }
    if entry.is_dir {
        let lower = entry.name.to_lowercase();
        let is_bundle = [".app", ".prefpane", ".bundle", ".framework"]
            .iter()
            .any(|s| lower.ends_with(s));
        let local = is_local_folder(location);
        if is_bundle && local {
            return Some(format!("path:{}", join_location(location, &entry.name)));
        }
        let sidebar = o.folder_icon.starts_with("Sidebar");
        if local {
            if let Some(special) =
                special_folder_icon(&join_location(location, &entry.name), &o.home, sidebar)
            {
                return Some(format!("sys:{special}"));
            }
        }
        let chosen = FOLDER_ICONS.iter().any(|(id, _)| *id == o.folder_icon)
            && o.folder_icon != "GenericFolderIcon";
        return Some(if chosen {
            format!("sys:{}", o.folder_icon)
        } else {
            "dir".into()
        });
    }
    match entry.name.rfind('.') {
        Some(dot) if dot > 0 && dot < entry.name.len() - 1 => {
            Some(format!("ext:{}", entry.name[dot + 1..].to_lowercase()))
        }
        _ => Some("file".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, is_dir: bool) -> IconEntry {
        IconEntry {
            name: name.into(),
            is_dir,
            up: false,
        }
    }
    fn key(entry: &IconEntry, loc: &str, o: &IconOptions) -> Option<String> {
        icon_key(entry, loc, o)
    }

    #[test]
    fn icon_key_folders_bundles_extensions() {
        let o = IconOptions::default();
        let up = IconEntry {
            name: "..".into(),
            is_dir: true,
            up: true,
        };
        assert_eq!(key(&up, "/x", &o), None);
        assert_eq!(
            key(&e("Docs", true), "/Users/u", &o).as_deref(),
            Some("dir")
        );
        assert_eq!(
            key(&e("Safari.app", true), "/Applications", &o).as_deref(),
            Some("path:/Applications/Safari.app")
        );
        assert_eq!(
            key(&e("X.app", true), "sftp://web/opt", &o).as_deref(),
            Some("dir")
        );
        assert_eq!(
            key(&e("A.PDF", false), "/x", &o).as_deref(),
            Some("ext:pdf")
        );
        assert_eq!(key(&e(".bashrc", false), "/x", &o).as_deref(), Some("file"));
        assert_eq!(key(&e("trail.", false), "/x", &o).as_deref(), Some("file"));
        assert_eq!(icon_style(Some("emoji")), "emoji");
        assert_eq!(icon_style(None), "finder");
    }

    #[test]
    fn icon_style_the_four_styles() {
        for id in ["finder", "classic", "outline", "emoji"] {
            assert_eq!(icon_style(Some(id)), id);
        }
        assert_eq!(icon_style(Some("nope")), "finder");
        assert_eq!(icon_style(None), "finder");
    }

    #[test]
    fn icon_key_special_folders_and_chosen_icon() {
        let o = IconOptions {
            home: "/Users/u".into(),
            folder_icon: String::new(),
        };
        let with = |f: &str| IconOptions {
            folder_icon: f.into(),
            ..o.clone()
        };
        let k = |name: &str, loc: &str, o: &IconOptions| key(&e(name, true), loc, o).unwrap();
        assert_eq!(k("Desktop", "/Users/u", &o), "sys:DesktopFolderIcon");
        assert_eq!(k("u", "/Users", &o), "sys:HomeFolderIcon");
        assert_eq!(k("Applications", "/", &o), "sys:ApplicationsFolderIcon");
        assert_eq!(k("Desktop", "/tmp", &o), "dir");
        assert_eq!(
            k("Docs", "/x", &with("SmartFolderIcon")),
            "sys:SmartFolderIcon"
        );
        assert_eq!(k("Docs", "/x", &with("GenericFolderIcon")), "dir");
        assert_eq!(k("Docs", "/x", &with("../../evil")), "dir");
        let side = with("SidebarGenericFolder");
        assert_eq!(
            k("Downloads", "/Users/u", &side),
            "sys:SidebarDownloadsFolder"
        );
        assert_eq!(k("Desktop", "sftp://s/Users/u", &o), "dir");
    }

    #[test]
    fn is_local_folder_cases() {
        assert!(is_local_folder("/b"));
        assert!(!is_local_folder("/b/x.tar"));
        assert!(!is_local_folder("ftp://h/"));
        assert!(!is_local_folder(crate::location::SEARCH_LOCATION));
    }
}
