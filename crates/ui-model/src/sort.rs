//! Ported from `ui/lib.mjs`: panel sorting as in TC's Show menu.

use std::cmp::Ordering;
use std::collections::HashMap;

use fxfm_core::listing::Entry;

use crate::text::fold;

/// Panel sort modes as in TC's Show menu, in header order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Name,
    Ext,
    Size,
    Date,
    /// The listing's own order.
    None,
}

/// Panel sort modes in header order.
pub const PANEL_SORTS: [SortBy; 5] = [
    SortBy::Name,
    SortBy::Ext,
    SortBy::Size,
    SortBy::Date,
    SortBy::None,
];

impl SortBy {
    /// The id kept in the layout ("name", "ext", "size", "date", "none").
    pub fn id(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Ext => "ext",
            SortBy::Size => "size",
            SortBy::Date => "date",
            SortBy::None => "none",
        }
    }

    /// The first direction of each mode, as in TC: names A→Z, newest and largest first.
    fn first_desc(self) -> bool {
        matches!(self, SortBy::Size | SortBy::Date)
    }
}

/// A panel's sort: the mode and its direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelSort {
    pub by: SortBy,
    pub desc: bool,
}

/// Name A→Z.
impl Default for PanelSort {
    fn default() -> PanelSort {
        PanelSort {
            by: SortBy::Name,
            desc: false,
        }
    }
}

/// A saved panel sort (JSON `{by, desc}`), or name A→Z for junk.
pub fn panel_sort(saved: Option<&serde_json::Value>) -> PanelSort {
    saved
        .and_then(|s| {
            let by = s.get("by")?.as_str()?;
            let by = *PANEL_SORTS.iter().find(|m| m.id() == by)?;
            Some(PanelSort {
                by,
                desc: s.get("desc").and_then(|d| d.as_bool()) == Some(true),
            })
        })
        .unwrap_or_default()
}

/// Choosing `by` (Ctrl+F3…F7, a header click): the same mode again turns the order round.
pub fn next_panel_sort(sort: PanelSort, by: SortBy) -> PanelSort {
    if sort.by == by && by != SortBy::None {
        return PanelSort {
            by,
            desc: !sort.desc,
        };
    }
    PanelSort {
        by,
        desc: by.first_desc(),
    }
}

