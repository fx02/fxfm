//! Ported from `ui/lib.mjs`: the server list tree, the master password prompts, the
//! "New URL..." display name and the secrets the server editor stores.

use fxfm_core::servers::{Auth, Protocol, ServerEntry, ServerNode};

/// Name of a duplicated server: `<name> (2)`, or the next free number.
pub fn duplicate_name(name: &str, all_names: &[String]) -> String {
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|c| !all_names.contains(c))
        .unwrap_or_default()
}

/// Names of every server in the tree (folders included in the walk, not in the result).
pub fn server_names(nodes: &[ServerNode]) -> Vec<String> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            ServerNode::Server(e) => out.push(e.name.clone()),
            ServerNode::Folder { children, .. } => out.extend(server_names(children)),
        }
    }
    out
}

/// One visible row of the server tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow<'a> {
    /// Indices from the root down to the node.
    pub path: Vec<usize>,
    pub node: &'a ServerNode,
    pub depth: usize,
}

/// Visible rows of a folder tree: a folder's children only when `is_open(node, path)`.
pub fn tree_rows<'a>(
    nodes: &'a [ServerNode],
    is_open: &dyn Fn(&ServerNode, &[usize]) -> bool,
) -> Vec<TreeRow<'a>> {
    fn walk<'a>(
        nodes: &'a [ServerNode],
        is_open: &dyn Fn(&ServerNode, &[usize]) -> bool,
        depth: usize,
        prefix: &[usize],
        rows: &mut Vec<TreeRow<'a>>,
    ) {
        for (i, node) in nodes.iter().enumerate() {
            let mut path = prefix.to_vec();
            path.push(i);
            rows.push(TreeRow {
                path: path.clone(),
                node,
                depth,
            });
            if let ServerNode::Folder { children, .. } = node {
                if is_open(node, &path) {
                    walk(children, is_open, depth + 1, &path, rows);
                }
            }
        }
    }
    let mut rows = Vec::new();
    walk(nodes, is_open, 0, &[], &mut rows);
    rows
}

fn node_name(node: &ServerNode) -> &str {
    match node {
        ServerNode::Folder { name, .. } => name,
        ServerNode::Server(e) => &e.name,
    }
}

/// `F/G`: the folder names down to the node at `path`; names an open folder across reloads.
/// (An index that does not exist ends the key; the JS throws there.)
pub fn folder_key(nodes: &[ServerNode], path: &[usize]) -> String {
    let mut names: Vec<&str> = Vec::new();
    let mut list = nodes;
    for &i in path {
        let Some(node) = list.get(i) else { break };
        names.push(node_name(node));
        list = match node {
            ServerNode::Folder { children, .. } => children,
            ServerNode::Server(_) => &[],
        };
    }
    names.join("/")
}

/// `master_unlock` / `master_set` errors that still leave the vault unlocked: they end in
/// `, but <n> password(s) could not be saved`.
pub fn master_partial(message: &str) -> bool {
    let Some(head) = message.strip_suffix(" password(s) could not be saved") else {
        return false;
    };
    let rest = head.trim_end_matches(|c: char| c.is_ascii_digit());
    rest.len() < head.len() && rest.ends_with(", but ")
}

/// `master_status`: the storage mode, whether the portable password file exists, whether it is unlocked.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterStatus {
    pub mode: String,
    pub exists: bool,
    pub unlocked: bool,
}

/// The master password prompt of a storage switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterPrompt {
    None,
    /// A new password (asked twice).
    New,
    /// The current password.
    Current,
}

/// Master password prompt an Options -> Storage switch from `from` to `to` needs, as
/// `set_storage_mode` requires it: New to `"portable"` (a new password file is created; asked
/// twice), Current to System when the portable password file exists and is locked, otherwise None.
pub fn storage_master_prompt(from: &str, to: &str, status: Option<&MasterStatus>) -> MasterPrompt {
    if from == to {
        return MasterPrompt::None;
    }
    if to == "portable" {
        return MasterPrompt::New;
    }
    match status {
        Some(s) if s.exists && !s.unlocked => MasterPrompt::Current,
        _ => MasterPrompt::None,
    }
}

fn default_port(protocol: &str) -> Option<u16> {
    let p = match protocol {
        "sftp" => Protocol::Sftp,
        "scp" => Protocol::Scp,
        "ftp" => Protocol::Ftp,
        "ftps" => Protocol::Ftps,
        "smb" => Protocol::Smb,
        _ => return None,
    };
    Some(p.default_port())
}

