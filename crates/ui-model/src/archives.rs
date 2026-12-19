//! Ported from `ui/lib.mjs`.
//! Server archives opened as a tracked local copy, and the startup dialog for edited copies
//! that were not uploaded. `archiveKindOf` and `archiveOf` live in [`crate::location`]
//! (`archive_kind_of`, `archive_of`).

use crate::location::{is_search_location, join_location, last_component};
use std::collections::BTreeMap;

/// `copy path -> folder on the server` of the server archives opened as local copies (the
/// caller owns it; JS `remoteArchives`, in memory only).
pub type RemoteArchives = BTreeMap<String, String>;

pub use crate::keys::SHOW_IN_FILE_MANAGER;

/// A server archive's temp copy that a location is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteArchive {
    /// The local copy's path.
    pub archive: String,
    /// The folder on the server.
    pub parent: String,
}

/// Where [..] from a server archive's copy root goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveLeave {
    /// The server folder.
    pub location: String,
    /// The archive's name (the cursor goes there).
    pub cursor: String,
}

/// What the results panel knows about its list (`{query, title}`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchInfo {
    pub query: Option<String>,
    pub title: Option<String>,
}

/// A dialog button; `value` None is the "no answer" (Escape) value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogButton {
    pub label: String,
    pub value: Option<String>,
    pub default: bool,
}

/// A dialog with a list of text lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinesDialog {
    pub title: String,
    pub text: Vec<String>,
    pub buttons: Vec<DialogButton>,
}

/// A dialog with one text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDialog {
    pub title: String,
    pub text: String,
    pub buttons: Vec<DialogButton>,
}

/// An edited archive copy a previous session did not upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEdit {
    pub location: String,
    pub local: String,
}

fn plain(location: &str) -> &str {
    if location.len() > 1 {
        location.trim_end_matches('/')
    } else {
        location
    }
}

/// The server archive copy `location` is the root of or inside, else None.
pub fn remote_archive_of(
    location: &str,
    remote_archives: &RemoteArchives,
) -> Option<RemoteArchive> {
    let loc = plain(location);
    remote_archives
        .iter()
        .find(|(archive, _)| loc == archive.as_str() || loc.starts_with(&format!("{archive}/")))
        .map(|(archive, parent)| RemoteArchive {
            archive: archive.clone(),
            parent: parent.clone(),
        })
}

/// The folder on the server to return to from the root of a server archive's copy, else None.
pub fn archive_parent(location: &str, remote_archives: &RemoteArchives) -> Option<String> {
    let r = remote_archive_of(location, remote_archives)?;
    (plain(location) == r.archive).then_some(r.parent)
}

/// [..] from the root of a server archive's copy: the server folder and the archive's name.
pub fn archive_leave(location: &str, remote_archives: &RemoteArchives) -> Option<ArchiveLeave> {
    let up = archive_parent(location, remote_archives)?;
    let r = remote_archive_of(location, remote_archives)?;
    Some(ArchiveLeave {
        location: up,
        cursor: last_component(&r.archive),
    })
}

/// What the panel shows as path: inside a server archive's copy, the server location. The
/// results list shows "Search results: <query>" (or its title).
pub fn display_location(
    location: &str,
    remote_archives: &RemoteArchives,
    results: Option<&SearchInfo>,
) -> String {
    if is_search_location(location) {
        let r = results.cloned().unwrap_or_default();
        if let Some(t) = r.title.filter(|t| !t.is_empty()) {
            return t;
        }
        return match r.query.filter(|q| !q.is_empty()) {
            Some(q) => format!("Search results: {q}"),
            None => "Search results".to_string(),
        };
    }
    let Some(r) = remote_archive_of(location, remote_archives) else {
        return location.to_string();
    };
    let rest = location[r.archive.len()..].trim_end_matches('/');
    format!(
        "{}{rest}",
        join_location(&r.parent, &last_component(&r.archive))
    )
}

