//! Ported from `ui/lib.mjs`.
//! Drag and drop between panels and from/to other apps.

use crate::location::{join_location, parent_location};
use std::collections::HashSet;

/// Pixels the pointer must move with the button down before a drag starts.
pub const DRAG_THRESHOLD: f64 = 5.0;

/// A panel row as drag and drop sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DragEntry {
    pub name: String,
    pub is_dir: bool,
    /// The ".." row.
    pub up: bool,
}

/// A pointer position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// fxfm's own native drag: its paths, and whether they are file promises (archive and server
/// entries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnDrag {
    pub paths: Vec<String>,
    pub promised: bool,
}

/// Inputs of [`drop_target`].
#[derive(Debug, Clone)]
pub struct DropContext<'a> {
    pub panel_location: &'a str,
    /// The row under the pointer, if any.
    pub row_entry: Option<&'a DragEntry>,
    pub dragged_locations: &'a [String],
    /// None for drops from other apps.
    pub source_panel_location: Option<&'a str>,
}

/// Names a drag starting on `pressed_name` carries: all marks when it is marked, else just it;
/// never "..".
pub fn drag_selection(
    entries: &[DragEntry],
    marks: &HashSet<String>,
    pressed_name: Option<&str>,
) -> Vec<String> {
    let Some(pressed) = entries
        .iter()
        .find(|e| !e.up && Some(e.name.as_str()) == pressed_name)
    else {
        return Vec::new();
    };
    if !marks.contains(&pressed.name) {
        return vec![pressed.name.clone()];
    }
    entries
        .iter()
        .filter(|e| !e.up && marks.contains(&e.name))
        .map(|e| e.name.clone())
        .collect()
}

/// Folder location without trailing slashes ("sftp://h/" -> "sftp://h", "/" stays "/").
fn plain_location(loc: &str) -> String {
    if loc.len() > 1 {
        let t = loc.trim_end_matches('/');
        if t.is_empty() { "/" } else { t }.to_string()
    } else {
        loc.to_string()
    }
}

/// Where a drop goes: the folder row under the pointer (not ".."), else the panel's folder.
/// None ("do nothing") for the sources' own folder, a dragged entry itself, or a folder
/// inside a dragged folder.
pub fn drop_target(c: &DropContext) -> Option<String> {
    let target = match c.row_entry {
        Some(r) if r.is_dir && !r.up => join_location(c.panel_location, &r.name),
        _ => c.panel_location.to_string(),
    };
    let t = plain_location(&target);
    if let Some(src) = c.source_panel_location {
        if t == plain_location(src) {
            return None;
        }
    }
    let dragged: Vec<String> = c
        .dragged_locations
        .iter()
        .map(|d| plain_location(d))
        .collect();
    if dragged
        .iter()
        .any(|d| t == *d || t.starts_with(&format!("{d}/")))
    {
        return None;
    }
    if !dragged.is_empty()
        && dragged
            .iter()
            .all(|d| parent_location(d).is_some_and(|p| plain_location(&p) == t))
    {
        return None;
    }
    Some(target)
}

/// Folder all `paths` are in, or None when they differ (or there are none).
pub fn common_parent(paths: &[String]) -> Option<String> {
    let mut parents: Vec<Option<String>> = Vec::new();
    for p in paths {
        let parent = parent_location(p);
        if !parents.contains(&parent) {
            parents.push(parent);
        }
    }
    if parents.len() == 1 {
        parents.pop().flatten()
    } else {
        None
    }
}

/// True once the pointer moved more than [`DRAG_THRESHOLD`] px from the press.
pub fn drag_started(from: Point, to: Point) -> bool {
    (to.x - from.x).hypot(to.y - from.y) > DRAG_THRESHOLD
}

/// CSS pixel point of a Tauri drag-drop position. On macOS wry reports the position in points
/// from the webview's top-left (already CSS px) although the type says physical; `logical` =
/// false divides by the scale factor instead.
pub fn drag_drop_point(position: Point, scale: f64, logical: bool) -> Point {
    if logical || scale.is_nan() || scale <= 0.0 {
        return position;
    }
    Point {
        x: position.x / scale,
        y: position.y / scale,
    }
}

