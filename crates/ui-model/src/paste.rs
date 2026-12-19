//! Ported from `ui/lib.mjs`: what Paste does.

use crate::location::parent_location;

/// Status text when Paste finds neither fxfm's own Copy/Cut nor files copied in Finder.
pub const NOTHING_TO_PASTE: &str = "Nothing to paste";
/// Paste into a search results list is refused: it is no folder.
pub const PASTE_NEEDS_FOLDER: &str = "Paste needs a folder, not a search results list.";

/// fxfm's own Copy or Cut.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// "copy" or "move".
    pub kind: String,
    pub paths: Vec<String>,
    pub cwd: String,
    /// The clipboard's change count when it was made.
    pub change: i64,
}

/// The system clipboard: its change count and the files on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub change: i64,
    pub files: Vec<String>,
}

/// What Paste copies or moves.
#[derive(Debug, Clone, PartialEq)]
pub struct PasteSource {
    pub kind: String,
    pub paths: Vec<String>,
    pub cwd: Option<String>,
}

/// What Paste does: fxfm's own Copy/Cut (`clip`) while the macOS clipboard still holds it
/// (same change count), else a copy of the files on the clipboard (`board`, e.g. copied in
/// Finder). None when there is nothing to paste.
pub fn paste_source(clip: Option<&Clip>, board: &Board) -> Option<PasteSource> {
    if let Some(c) = clip.filter(|c| c.change == board.change) {
        return Some(PasteSource {
            kind: c.kind.clone(),
            paths: c.paths.clone(),
            cwd: Some(c.cwd.clone()),
        });
    }
    let first = board.files.first()?;
    Some(PasteSource {
        kind: "copy".into(),
        paths: board.files.clone(),
        cwd: parent_location(first),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn paste_source_own_copy_cut_while_the_clipboard_holds_it_else_files_copied_elsewhere() {
        let clip = Clip {
            kind: "move".into(),
            paths: v(&["/a/x", "/a/y"]),
            cwd: "/a".into(),
            change: 7,
        };
        let ps = |kind: &str, paths: &[&str], cwd: &str| {
            Some(PasteSource {
                kind: kind.into(),
                paths: v(paths),
                cwd: Some(cwd.into()),
            })
        };
        assert_eq!(
            paste_source(
                Some(&clip),
                &Board {
                    change: 7,
                    files: v(&["/a/x", "/a/y"])
                }
            ),
            ps("move", &["/a/x", "/a/y"], "/a")
        );
        // Something else was copied since (e.g. in Finder): that is pasted, always as a copy.
        assert_eq!(
            paste_source(
                Some(&clip),
                &Board {
                    change: 8,
                    files: v(&["/b/z"])
                }
            ),
            ps("copy", &["/b/z"], "/b")
        );
        // Own Copy of server items has no file URLs but still pastes.
        let remote = Clip {
            kind: "copy".into(),
            paths: v(&["sftp://s/x"]),
            cwd: "sftp://s/".into(),
            change: 3,
        };
        assert_eq!(
            paste_source(
                Some(&remote),
                &Board {
                    change: 3,
                    files: vec![]
                }
            ),
            ps("copy", &["sftp://s/x"], "sftp://s/")
        );
        assert_eq!(
            paste_source(
                None,
                &Board {
                    change: 1,
                    files: vec![]
                }
            ),
            None
        );
        assert_eq!(
            paste_source(
                Some(&remote),
                &Board {
                    change: 4,
                    files: vec![]
                }
            ),
            None
        );
    }
}