/// The reverse of [`display_location`] for a server archive's copy: a location shown as
/// `<server folder>/<archive>[/inner]` becomes the local copy's path; anything else stays.
pub fn real_location(location: &str, remote_archives: &RemoteArchives) -> String {
    let loc = plain(location);
    for (archive, parent) in remote_archives {
        let shown = join_location(parent, &last_component(archive));
        if loc == shown {
            return archive.clone();
        }
        if loc.starts_with(&format!("{shown}/")) {
            return format!("{archive}{}", &loc[shown.len()..]);
        }
    }
    location.to_string()
}

/// Archive path from "password required: <path>" / "wrong password: <path>", else None.
pub fn password_archive(message: Option<&str>) -> Option<String> {
    let m = message?;
    let rest = m
        .strip_prefix("password required: ")
        .or_else(|| m.strip_prefix("wrong password: "))?;
    (!rest.is_empty()).then(|| rest.to_string())
}

fn button(label: &str, value: Option<&str>, default: bool) -> DialogButton {
    DialogButton {
        label: label.to_string(),
        value: value.map(str::to_string),
        default,
    }
}

/// Startup dialog for edited archive copies a previous session did not upload. Keep is the
/// default (Enter), and Escape keeps them too: the dialog appears again at the next start.
pub fn pending_edits_dialog(edits: &[PendingEdit]) -> LinesDialog {
    let mut text = vec!["Edited copies from a previous session were not uploaded:".to_string()];
    text.extend(
        edits
            .iter()
            .map(|e| format!("{} → {}", e.location, e.local)),
    );
    LinesDialog {
        title: "fxfm".to_string(),
        text,
        buttons: vec![
            button(SHOW_IN_FILE_MANAGER, Some("show"), false),
            button("Keep", Some("keep"), true),
            button("Discard", Some("discard"), false),
        ],
    }
}

