//! Ported from `ui/lib.mjs`: server connections, job errors, delete / edit texts and
//! the chmod dialog's mode helpers. (`parseRemote`, `remoteRoot` and `onRoot` live in
//! [`crate::location`].)

use std::collections::HashSet;

use fxfm_core::listing::Entry;

use crate::location::parse_remote;

const LOST_PREFIXES: [&str; 2] = ["connection lost", "server not responding"];

/// True for an error meaning the connection is gone: the message starts with `connection lost`
/// or `server not responding`, also after a `<location>: ` prefix (panel listing errors).
pub fn connection_lost(message: &str) -> bool {
    LOST_PREFIXES
        .iter()
        .any(|p| message.starts_with(p) || message.ends_with(&format!(": {p}")))
}

/// Names of a `connections://changed` `lost` list that need the "connection lost" dialog:
/// each once, and not those in `closed` (closed on purpose and not connected again since).
pub fn lost_to_show(lost: &[String], closed: &HashSet<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in lost {
        if !out.contains(n) && !closed.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// Unique server names of a job's locations (sources, destination, cwd); others are skipped.
pub fn job_servers(locations: &[Option<&str>]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for l in locations.iter().flatten() {
        if let Some(r) = parse_remote(l) {
            if !r.server.is_empty() && !names.contains(&r.server) {
                names.push(r.server);
            }
        }
    }
    names
}

/// A finished job's error: its kind (`"cancelled"` for a cancel) and message.
#[derive(Debug, Clone, PartialEq)]
pub struct JobError {
    pub kind: String,
    pub message: String,
}

/// A finished job's error that needs the plain Error box: not a cancel. A lost connection gets no
/// box only when the job used servers and all of them (`servers`) were in `connected_at_start`:
/// then the backend's `connections://changed` names the dead one(s) exactly and the app opens
/// their dialog. Otherwise no such event comes, so the box shows.
pub fn job_error_box(
    err: Option<&JobError>,
    servers: &[String],
    connected_at_start: &[String],
) -> bool {
    let Some(err) = err else { return false };
    if err.kind == "cancelled" {
        return false;
    }
    if !connection_lost(&err.message) {
        return true;
    }
    !(!servers.is_empty() && servers.iter().all(|s| connected_at_start.contains(s)))
}

/// `open_default` refusal for a folder on a server (`materialize_remote` in crates/core/src/vfs/mod.rs).
pub const REMOTE_FOLDER_REFUSED: &str = "Only files can be opened from a server";

/// Enter on a symlink on a server: listings show links as they are (not followed), so a link to
/// a folder looks like a file. Enter opens it; when `open_default` refuses because the target is
/// a folder (`message`), the panel enters it instead.
pub fn remote_link_is_folder(message: &str) -> bool {
    message == REMOTE_FOLDER_REFUSED
}

/// Backend refusal of `chmod` inside archives; same as `CHMOD_NOT_IN_ARCHIVE` in src-tauri/src/remote.rs.
pub const CHMOD_NOT_IN_ARCHIVE: &str = "Change attributes does not work inside archives";

/// One entry's result of a chmod: its name and the error, if it failed.
#[derive(Debug, Clone, PartialEq)]
pub struct ChmodResult {
    pub name: String,
    pub error: Option<String>,
}

/// Lines of the chmod result box, or None when every entry changed.
pub fn chmod_summary(results: &[ChmodResult]) -> Option<Vec<String>> {
    let failed: Vec<&ChmodResult> = results.iter().filter(|r| r.error.is_some()).collect();
    if failed.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "Changed {} of {}",
        results.len() - failed.len(),
        results.len()
    )];
    lines.extend(
        failed
            .iter()
            .map(|r| format!("{}: {}", r.name, r.error.as_deref().unwrap_or(""))),
    );
    Some(lines)
}

/// Options of [`delete_confirm_text`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeleteOptions {
    pub in_archive: bool,
    pub to_trash: bool,
    /// Name of the item, used when exactly one is deleted.
    pub name: Option<String>,
    /// How many of the items are on a network share, which has no Trash.
    pub on_network: usize,
}