/// Same non-empty set of paths (order ignored).
pub fn same_paths(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let s: HashSet<&String> = a.iter().collect();
    b.iter().all(|p| s.contains(p))
}

/// The paths of fxfm's own native drag `drag` when a drop that carries `drop_paths` is that
/// drag, else None. File promises (archive and server entries) carry no paths, so a drop
/// without paths is the promised drag's.
pub fn own_drop_paths(drag: Option<&OwnDrag>, drop_paths: &[String]) -> Option<Vec<String>> {
    let drag = drag?;
    if drag.promised {
        return drop_paths.is_empty().then(|| drag.paths.clone());
    }
    same_paths(drop_paths, &drag.paths).then(|| drag.paths.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, is_dir: bool, up: bool) -> DragEntry {
        DragEntry {
            name: name.into(),
            is_dir,
            up,
        }
    }

    fn entries() -> Vec<DragEntry> {
        vec![
            e("..", true, true),
            e("docs", true, false),
            e("a.txt", false, false),
            e("b.txt", false, false),
        ]
    }

    fn set(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn sv(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn dt(
        panel: &str,
        row: Option<&DragEntry>,
        dragged: &[&str],
        src: Option<&str>,
    ) -> Option<String> {
        drop_target(&DropContext {
            panel_location: panel,
            row_entry: row,
            dragged_locations: &sv(dragged),
            source_panel_location: src,
        })
    }

    fn s(x: &str) -> Option<String> {
        Some(x.to_string())
    }

    #[test]
    fn drag_selection_a_marked_pressed_row_drags_all_marks_in_listing_order() {
        assert_eq!(
            drag_selection(&entries(), &set(&["b.txt", "docs"]), Some("b.txt")),
            sv(&["docs", "b.txt"])
        );
    }

    #[test]
    fn drag_selection_an_unmarked_pressed_row_drags_only_itself() {
        assert_eq!(
            drag_selection(&entries(), &set(&["b.txt"]), Some("a.txt")),
            sv(&["a.txt"])
        );
        assert_eq!(
            drag_selection(&entries(), &set(&[]), Some("docs")),
            sv(&["docs"])
        );
    }

    #[test]
    fn drag_selection_up_is_never_dragged() {
        assert!(drag_selection(&entries(), &set(&["a.txt"]), Some("..")).is_empty());
        assert!(drag_selection(&entries(), &set(&[]), None).is_empty());
        assert!(drag_selection(&entries(), &set(&[]), Some("missing")).is_empty());
        // A stale mark named ".." (never set by the panel) is still not dragged.
        assert_eq!(
            drag_selection(&entries(), &set(&["..", "a.txt"]), Some("a.txt")),
            sv(&["a.txt"])
        );
    }

    #[test]
    fn drop_target_the_other_panels_folder() {
        assert_eq!(dt("/b", None, &["/a/x"], Some("/a")), s("/b"));
    }

    #[test]
    fn drop_target_a_folder_row_under_the_pointer() {
        let sub = e("sub", true, false);
        assert_eq!(dt("/b", Some(&sub), &["/a/x"], Some("/a")), s("/b/sub"));
        let tmp = e("tmp", true, false);
        assert_eq!(dt("/", Some(&tmp), &["/a/x"], Some("/a")), s("/tmp"));
    }

    #[test]
    fn drop_target_a_file_row_or_up_targets_the_panels_folder() {
        for row in [
            e("f.txt", false, false),
            e("..", true, true),
            e("x.zip", false, false),
        ] {
            assert_eq!(dt("/b", Some(&row), &["/a/x"], Some("/a")), s("/b"));
        }
    }

    #[test]
    fn drop_target_same_folder_as_the_sources_does_nothing() {
        let d = ["/a/x", "/a/y"];
        assert_eq!(dt("/a", None, &d, Some("/a")), None);
        assert_eq!(dt("/a", None, &d, Some("/a/")), None);
        // From another app (no source panel): the dragged files' own folder.
        assert_eq!(dt("/a", None, &d, None), None);
        assert_eq!(dt("/a", Some(&e("..", true, true)), &d, Some("/a")), None);
        assert_eq!(dt("/", None, &["/x"], Some("/")), None);
    }

    #[test]
    fn drop_target_the_same_panels_folder_row_copies_into_that_folder() {
        assert_eq!(
            dt("/a", Some(&e("d", true, false)), &["/a/x"], Some("/a")),
            s("/a/d")
        );
    }

    #[test]
    fn drop_target_onto_a_dragged_entry_itself_does_nothing() {
        assert_eq!(
            dt(
                "/a",
                Some(&e("x", true, false)),
                &["/a/x", "/a/y"],
                Some("/a")
            ),
            None
        );
        // The other panel shows a dragged folder itself.
        assert_eq!(dt("/a/x/", None, &["/a/x"], Some("/a")), None);
    }

    #[test]
    fn drop_target_into_a_folder_inside_a_dragged_folder_does_nothing() {
        let d = ["/a/x"];
        assert_eq!(dt("/a/x/sub", None, &d, Some("/a")), None);
        assert_eq!(
            dt("/a/x", Some(&e("sub", true, false)), &d, Some("/a")),
            None
        );
        // A sibling with the same prefix is not inside.
        assert_eq!(dt("/a/xy", None, &d, Some("/a")), s("/a/xy"));
    }

    #[test]
    fn drop_target_archive_and_server_locations() {
        assert_eq!(
            dt("sftp://u@h/home", None, &["/a/x"], Some("/a")),
            s("sftp://u@h/home")
        );
        assert_eq!(
            dt("/b", None, &["/z/p.zip/in/f"], Some("/z/p.zip/in")),
            s("/b")
        );
        assert_eq!(
            dt("sftp://u@h/", None, &["sftp://u@h/f"], Some("sftp://u@h/")),
            None
        );
    }

    #[test]
    fn common_parent_the_dragged_files_shared_folder_else_none() {
        assert_eq!(common_parent(&sv(&["/a/x", "/a/y/"])), s("/a"));
        assert_eq!(common_parent(&sv(&["/x"])), s("/"));
        assert_eq!(common_parent(&sv(&["/a/x", "/b/y"])), None);
        assert_eq!(common_parent(&[]), None);
    }

    #[test]
    fn drag_started_more_than_5_px_from_the_press() {
        let p = |x, y| Point { x, y };
        assert!(!drag_started(p(10.0, 10.0), p(15.0, 10.0)));
        assert!(!drag_started(p(10.0, 10.0), p(13.0, 14.0)));
        assert!(drag_started(p(10.0, 10.0), p(16.0, 10.0)));
        assert!(drag_started(p(10.0, 10.0), p(14.0, 14.0)));
    }

    #[test]
    fn drag_drop_point_macos_reports_points_labelled_physical() {
        let p = |x, y| Point { x, y };
        assert_eq!(drag_drop_point(p(300.0, 120.0), 2.0, true), p(300.0, 120.0));
        assert_eq!(
            drag_drop_point(p(600.0, 240.0), 2.0, false),
            p(300.0, 120.0)
        );
        assert_eq!(
            drag_drop_point(p(600.0, 240.0), 0.0, false),
            p(600.0, 240.0)
        );
    }

    #[test]
    fn same_paths_order_insensitive_set_equality() {
        assert!(same_paths(&sv(&["/a", "/b"]), &sv(&["/b", "/a"])));
        assert!(!same_paths(&sv(&["/a"]), &sv(&["/a", "/b"])));
        assert!(!same_paths(&[], &[]));
    }

    #[test]
    fn own_drop_paths_local_by_paths_promised_by_carrying_none() {
        let local = OwnDrag {
            paths: sv(&["/a", "/b"]),
            promised: false,
        };
        assert_eq!(
            own_drop_paths(Some(&local), &sv(&["/b", "/a"])),
            Some(sv(&["/a", "/b"]))
        );
        assert_eq!(own_drop_paths(Some(&local), &sv(&["/a"])), None);
        assert_eq!(own_drop_paths(Some(&local), &[]), None);
        let promised = OwnDrag {
            paths: sv(&["sftp://h/x", "sftp://h/y"]),
            promised: true,
        };
        assert_eq!(
            own_drop_paths(Some(&promised), &[]),
            Some(promised.paths.clone())
        );
        assert_eq!(own_drop_paths(Some(&promised), &sv(&["/Users/me/x"])), None);
        assert_eq!(own_drop_paths(None, &[]), None);
    }
}