/// Confirmation of Discard; Enter and Escape answer No.
pub fn discard_pending_confirm() -> TextDialog {
    TextDialog {
        title: "fxfm".to_string(),
        text: "Move these copies to the Trash?".to_string(),
        buttons: vec![button("Yes", Some("yes"), false), button("No", None, true)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> RemoteArchives {
        RemoteArchives::from([(
            "/tmp/edit-1/a.zip".to_string(),
            "sftp://srv/var/www".to_string(),
        )])
    }

    #[test]
    fn password_archive_extracts_the_archive_path() {
        assert_eq!(
            password_archive(Some("password required: /x/a.zip")).as_deref(),
            Some("/x/a.zip")
        );
        assert_eq!(
            password_archive(Some("wrong password: /x/my a.zip")).as_deref(),
            Some("/x/my a.zip")
        );
        assert_eq!(password_archive(Some("corrupt archive: x")), None);
        assert_eq!(password_archive(None), None);
    }

    #[test]
    fn pending_edits_dialog_keeps_the_copies_unless_discard_is_confirmed() {
        let edits = [PendingEdit {
            location: "/t/a.zip/x.txt".into(),
            local: "/c/1/edit-0/x.txt".into(),
        }];
        let d = pending_edits_dialog(&edits);
        assert_eq!(
            d.text,
            vec![
                "Edited copies from a previous session were not uploaded:",
                "/t/a.zip/x.txt → /c/1/edit-0/x.txt"
            ]
        );
        let labels: Vec<&str> = d.buttons.iter().map(|b| b.label.as_str()).collect();
        let show = if cfg!(target_os = "linux") {
            "Show in file manager"
        } else {
            "Show in Finder"
        };
        assert_eq!(labels, [show, "Keep", "Discard"]);
        let def: Vec<_> = d
            .buttons
            .iter()
            .filter(|b| b.default)
            .map(|b| b.value.clone())
            .collect();
        assert_eq!(def, vec![Some("keep".to_string())]);
        let c = discard_pending_confirm();
        assert_eq!(c.text, "Move these copies to the Trash?");
        let labels: Vec<&str> = c.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Yes", "No"]);
        // Enter (default) and Escape (None) both mean No.
        let def: Vec<_> = c
            .buttons
            .iter()
            .filter(|b| b.default)
            .map(|b| b.value.clone())
            .collect();
        assert_eq!(def, vec![None]);
    }

    #[test]
    fn remote_archive_parent_returns_to_server() {
        let m = map();
        let s = |x: &str| Some(x.to_string());
        // Root of the temp copy: back to the folder on the server.
        assert_eq!(
            archive_parent("/tmp/edit-1/a.zip", &m),
            s("sftp://srv/var/www")
        );
        assert_eq!(
            archive_parent("/tmp/edit-1/a.zip/", &m),
            s("sftp://srv/var/www")
        );
        // Inside the archive and elsewhere: the normal parent applies.
        assert_eq!(archive_parent("/tmp/edit-1/a.zip/src", &m), None);
        assert_eq!(archive_parent("/tmp/edit-1", &m), None);
        assert_eq!(archive_parent("/tmp/edit-1/a.zip.bak", &m), None);
        assert_eq!(archive_parent("/u/b.zip", &m), None);
        assert_eq!(
            archive_parent("/tmp/edit-1/a.zip", &RemoteArchives::new()),
            None
        );
    }

    #[test]
    fn remote_archive_of_and_display_location() {
        let m = map();
        assert_eq!(
            remote_archive_of("/tmp/edit-1/a.zip/src/x", &m),
            Some(RemoteArchive {
                archive: "/tmp/edit-1/a.zip".into(),
                parent: "sftp://srv/var/www".into()
            })
        );
        assert_eq!(remote_archive_of("/tmp/edit-1/a.zip.bak", &m), None);
        assert_eq!(
            display_location("/tmp/edit-1/a.zip/src/x", &m, None),
            "sftp://srv/var/www/a.zip/src/x"
        );
        assert_eq!(
            display_location("/tmp/edit-1/a.zip", &m, None),
            "sftp://srv/var/www/a.zip"
        );
        assert_eq!(display_location("/u/b", &m, None), "/u/b");
    }

    #[test]
    fn archive_leave_puts_the_cursor_on_the_archive() {
        let m = map();
        assert_eq!(
            archive_leave("/tmp/edit-1/a.zip", &m),
            Some(ArchiveLeave {
                location: "sftp://srv/var/www".into(),
                cursor: "a.zip".into()
            })
        );
        assert_eq!(archive_leave("/tmp/edit-1/a.zip/src", &m), None);
    }

    #[test]
    fn display_location_of_the_results_panel_shows_its_query() {
        let none = RemoteArchives::new();
        let q = |s: &str| SearchInfo {
            query: Some(s.into()),
            title: None,
        };
        assert_eq!(
            display_location(crate::location::SEARCH_LOCATION, &none, Some(&q("fxfm"))),
            "Search results: fxfm"
        );
        assert_eq!(
            display_location(crate::location::SEARCH_LOCATION, &none, Some(&q("a b"))),
            "Search results: a b"
        );
        assert_eq!(
            display_location(crate::location::SEARCH_LOCATION, &none, None),
            "Search results"
        );
        assert_eq!(display_location("/a/b", &none, Some(&q("x"))), "/a/b");
        let t = SearchInfo {
            query: None,
            title: Some("Found".into()),
        };
        assert_eq!(
            display_location(crate::location::SEARCH_LOCATION, &none, Some(&t)),
            "Found"
        );
    }

    #[test]
    fn real_location_maps_a_shown_server_archive_path_back_to_its_copy() {
        let m = RemoteArchives::from([(
            "/tmp/fxfm/edit-3/a.zip".to_string(),
            "sftp://web/var".to_string(),
        )]);
        assert_eq!(
            display_location("/tmp/fxfm/edit-3/a.zip/in", &m, None),
            "sftp://web/var/a.zip/in"
        );
        assert_eq!(
            real_location("sftp://web/var/a.zip/in", &m),
            "/tmp/fxfm/edit-3/a.zip/in"
        );
        assert_eq!(
            real_location("sftp://web/var/a.zip", &m),
            "/tmp/fxfm/edit-3/a.zip"
        );
        assert_eq!(
            real_location("sftp://web/var/a.zipx", &m),
            "sftp://web/var/a.zipx"
        );
        assert_eq!(real_location("/Users/x", &m), "/Users/x");
    }
}