/// Extension for sorting: after the last dot; none for "name" and ".dotfile".
pub fn sort_ext(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

/// String order by UTF-16 code units, as JS `<` compares.
fn cmp_str(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Panel entries in `sort` order: folders first (also reversed, also unsorted), then by the
/// mode, ties by name A→Z (in either direction). Names compare in NFC and lower case by code
/// point (no locale). Folder sizes count only once computed (`dir_sizes`, Space); unknown ones
/// go last when largest is first. `SortBy::None` keeps the listing's own order (the file
/// system's, for a local folder).
pub fn sort_panel_entries(
    entries: &[Entry],
    sort: PanelSort,
    dir_sizes: &HashMap<String, u64>,
) -> Vec<Entry> {
    if sort.by == SortBy::None {
        let own: Vec<&Entry> = if sort.desc {
            entries.iter().rev().collect()
        } else {
            entries.iter().collect()
        };
        return own
            .iter()
            .filter(|e| e.is_dir)
            .chain(own.iter().filter(|e| !e.is_dir))
            .map(|e| (*e).clone())
            .collect();
    }
    let dir = if sort.desc { -1i64 } else { 1 };
    // Keys computed once per entry: normalizing in the comparator is slow for 100k names.
    struct Keyed<'a> {
        e: &'a Entry,
        i: usize,
        name: String,
        ext: String,
        size: i64,
    }
    let mut keyed: Vec<Keyed> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| Keyed {
            e,
            i,
            name: fold(&e.name),
            ext: if sort.by == SortBy::Ext {
                fold(sort_ext(&e.name))
            } else {
                String::new()
            },
            size: if e.is_dir {
                dir_sizes.get(&e.name).map_or(-1, |&s| s as i64)
            } else {
                e.size as i64
            },
        })
        .collect();
    let by_name = |a: &Keyed, b: &Keyed| {
        cmp_str(&a.name, &b.name).then_with(|| cmp_str(&a.e.name, &b.e.name))
    };
    let key = |a: &Keyed, b: &Keyed| -> i64 {
        match sort.by {
            SortBy::Name => by_name(a, b) as i64,
            SortBy::Ext => cmp_str(&a.ext, &b.ext) as i64,
            SortBy::Size => (a.size - b.size).signum(),
            _ => (a.e.mtime - b.e.mtime).signum(),
        }
    };
    keyed.sort_by(|a, b| {
        if a.e.is_dir != b.e.is_dir {
            return if a.e.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        (dir * key(a, b))
            .cmp(&0)
            .then_with(|| by_name(a, b))
            .then(a.i.cmp(&b.i))
    });
    keyed.into_iter().map(|k| k.e.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(name: &str, size: u64, mtime: i64) -> Entry {
        Entry {
            name: name.into(),
            is_dir: false,
            is_symlink: false,
            size,
            mtime,
            mode: 0,
            hidden: false,
        }
    }
    fn d(name: &str, mtime: i64) -> Entry {
        Entry {
            is_dir: true,
            ..f(name, 0, mtime)
        }
    }

    #[test]
    fn panel_sorts_tc_modes_folders_first_first_direction_and_reversing() {
        let list = vec![
            f("b.txt", 30, 3),
            d("Zed", 9),
            f("a.zip", 10, 5),
            f(".rc", 20, 1),
            d("alpha", 1),
            f("C.txt", 20, 4),
        ];
        let names = |by, desc, sizes: &HashMap<String, u64>| {
            sort_panel_entries(&list, PanelSort { by, desc }, sizes)
                .into_iter()
                .map(|e| e.name)
                .collect::<Vec<_>>()
        };
        let none = HashMap::new();
        use SortBy::*;
        assert_eq!(
            names(Name, false, &none),
            ["alpha", "Zed", ".rc", "a.zip", "b.txt", "C.txt"]
        );
        assert_eq!(
            names(Name, true, &none),
            ["Zed", "alpha", "C.txt", "b.txt", "a.zip", ".rc"]
        );
        assert_eq!(
            names(Ext, false, &none),
            ["alpha", "Zed", ".rc", "b.txt", "C.txt", "a.zip"]
        );
        assert_eq!(
            names(Size, true, &none),
            ["alpha", "Zed", "b.txt", ".rc", "C.txt", "a.zip"]
        );
        let sizes = HashMap::from([("Zed".to_string(), 5u64)]);
        assert_eq!(
            names(Size, true, &sizes),
            ["Zed", "alpha", "b.txt", ".rc", "C.txt", "a.zip"]
        );
        assert_eq!(
            names(Date, true, &none),
            ["Zed", "alpha", "a.zip", "C.txt", "b.txt", ".rc"]
        );
        assert_eq!(
            names(None, false, &none),
            ["Zed", "alpha", "b.txt", "a.zip", ".rc", "C.txt"]
        );
        assert_eq!(
            names(None, true, &none),
            ["alpha", "Zed", "C.txt", ".rc", "a.zip", "b.txt"]
        );
        let ps = |by, desc| PanelSort { by, desc };
        assert_eq!(next_panel_sort(ps(Name, false), Date), ps(Date, true));
        assert_eq!(next_panel_sort(ps(Date, true), Date), ps(Date, false));
        assert_eq!(next_panel_sort(ps(Date, true), Size), ps(Size, true));
        assert_eq!(next_panel_sort(ps(Size, true), Name), ps(Name, false));
        assert_eq!(panel_sort(Option::None), ps(Name, false));
        assert_eq!(panel_sort(Some(&json!({"by": "bogus"}))), ps(Name, false));
        assert_eq!(
            panel_sort(Some(&json!({"by": "ext", "desc": true}))),
            ps(Ext, true)
        );
        assert_eq!(sort_ext("archive.tar.gz"), "gz");
        assert_eq!(sort_ext(".bashrc"), "");
        assert_eq!(sort_ext("README"), "");
    }
}