/// F8 / Shift+F8 question: on a server always permanent, else the archive / Trash / permanent
/// text. `on_network`: how many of the items are on a network share, which has no Trash (F8
/// deletes those permanently).
pub fn delete_confirm_text(location: &str, n: usize, o: &DeleteOptions) -> String {
    // One item is named (as in TC); several are counted.
    let one = match &o.name {
        Some(name) if n == 1 && !name.is_empty() => Some(format!("\"{name}\"")),
        _ => None,
    };
    if parse_remote(location).is_some() {
        let what = one.unwrap_or_else(|| format!("{n} file(s)"));
        return format!("Delete {what} from the server? This cannot be undone.");
    }
    if o.in_archive {
        let what = one.unwrap_or_else(|| format!("{n} file(s)"));
        return format!("Delete {what} from archive? This cannot be undone.");
    }
    let what = one.unwrap_or_else(|| format!("{n} file(s)/dir(s)"));
    if o.to_trash && o.on_network >= n {
        let are = if n == 1 { "It is" } else { "They are" };
        return format!("Do you really want to delete {what} permanently? {are} on a network share, which has no Trash. This cannot be undone.");
    }
    if o.to_trash && o.on_network > 0 {
        let are = if o.on_network == 1 { "is" } else { "are" };
        return format!("Do you really want to move {what} to the Trash? {} of them {are} on a network share, which has no Trash: deleted permanently.", o.on_network);
    }
    if o.to_trash {
        format!("Do you really want to move {what} to the Trash?")
    } else {
        format!("Do you really want to delete {what} permanently?")
    }
}

/// The F4 upload-back questions.
#[derive(Debug, Clone, PartialEq)]
pub struct EditTexts {
    pub upload: String,
    pub conflict: String,
}

/// F4 upload-back questions for the edited copy of `location` (a server or an archive file).
pub fn edit_texts(location: &str, name: &str) -> EditTexts {
    let remote = parse_remote(location).is_some();
    let where_ = if remote {
        "on the server"
    } else {
        "in the archive"
    };
    let back = if remote {
        "to the server"
    } else {
        "into the archive"
    };
    EditTexts {
        upload: format!("\"{name}\" was changed. Upload it back {back}?"),
        conflict: format!("\"{name}\" was changed {where_} since you opened it. Overwrite it with your edited copy?"),
    }
}

/// Permission bits as octal text: 3 digits, 4 when setuid/setgid/sticky is set.
pub fn mode_octal(mode: u32) -> String {
    let m = mode & 0o7777;
    let width = if m > 0o777 { 4 } else { 3 };
    format!("{m:0width$o}")
}

/// Octal text (1 to 4 digits 0-7, spaces trimmed) -> mode, else None.
pub fn parse_mode_octal(text: &str) -> Option<u32> {
    let t = text.trim();
    if (1..=4).contains(&t.len()) && t.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        u32::from_str_radix(t, 8).ok()
    } else {
        None
    }
}

/// The nine rwx boxes (owner r,w,x, group r,w,x, others r,w,x) of `mode`.
pub fn mode_bits(mode: u32) -> [bool; 9] {
    std::array::from_fn(|i| mode & (0o400 >> i) != 0)
}

/// `mode` with box `i` (`mode_bits` order) set or cleared; other bits are kept.
pub fn with_mode_bit(mode: u32, i: usize, on: bool) -> u32 {
    let bit = 0o400u32.checked_shr(i as u32).unwrap_or(0);
    if on {
        mode | bit
    } else {
        mode & !bit
    }
}