/// JS `decodeURIComponent`: None for malformed percent-encoding.
fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Name shown for a "New URL..." request: `user@host`, or `user@host:port` when the port is not
/// the protocol's default (the name `parse_url` gives the quick connection). The URL's password
/// and path are never part of it; an URL `parse_url` would reject gives "the server".
pub fn url_display_name(url: &str) -> String {
    const FALLBACK: &str = "the server";
    let s = url.trim();
    let Some(i) = s.find("://") else {
        return FALLBACK.into();
    };
    let protocol = s[..i].to_lowercase();
    let Some(default) = default_port(&protocol) else {
        return FALLBACK.into();
    };
    let rest = &s[i + 3..];
    // Userinfo as `split_userinfo` in crates/core/src/servers.rs: when it may hold a password
    // (a `:` before the first `@`, or a `:` and no `@`, before the first `/`) it ends at the
    // URL's last `@`, so a password with `/`, `@` or digits never reaches host, port or name.
    let head = &rest[..rest.find('/').unwrap_or(rest.len())];
    let colon1 = head.find(':');
    let at1 = head.find('@');
    let password = !head.starts_with('[') && colon1.is_some_and(|c| at1.is_none_or(|a| c < a));
    let at = if password {
        rest.rfind('@')
    } else {
        head.rfind('@')
    };
    let raw_user = at.map_or("", |a| rest[..a].split(':').next().unwrap_or(""));
    let after = at.map_or(rest, |a| &rest[a + 1..]);
    let hostport = &after[..after.find('/').unwrap_or(after.len())];
    let mut host = hostport;
    let mut port = default;
    if let Some(colon) = hostport.rfind(':') {
        let p = &hostport[colon + 1..];
        if !p.contains(']') {
            let n = if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                p.parse::<u32>().ok().filter(|n| *n <= 65535)
            } else {
                None
            };
            let Some(n) = n else { return FALLBACK.into() };
            host = &hostport[..colon];
            port = n as u16;
        }
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return FALLBACK.into();
    }
    let user = if raw_user.is_empty() {
        "anonymous".to_string()
    } else {
        // Not valid percent-encoding: shown as typed (it holds no password).
        decode_uri_component(raw_user).unwrap_or_else(|| raw_user.to_string())
    };
    if port == default {
        format!("{user}@{host}")
    } else {
        format!("{user}@{host}:{port}")
    }
}

/// Secret kind a server's login uses, or None (key file without passphrase).
fn secret_kind(entry: &ServerEntry) -> Option<&'static str> {
    match entry.auth {
        Auth::KeyPassphrase => Some("passphrase"),
        Auth::Key => None,
        Auth::Password => Some("password"),
    }
}

