//! Ported from `ui/lib.mjs`: names and paths of file operations (copy, paste, rename
//! suggestions, F5/F6 targets, which entries an operation works on, Num+/Num− masks).

use crate::listing::{match_mask, PanelEntry};
use crate::location::{join_location, last_component, parent_location};
use std::collections::HashSet;

/// Where the name's extension starts (byte index): the ".tar." of "x.tar.gz", else the last
/// dot. A leading dot (".bashrc") is not an extension. `None` when none.
fn extension_start(name: &str) -> Option<usize> {
    // ASCII lower case keeps the byte indexes of `name`.
    if let Some(tar) = name.to_ascii_lowercase().rfind(".tar.") {
        if tar > 0 {
            return Some(tar);
        }
    }
    name.rfind('.').filter(|&dot| dot > 0)
}

fn split_extension(name: &str, at: Option<usize>) -> (&str, &str) {
    match at {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    }
}

/// Finder's name for a copy pasted into its own folder: "a copy.txt", then "a copy 2.txt"…;
/// a folder keeps any dots ("v1.2 copy"). `taken`: the names already there.
pub fn copy_name(name: &str, taken: &HashSet<String>, is_dir: bool) -> String {
    let at = if is_dir { None } else { extension_start(name) };
    let (base, ext) = split_extension(name, at);
    let mut n = 1u32;
    loop {
        let num = if n > 1 {
            format!(" {n}")
        } else {
            String::new()
        };
        let candidate = format!("{base} copy{num}{ext}");
        if !taken.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Status text when a Cut is pasted into the folder it came from.
pub const ALREADY_HERE: &str = "The items are already in this folder";

/// First free "name (n).ext" (n ≥ 2) not in `existing`.
pub fn suggest_rename(name: &str, existing: &HashSet<String>) -> String {
    let (base, ext) = split_extension(name, extension_start(name));
    let mut n = 2u32;
    loop {
        let candidate = format!("{base} ({n}){ext}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Selection in the conflict dialog's suggested new name: the name without its extension; the
/// whole name for folders. Byte offsets, `start` is always 0.
pub fn rename_selection(name: &str, is_dir: bool) -> (usize, usize) {
    let at = if is_dir { None } else { extension_start(name) };
    (0, at.unwrap_or(name.len()))
}

/// An entry's own file name: a search result's `name` is its shown path, its `path` the real one.
fn file_name(entry: &PanelEntry) -> String {
    match entry.path.as_deref() {
        Some(p) if !p.is_empty() => last_component(p),
        _ => entry.entry.name.clone(),
    }
}

/// F5/F6 target: the other panel's folder with a trailing "/", plus the name of a single file.
pub fn copy_target_default(other_loc: &str, sources: &[PanelEntry]) -> String {
    let dir = if other_loc.ends_with('/') {
        other_loc.to_string()
    } else {
        format!("{other_loc}/")
    };
    match sources {
        [one] if !one.entry.is_dir => dir + &file_name(one),
        _ => dir,
    }
}

/// Entries an operation works on: the marked ones, else the one under the cursor; never "[..]".
pub fn operation_sources<'a>(
    entries: &'a [PanelEntry],
    marked: &HashSet<String>,
    cursor: usize,
) -> Vec<&'a PanelEntry> {
    let real = || entries.iter().filter(|e| !e.up);
    if real().any(|e| marked.contains(&e.entry.name)) {
        return real().filter(|e| marked.contains(&e.entry.name)).collect();
    }
    match entries.get(cursor) {
        Some(e) if !e.up => vec![e],
        _ => vec![],
    }
}

/// Num+/Num− mask test: patterns ending in "/" select folders (matched without the slash), all
/// other patterns select files.
pub fn mask_selects(entry: &PanelEntry, mask: &str) -> bool {
    mask.split(|c: char| c == ';' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .any(|p| {
            let dir_pattern = p.ends_with('/');
            if dir_pattern != entry.entry.is_dir {
                return false;
            }
            let pattern = if dir_pattern {
                p.trim_end_matches('/')
            } else {
                p
            };
            !pattern.is_empty() && match_mask(&file_name(entry), pattern)
        })
}

/// Folder and full source paths of an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationPaths {
    pub cwd: String,
    pub paths: Vec<String>,
}

/// Folder and full source paths of an operation, taken before any dialog is awaited.
pub fn operation_paths(location: &str, sources: &[&PanelEntry]) -> OperationPaths {
    let path_of = |e: &PanelEntry| e.path.clone().filter(|p| !p.is_empty());
    if !sources.is_empty() && sources.iter().all(|e| path_of(e).is_some()) {
        // A results list: entries carry full paths; cwd is the folder of the first one.
        let first = path_of(sources[0]).unwrap_or_default();
        return OperationPaths {
            cwd: parent_location(&first).unwrap_or_else(|| location.to_string()),
            paths: sources.iter().filter_map(|e| path_of(e)).collect(),
        };
    }
    OperationPaths {
        cwd: location.to_string(),
        paths: sources
            .iter()
            .map(|e| {
                e.path
                    .clone()
                    .unwrap_or_else(|| join_location(location, &e.entry.name))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::listing::Entry;

    fn pe(name: &str, is_dir: bool) -> PanelEntry {
        PanelEntry::new(Entry {
            name: name.into(),
            is_dir,
            is_symlink: false,
            size: 0,
            mtime: 0,
            mode: 0,
            hidden: false,
        })
    }
    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn copy_name_adds_copy_before_the_extension() {
        let none = set(&[]);
        assert_eq!(copy_name("a.txt", &none, false), "a copy.txt");
        assert_eq!(
            copy_name("a.txt", &set(&["a copy.txt"]), false),
            "a copy 2.txt"
        );
        assert_eq!(
            copy_name("a.txt", &set(&["a copy.txt", "a copy 2.txt"]), false),
            "a copy 3.txt"
        );
        assert_eq!(copy_name("x.tar.gz", &none, false), "x copy.tar.gz");
        assert_eq!(copy_name("README", &none, false), "README copy");
        assert_eq!(copy_name("v1.2", &none, true), "v1.2 copy");
        assert_eq!(copy_name(".bashrc", &none, false), ".bashrc copy");
    }

    #[test]
    fn suggest_rename_adds_the_first_free_n_before_the_extension() {
        assert_eq!(suggest_rename("a.txt", &set(&["a.txt"])), "a (2).txt");
        assert_eq!(
            suggest_rename("a.txt", &set(&["a.txt", "a (2).txt"])),
            "a (3).txt"
        );
        assert_eq!(suggest_rename("README", &set(&["README"])), "README (2)");
        assert_eq!(suggest_rename(".bashrc", &set(&[".bashrc"])), ".bashrc (2)");
        assert_eq!(
            suggest_rename("x.tar.gz", &set(&["x.tar.gz"])),
            "x (2).tar.gz"
        );
    }

    #[test]
    fn rename_selection_selects_the_name_without_the_extension() {
        assert_eq!(rename_selection("archive.tar.gz", false), (0, 7));
        assert_eq!(rename_selection("my.backup.tar.bz2", false), (0, 9));
        assert_eq!(rename_selection("a.b.txt", false), (0, 3));
        assert_eq!(rename_selection("README", false), (0, 6));
        assert_eq!(rename_selection(".bashrc", false), (0, 7));
        assert_eq!(rename_selection("photos.2026", true), (0, 11));
    }

    #[test]
    fn copy_target_default_other_panel_folder_plus_the_name_of_a_single_file() {
        let f = pe("a.txt", false);
        let d = pe("dir", true);
        assert_eq!(
            copy_target_default("/x", std::slice::from_ref(&f)),
            "/x/a.txt"
        );
        assert_eq!(copy_target_default("/x", &[f.clone(), d.clone()]), "/x/");
        assert_eq!(copy_target_default("/x", std::slice::from_ref(&d)), "/x/");
        assert_eq!(copy_target_default("/", std::slice::from_ref(&f)), "/a.txt");
        assert_eq!(copy_target_default("/", &[f, d]), "/");
        // a search result is named by its real path
        let mut r = pe("sub/found.txt", false);
        r.path = Some("/a/sub/found.txt".into());
        assert_eq!(copy_target_default("/x", &[r]), "/x/found.txt");
    }

    #[test]
    fn operation_sources_marked_entries_else_the_cursor_entry_never_up() {
        let up = PanelEntry::up_row();
        let a = pe("a", false);
        let b = pe("b", true);
        let entries = vec![up, a.clone(), b.clone()];
        assert_eq!(
            operation_sources(&entries, &set(&["b", "a"]), 0),
            vec![&a, &b]
        );
        assert_eq!(operation_sources(&entries, &set(&[]), 2), vec![&b]);
        assert!(operation_sources(&entries, &set(&[]), 0).is_empty());
        assert_eq!(operation_sources(&entries, &set(&[".."]), 1), vec![&a]);
        assert!(operation_sources(&[], &set(&[]), 0).is_empty());
    }

    #[test]
    fn mask_selects_files_by_default_folders_only_with_a_trailing_slash() {
        let f = pe("a.txt", false);
        let d = pe("src", true);
        assert!(mask_selects(&f, "*.*"));
        assert!(!mask_selects(&d, "*.*"));
        assert!(mask_selects(&d, "*/"));
        assert!(!mask_selects(&f, "*/"));
        assert!(mask_selects(&d, "*.txt;s*/"));
        assert!(mask_selects(&f, "*.txt;s*/"));
        assert!(!mask_selects(&pe("doc", true), "*.txt s*/"));
    }

    #[test]
    fn operation_paths_snapshots_the_folder_and_full_paths() {
        let s = [pe("a", false), pe("b c", false)];
        let all: Vec<&PanelEntry> = s.iter().collect();
        assert_eq!(
            operation_paths("/x", &all),
            OperationPaths {
                cwd: "/x".into(),
                paths: vec!["/x/a".into(), "/x/b c".into()]
            }
        );
        assert_eq!(
            operation_paths("/", &all[..1]),
            OperationPaths {
                cwd: "/".into(),
                paths: vec!["/a".into()]
            }
        );
        // a results list: full paths, cwd is the first one's folder
        let mut r = pe("x/y", false);
        r.path = Some("/p/q/y".into());
        assert_eq!(
            operation_paths("search:results", &[&r]),
            OperationPaths {
                cwd: "/p/q".into(),
                paths: vec!["/p/q/y".into()]
            }
        );
    }
}