/// Start value of the chmod dialog: the entry's permissions, else 644 (file) / 755 (folder).
pub fn chmod_start(entry: Option<&Entry>) -> u32 {
    let m = entry.map_or(0, |e| e.mode) & 0o7777;
    if m != 0 {
        return m;
    }
    if entry.is_some_and(|e| e.is_dir) {
        0o755
    } else {
        0o644
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn connection_lost_prefixes() {
        assert!(connection_lost("connection lost"));
        assert!(connection_lost("server not responding"));
        assert!(connection_lost("sftp://m/var: connection lost"));
        assert!(connection_lost("sftp://m/var: server not responding"));
        assert!(!connection_lost("Connection refused"));
        assert!(!connection_lost("not found: /x"));
        assert!(!connection_lost(
            "/a/connection lost.txt: permission denied"
        ));
        assert!(!connection_lost(""));
    }

    #[test]
    fn delete_server_and_existing_texts() {
        let d = DeleteOptions::default();
        assert_eq!(
            delete_confirm_text("sftp://m/var", 3, &d),
            "Delete 3 file(s) from the server? This cannot be undone."
        );
        let t = DeleteOptions {
            to_trash: true,
            ..Default::default()
        };
        assert_eq!(
            delete_confirm_text("ftp://m/", 1, &t),
            "Delete 1 file(s) from the server? This cannot be undone."
        );
        let a = DeleteOptions {
            in_archive: true,
            to_trash: true,
            ..Default::default()
        };
        assert_eq!(
            delete_confirm_text("/a/x.zip", 2, &a),
            "Delete 2 file(s) from archive? This cannot be undone."
        );
        assert_eq!(
            delete_confirm_text("/a", 2, &t),
            "Do you really want to move 2 file(s)/dir(s) to the Trash?"
        );
        assert_eq!(
            delete_confirm_text("/a", 1, &d),
            "Do you really want to delete 1 file(s)/dir(s) permanently?"
        );
    }

    #[test]
    fn delete_on_network_share_is_permanent() {
        let o = |n: Option<&str>, on_network| DeleteOptions {
            to_trash: true,
            name: n.map(String::from),
            on_network,
            ..Default::default()
        };
        assert_eq!(
            delete_confirm_text("/Volumes/data", 1, &o(Some("b.txt"), 1)),
            "Do you really want to delete \"b.txt\" permanently? It is on a network share, which has no Trash. This cannot be undone."
        );
        assert_eq!(
            delete_confirm_text("/Volumes/data", 3, &o(None, 3)),
            "Do you really want to delete 3 file(s)/dir(s) permanently? They are on a network share, which has no Trash. This cannot be undone."
        );
        assert_eq!(
            delete_confirm_text("search:x", 3, &o(None, 1)),
            "Do you really want to move 3 file(s)/dir(s) to the Trash? 1 of them is on a network share, which has no Trash: deleted permanently."
        );
        // Shift+F8 is permanent anyway.
        let shift = DeleteOptions {
            on_network: 2,
            ..Default::default()
        };
        assert_eq!(
            delete_confirm_text("/Volumes/data", 2, &shift),
            "Do you really want to delete 2 file(s)/dir(s) permanently?"
        );
    }

    #[test]
    fn delete_single_item_is_named() {
        let named = |trash, archive, name: &str| DeleteOptions {
            to_trash: trash,
            in_archive: archive,
            name: Some(name.into()),
            ..Default::default()
        };
        assert_eq!(
            delete_confirm_text("/a", 1, &named(true, false, "b.txt")),
            "Do you really want to move \"b.txt\" to the Trash?"
        );
        assert_eq!(
            delete_confirm_text("sftp://m/", 1, &named(false, false, "x")),
            "Delete \"x\" from the server? This cannot be undone."
        );
        assert_eq!(
            delete_confirm_text("/a/x.zip", 1, &named(false, true, "y")),
            "Delete \"y\" from archive? This cannot be undone."
        );
        assert_eq!(
            delete_confirm_text("/a", 2, &named(true, false, "ignored")),
            "Do you really want to move 2 file(s)/dir(s) to the Trash?"
        );
    }

    #[test]
    fn lost_to_show_drops_closed_and_duplicates() {
        let closed: HashSet<String> = ["a".to_string()].into();
        assert_eq!(
            lost_to_show(&s(&["a", "b", "c", "c"]), &closed),
            s(&["b", "c"])
        );
        assert_eq!(lost_to_show(&s(&["a"]), &HashSet::new()), s(&["a"]));
        assert!(lost_to_show(&[], &closed).is_empty());
    }

    #[test]
    fn edit_texts_wording() {
        assert_eq!(
            edit_texts("sftp://m/etc/hosts", "hosts"),
            EditTexts {
                upload: "\"hosts\" was changed. Upload it back to the server?".into(),
                conflict: "\"hosts\" was changed on the server since you opened it. Overwrite it with your edited copy?".into(),
            }
        );
        assert_eq!(
            edit_texts("/a/x.zip/f.txt", "f.txt"),
            EditTexts {
                upload: "\"f.txt\" was changed. Upload it back into the archive?".into(),
                conflict: "\"f.txt\" was changed in the archive since you opened it. Overwrite it with your edited copy?".into(),
            }
        );
    }

    #[test]
    fn mode_octal_roundtrip() {
        assert_eq!(mode_octal(0o644), "644");
        assert_eq!(mode_octal(0o100755), "755");
        assert_eq!(mode_octal(0o4755), "4755");
        assert_eq!(mode_octal(0o7), "007");
        assert_eq!(parse_mode_octal("644"), Some(0o644));
        assert_eq!(parse_mode_octal(" 0755 "), Some(0o755));
        assert_eq!(parse_mode_octal("4755"), Some(0o4755));
        assert_eq!(parse_mode_octal("7"), Some(0o7));
        assert_eq!(parse_mode_octal(""), None);
        assert_eq!(parse_mode_octal("8"), None);
        assert_eq!(parse_mode_octal("12345"), None);
        assert_eq!(parse_mode_octal("rwx"), None);
    }

    #[test]
    fn mode_bits_and_with_mode_bit() {
        assert_eq!(
            mode_bits(0o750),
            [true, true, true, true, false, true, false, false, false]
        );
        assert_eq!(with_mode_bit(0o644, 2, true), 0o744);
        assert_eq!(with_mode_bit(0o644, 1, false), 0o444);
        assert_eq!(with_mode_bit(0o4644, 8, true), 0o4645);
        assert_eq!(with_mode_bit(0o644, 3, false), 0o604);
    }

    fn entry(is_dir: bool, mode: u32) -> Entry {
        Entry {
            name: "a".into(),
            is_dir,
            is_symlink: false,
            size: 0,
            mtime: 0,
            mode,
            hidden: false,
        }
    }

    #[test]
    fn chmod_start_defaults() {
        assert_eq!(chmod_start(Some(&entry(false, 0o100600))), 0o600);
        assert_eq!(chmod_start(Some(&entry(true, 0o40750))), 0o750);
        assert_eq!(chmod_start(Some(&entry(false, 0))), 0o644);
        assert_eq!(chmod_start(Some(&entry(true, 0))), 0o755);
        assert_eq!(chmod_start(None), 0o644);
    }

    #[test]
    fn job_servers_unique_names() {
        assert_eq!(
            job_servers(&[
                Some("sftp://a/x"),
                Some("sftp://a/y"),
                Some("/local"),
                None,
                None,
                Some("ftp://b/"),
                Some("sub")
            ]),
            s(&["a", "b"])
        );
        assert!(job_servers(&[Some("/a"), Some("/b")]).is_empty());
    }

    #[test]
    fn job_error_box_rules() {
        let err = |kind: &str, message: &str| JobError {
            kind: kind.into(),
            message: message.into(),
        };
        let lost = err("io", "connection lost");
        // All connected at start: the backend's lost event names the server, so no box.
        assert!(!job_error_box(
            Some(&lost),
            &s(&["a", "b"]),
            &s(&["a", "b", "c"])
        ));
        assert!(!job_error_box(
            Some(&err("io", "server not responding")),
            &s(&["a"]),
            &s(&["a"])
        ));
        // One not connected: no event will come, so the box shows.
        assert!(job_error_box(Some(&lost), &s(&["a", "b"]), &s(&["a"])));
        // No servers at all and a lost-looking message: the box shows.
        assert!(job_error_box(Some(&lost), &[], &[]));
        assert!(!job_error_box(None, &[], &[]));
        assert!(!job_error_box(
            Some(&err("cancelled", "cancelled")),
            &[],
            &[]
        ));
        assert!(job_error_box(
            Some(&err("io", "permission denied: /x")),
            &s(&["a"]),
            &s(&["a"])
        ));
    }

    #[test]
    fn chmod_summary_lines() {
        let r = |name: &str, error: Option<&str>| ChmodResult {
            name: name.into(),
            error: error.map(String::from),
        };
        assert_eq!(chmod_summary(&[r("a", None), r("b", None)]), None);
        assert_eq!(
            chmod_summary(&[
                r("a", None),
                r("b", Some("permission denied: /b")),
                r(
                    "c",
                    Some("This server does not support changing permissions")
                ),
            ]),
            Some(s(&[
                "Changed 1 of 3",
                "b: permission denied: /b",
                "c: This server does not support changing permissions"
            ]))
        );
    }

    #[test]
    fn chmod_not_in_archive_matches_backend() {
        // Same as `CHMOD_NOT_IN_ARCHIVE` in src-tauri/src/remote.rs; change both together.
        assert_eq!(
            CHMOD_NOT_IN_ARCHIVE,
            "Change attributes does not work inside archives"
        );
    }

    #[test]
    fn remote_link_is_folder_only_the_refusal() {
        assert!(remote_link_is_folder(
            "Only files can be opened from a server"
        ));
        assert!(remote_link_is_folder(REMOTE_FOLDER_REFUSED));
        assert!(!remote_link_is_folder(
            "Only files can be opened from an archive"
        ));
        assert!(!remote_link_is_folder("not found: /x"));
        assert!(!remote_link_is_folder("connection lost"));
        assert!(!remote_link_is_folder(""));
    }
}