/// `server_secret_set` calls after the editor saved `entry` (`before`: the saved entry it
/// replaced, or None), as (kind, secret or None to delete). A typed secret (`secret`, empty =
/// none) is stored when Save password is on (an empty field keeps the stored one); turning Save
/// password off deletes both kinds; a changed login deletes the stored kind that no longer applies.
pub fn secret_changes(
    before: Option<&ServerEntry>,
    entry: &ServerEntry,
    secret: &str,
) -> Vec<(&'static str, Option<String>)> {
    let mut out = Vec::new();
    let kind = if entry.save_password {
        secret_kind(entry)
    } else {
        None
    };
    if let Some(k) = kind {
        if !secret.is_empty() {
            out.push((k, Some(secret.to_string())));
        }
    }
    if let Some(b) = before.filter(|b| b.save_password) {
        if !entry.save_password {
            out.push(("password", None));
            out.push(("passphrase", None));
        } else if let Some(old) = secret_kind(b) {
            if Some(old) != kind {
                out.push((old, None));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srv(name: &str) -> ServerNode {
        ServerNode::Server(ServerEntry {
            name: name.into(),
            ..Default::default()
        })
    }
    fn grp(name: &str, children: Vec<ServerNode>) -> ServerNode {
        ServerNode::Folder {
            name: name.into(),
            children,
        }
    }
    fn names<'a>(rows: &[TreeRow<'a>]) -> Vec<&'a str> {
        rows.iter().map(|r| node_name(r.node)).collect()
    }

    #[test]
    fn duplicate_name_next_free_number() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(duplicate_name("web-1", &v(&["web-1"])), "web-1 (2)");
        assert_eq!(
            duplicate_name("web-1", &v(&["web-1", "web-1 (2)", "web-1 (3)"])),
            "web-1 (4)"
        );
    }

    #[test]
    fn server_names_lists_every_server() {
        let nodes = vec![srv("a"), grp("F", vec![srv("b"), grp("G", vec![])])];
        assert_eq!(server_names(&nodes), vec!["a", "b"]);
    }

    #[test]
    fn tree_rows_hide_closed_folders() {
        let nodes = vec![grp("F", vec![srv("b"), grp("G", vec![srv("c")])]), srv("d")];
        let all = tree_rows(&nodes, &|_, _| true);
        assert_eq!(names(&all), vec!["F", "b", "G", "c", "d"]);
        assert_eq!(all[3].path, vec![0, 1, 0]);
        assert_eq!(all[3].depth, 2);
        let shut = tree_rows(&nodes, &|n, _| node_name(n) != "G");
        assert_eq!(names(&shut), vec!["F", "b", "G", "d"]);
        assert_eq!(names(&tree_rows(&nodes, &|_, _| false)), vec!["F", "d"]);
    }

    #[test]
    fn folder_key_names_from_the_root() {
        let nodes = vec![grp("F", vec![grp("G", vec![])])];
        assert_eq!(folder_key(&nodes, &[0, 0]), "F/G");
        assert_eq!(folder_key(&nodes, &[0]), "F");
    }

    #[test]
    fn storage_master_prompt_cases() {
        let st = |exists, unlocked| MasterStatus {
            mode: "x".into(),
            exists,
            unlocked,
        };
        use MasterPrompt::*;
        // To Portable: always a new master password (a new password file is created).
        assert_eq!(
            storage_master_prompt("system", "portable", Some(&st(false, false))),
            New
        );
        assert_eq!(
            storage_master_prompt("system", "portable", Some(&st(true, true))),
            New
        );
        // To System: the current one only when the portable password file is locked.
        assert_eq!(
            storage_master_prompt("portable", "system", Some(&st(true, false))),
            Current
        );
        assert_eq!(
            storage_master_prompt("portable", "system", Some(&st(true, true))),
            None
        );
        assert_eq!(
            storage_master_prompt("portable", "system", Some(&st(false, false))),
            None
        );
        // No switch, no prompt.
        assert_eq!(
            storage_master_prompt("system", "system", Some(&st(true, false))),
            None
        );
        assert_eq!(
            storage_master_prompt("portable", "portable", Some(&st(false, false))),
            None
        );
    }

    #[test]
    fn master_partial_cases() {
        assert!(master_partial(
            "Unlocked, but 2 password(s) could not be saved"
        ));
        assert!(master_partial(
            "Master password set, but 1 password(s) could not be saved"
        ));
        assert!(!master_partial("Wrong master password"));
    }

    #[test]
    fn url_display_name_userinfo_ends_at_last_at() {
        let d = url_display_name;
        assert_eq!(d("sftp://zb:2024/x@h"), "zb@h");
        assert_eq!(d("sftp://zb:pa/55@host"), "zb@host");
        assert_eq!(d("sftp://zb:p@ss/w0rd@h:2222/srv"), "zb@h:2222");
        assert_eq!(d("sftp://zb:22@h"), "zb@h");
        // No possible password: an @ may stay in the path.
        assert_eq!(d("sftp://zb@h/home/a@b"), "zb@h");
        assert_eq!(d("sftp://zb@h:2222/a@b"), "zb@h:2222");
        assert_eq!(d("sftp://h/a@b"), "anonymous@h");
        assert_eq!(d("sftp://[::1]:2222/a@b"), "anonymous@::1:2222");
    }

    #[test]
    fn url_display_name_never_shows_password_or_path() {
        let d = url_display_name;
        assert_eq!(d("sftp://zb:secret@web-1/var/www"), "zb@web-1");
        assert_eq!(d("sftp://zb@web-1:2222/var/www"), "zb@web-1:2222");
        assert_eq!(d("sftp://zb@web-1:22"), "zb@web-1");
        assert_eq!(d("ftp://h"), "anonymous@h");
        assert_eq!(d("FTPS://u:p@h:21/x"), "u@h");
        assert_eq!(d("ftp://u:pw@h:990"), "u@h:990");
        assert_eq!(d("sftp://u@[::1]:2222/x"), "u@::1:2222");
        assert_eq!(d("sftp://u:pw@[fe80::1]"), "u@fe80::1");
        assert_eq!(d("sftp://j%20d@h"), "j d@h");
        for bad in [
            "",
            "garbage",
            "http://u:pw@h",
            "sftp://u:pw@",
            "sftp://u:pw@h:notaport",
            "sftp://u:pw@h:99999",
            "u:pw@h",
        ] {
            let shown = d(bad);
            assert!(!shown.contains("pw"), "{bad} -> {shown}");
        }
    }

    #[test]
    fn secret_changes_cases() {
        let e = |auth, save_password| ServerEntry {
            id: "i".into(),
            auth,
            save_password,
            ..Default::default()
        };
        let some = |k, s: &str| (k, Some(s.to_string()));
        use Auth::*;
        // Typed secret with Save password on.
        assert_eq!(
            secret_changes(None, &e(Password, true), "s"),
            vec![some("password", "s")]
        );
        assert_eq!(
            secret_changes(None, &e(KeyPassphrase, true), "s"),
            vec![some("passphrase", "s")]
        );
        // Empty field keeps the stored one; nothing stored before and nothing typed: no calls.
        assert!(secret_changes(Some(&e(Password, true)), &e(Password, true), "").is_empty());
        assert!(secret_changes(Some(&e(Password, false)), &e(Password, false), "").is_empty());
        // Save password turned off: both kinds go.
        let both = vec![("password", None), ("passphrase", None)];
        assert_eq!(
            secret_changes(Some(&e(Password, true)), &e(Password, false), ""),
            both
        );
        assert_eq!(
            secret_changes(Some(&e(KeyPassphrase, true)), &e(Key, false), ""),
            both
        );
        // Auth switched with Save password on: the kind that no longer applies goes.
        assert_eq!(
            secret_changes(Some(&e(Password, true)), &e(KeyPassphrase, true), "s"),
            vec![some("passphrase", "s"), ("password", None)]
        );
        assert_eq!(
            secret_changes(Some(&e(KeyPassphrase, true)), &e(Password, true), ""),
            vec![("passphrase", None)]
        );
    }
}
