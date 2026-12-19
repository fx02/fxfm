//! Ported from `ui/lib.mjs`.
//! Saved servers in the UI: the editor's fields and checks, the drive list entries of saved
//! servers and SMB shares, the host key question. Mirrors `crates/core` `servers.rs`.

use crate::location::remote_root;
use fxfm_core::servers::{Auth, Protocol, ServerEntry, ServerNode};
use fxfm_core::volumes::{Volume, VolumeKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Port and login of a new server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerDefaults {
    pub port: u16,
    pub auth: Auth,
}

/// A computer found on the network (`smb_browse`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SmbHost {
    pub name: String,
    pub host: String,
    pub address: Option<String>,
}

/// A saved SMB share for the drive list (`smb_shares` item).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SmbShare {
    pub name: String,
    /// The mount point, or None when not mounted.
    pub mount: Option<String>,
    pub total: u64,
    pub free: u64,
}

/// A drive-list row: a volume, or a saved SMB share as a network drive.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub name: String,
    pub path: String,
    pub kind: VolumeKind,
    pub total: u64,
    pub free: u64,
    /// The SMB share's name (shares only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smb: Option<String>,
    /// Whether the share is mounted (shares only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mounted: Option<bool>,
}

/// An open connection (`list_connections` item).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub name: String,
    /// `sftp://user@host`.
    pub display: String,
    /// `sftp://name/`.
    pub root: String,
}

/// A saved non-SMB server as a drive-menu row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerDrive {
    pub name: String,
    pub server: String,
    pub connected: bool,
    /// The server root (`sftp://name/`).
    pub path: String,
}

/// Where the panels are, for [`server_target`].
#[derive(Debug, Clone)]
pub struct TargetContext<'a> {
    pub here: &'a str,
    pub other: &'a str,
    /// Server root -> last folder visited there.
    pub last: &'a HashMap<String, String>,
}

/// The `hostKey` connect reply (a new or changed key).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyReply {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub changed_from: Option<String>,
}

/// Port and login of a new server for `protocol`.
pub fn server_defaults(protocol: Protocol) -> ServerDefaults {
    ServerDefaults {
        port: protocol.default_port(),
        auth: Auth::Password,
    }
}

/// A new SFTP server entry (as `servers.json` stores it) with the given id.
pub fn new_server_entry(id: &str) -> ServerEntry {
    ServerEntry {
        id: id.to_string(),
        ..ServerEntry::default()
    }
}

/// First problem with `entry`, or None; the texts of `ServerList::validate`. `all_names`: the
/// names of every other server in the list (all folders).
pub fn validate_server(entry: &ServerEntry, all_names: &[String]) -> Option<String> {
    if entry.name.trim().is_empty() {
        return Some("Name is required".into());
    }
    if entry.name.contains('/') {
        return Some("Name cannot contain '/'".into());
    }
    if all_names.contains(&entry.name) {
        return Some(format!("Another server is already named '{}'", entry.name));
    }
    if entry.host.trim().is_empty() {
        return Some("Host is required".into());
    }
    if entry.protocol == Protocol::Smb {
        if entry.share.trim().is_empty() {
            return Some("Share is required".into());
        }
        if entry.share.contains('/') {
            return Some("Share cannot contain '/'".into());
        }
        return None;
    }
    if matches!(entry.auth, Auth::Key | Auth::KeyPassphrase)
        && entry
            .key_path
            .as_deref()
            .is_none_or(|k| k.trim().is_empty())
    {
        return Some("Choose a key file".into());
    }
    None
}

/// The editor fields shown for `protocol`.
pub fn fields_for(protocol: Protocol) -> BTreeSet<&'static str> {
    // SMB: macOS mounts the share; the remote dir is a sub-folder inside it.
    if protocol == Protocol::Smb {
        return [
            "name",
            "protocol",
            "host",
            "port",
            "user",
            "share",
            "kerberos",
            "savePassword",
            "remoteDir",
            "autoConnect",
        ]
        .into();
    }
    let mut f = vec![
        "name",
        "protocol",
        "host",
        "port",
        "user",
        "savePassword",
        "remoteDir",
        "localDir",
    ];
    if matches!(protocol, Protocol::Sftp | Protocol::Scp) {
        f.extend(["auth", "keyPath", "legacyAlgorithms"]);
    } else {
        f.extend(["ftpPassive", "ftpEncoding"]);
    }
    f.into_iter().collect()
}

/// A changed protocol takes its own default port only when the port was the old one's default.
pub fn port_after_protocol_change(old_proto: Protocol, new_proto: Protocol, port: u16) -> u16 {
    if port == old_proto.default_port() {
        new_proto.default_port()
    } else {
        port
    }
}

/// Browse… button label of a computer found on the network: its name, and the host name or
/// (NetBIOS) address when that says more.
pub fn smb_host_label(h: &SmbHost) -> String {
    let extra = h
        .address
        .as_deref()
        .or_else(|| (h.host != h.name).then_some(h.host.as_str()));
    match extra {
        Some(x) => format!("{} ({x})", h.name),
        None => h.name.clone(),
    }
}

/// Saved SMB connections to the network computer `h`: their host is its host name, Bonjour
/// name or address (case and a trailing ".local" ignored).
pub fn saved_shares_on<'a>(entries: &'a [ServerNode], h: &SmbHost) -> Vec<&'a ServerEntry> {
    fn norm(s: &str) -> String {
        let l = s.trim().to_lowercase();
        let l = l
            .strip_suffix('.')
            .filter(|x| x.ends_with(".local"))
            .unwrap_or(&l);
        l.strip_suffix(".local").unwrap_or(l).to_string()
    }
    let names: HashSet<String> = [
        Some(h.host.as_str()),
        Some(h.name.as_str()),
        h.address.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .map(norm)
    .collect();
    entries
        .iter()
        .filter_map(|n| match n {
            ServerNode::Server(e)
                if e.protocol == Protocol::Smb && names.contains(&norm(&e.host)) =>
            {
                Some(e)
            }
            _ => None,
        })
        .collect()
}

/// Drive-list path of a saved SMB share that is not mounted (never a real folder).
pub fn smb_drive_path(name: &str) -> String {
    format!("smb://{name}/")
}

/// The drive list: `volumes` followed by every saved SMB share (in the connection manager's
/// order) as a network drive. A mounted share takes its mount point and space, and the plain
/// row of that mount point leaves the volume list. An unmounted share has a
/// [`smb_drive_path`] and no space.
pub fn merge_shares(volumes: &[Volume], shares: &[SmbShare]) -> Vec<Drive> {
    let mounted: HashSet<&str> = shares.iter().filter_map(|s| s.mount.as_deref()).collect();
    let mut out: Vec<Drive> = volumes
        .iter()
        .filter(|v| !mounted.contains(v.path.as_str()))
        .map(|v| Drive {
            name: v.name.clone(),
            path: v.path.clone(),
            kind: v.kind,
            total: v.total,
            free: v.free,
            smb: None,
            mounted: None,
        })
        .collect();
    out.extend(shares.iter().map(|s| Drive {
        name: s.name.clone(),
        path: s.mount.clone().unwrap_or_else(|| smb_drive_path(&s.name)),
        kind: VolumeKind::Network,
        total: if s.mount.is_some() { s.total } else { 0 },
        free: if s.mount.is_some() { s.free } else { 0 },
        smb: Some(s.name.clone()),
        mounted: Some(s.mount.is_some()),
    }));
    out
}

/// Saved servers other than SMB shares (SFTP, SCP, FTP, FTPS) from `servers_load` nodes, in
/// the connection manager's order, as drive-menu rows. `conns` marks the connected ones.
pub fn server_drives(nodes: &[ServerNode], conns: &[ConnectionInfo]) -> Vec<ServerDrive> {
    fn walk(list: &[ServerNode], conns: &[ConnectionInfo], out: &mut Vec<ServerDrive>) {
        for n in list {
            match n {
                ServerNode::Folder { children, .. } => walk(children, conns, out),
                ServerNode::Server(e) if e.protocol != Protocol::Smb => {
                    let c = conns.iter().find(|x| x.name == e.name);
                    out.push(ServerDrive {
                        name: e.name.clone(),
                        server: e.name.clone(),
                        connected: c.is_some(),
                        path: c.map_or_else(
                            || format!("{}://{}/", e.protocol.scheme(), e.name),
                            |c| c.root.clone(),
                        ),
                    });
                }
                ServerNode::Server(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(nodes, conns, &mut out);
    out
}

/// Where picking the saved server `drive` goes: the other panel's folder when it is on that
/// server, the root when this panel already is, else the last folder visited there, else the
/// root. None when not connected yet (connecting opens the server's start folder).
pub fn server_target(drive: &ServerDrive, c: &TargetContext) -> Option<String> {
    if !drive.connected {
        return None;
    }
    let on = |loc: &str| remote_root(loc).is_some_and(|r| r == drive.path);
    if c.other != c.here && on(c.other) {
        return Some(c.other.to_string());
    }
    if on(c.here) {
        return Some(drive.path.clone());
    }
    Some(
        c.last
            .get(&drive.path)
            .cloned()
            .unwrap_or_else(|| drive.path.clone()),
    )
}

/// Drive-bar label of a connection.
pub fn connection_label(info: &ConnectionInfo) -> String {
    format!("☁️ {}", info.name)
}

/// Question text of a `hostKey` connect reply (new or changed key).
pub fn host_key_text(reply: &HostKeyReply) -> String {
    let at = format!("{}:{}", reply.host, reply.port);
    if let Some(old) = &reply.changed_from {
        return [
            format!("WARNING: THE HOST KEY FOR '{at}' HAS CHANGED!"),
            "Someone may be intercepting the connection, or the server was reinstalled.".into(),
            format!("Old: {old}"),
            format!("New: {}", reply.fingerprint),
            "Replace the stored key and connect?".into(),
        ]
        .join("\n");
    }
    [
        format!("The authenticity of host '{at}' can't be established."),
        format!(
            "{} key fingerprint is {}.",
            reply.key_type, reply.fingerprint
        ),
        "Connect and remember this key?".into(),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, host: &str) -> ServerEntry {
        ServerEntry {
            name: name.into(),
            host: host.into(),
            ..ServerEntry::default()
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn srv(name: &str, protocol: Protocol) -> ServerNode {
        ServerNode::Server(ServerEntry {
            name: name.into(),
            protocol,
            ..ServerEntry::default()
        })
    }

    #[test]
    fn server_defaults_ssh_22_ftp_21_password_login() {
        for p in [Protocol::Sftp, Protocol::Scp] {
            assert_eq!(
                server_defaults(p),
                ServerDefaults {
                    port: 22,
                    auth: Auth::Password
                }
            );
        }
        for p in [Protocol::Ftp, Protocol::Ftps] {
            assert_eq!(
                server_defaults(p),
                ServerDefaults {
                    port: 21,
                    auth: Auth::Password
                }
            );
        }
    }

    #[test]
    fn validate_server_the_five_messages_of_servers_rs() {
        let ok = entry("web-1", "10.0.0.1");
        let v = |e: &ServerEntry, n: &[&str]| validate_server(e, &names(n));
        let s = |x: &str| Some(x.to_string());
        assert_eq!(v(&ok, &["other"]), None);
        assert_eq!(
            v(
                &ServerEntry {
                    name: "  ".into(),
                    ..ok.clone()
                },
                &[]
            ),
            s("Name is required")
        );
        assert_eq!(
            v(
                &ServerEntry {
                    name: "a/b".into(),
                    ..ok.clone()
                },
                &[]
            ),
            s("Name cannot contain '/'")
        );
        assert_eq!(
            v(&ok, &["x", "web-1"]),
            s("Another server is already named 'web-1'")
        );
        assert_eq!(
            v(
                &ServerEntry {
                    host: " ".into(),
                    ..ok.clone()
                },
                &[]
            ),
            s("Host is required")
        );
        assert_eq!(
            v(
                &ServerEntry {
                    auth: Auth::Key,
                    ..ok.clone()
                },
                &[]
            ),
            s("Choose a key file")
        );
        assert_eq!(
            v(
                &ServerEntry {
                    auth: Auth::KeyPassphrase,
                    key_path: Some(" ".into()),
                    ..ok.clone()
                },
                &[]
            ),
            s("Choose a key file")
        );
        assert_eq!(
            v(
                &ServerEntry {
                    auth: Auth::Key,
                    key_path: Some("keys/id".into()),
                    ..ok.clone()
                },
                &[]
            ),
            None
        );
    }

    #[test]
    fn fields_for_ssh_has_auth_key_legacy_ftp_has_passive_encoding() {
        let common = [
            "name",
            "protocol",
            "host",
            "port",
            "user",
            "savePassword",
            "remoteDir",
            "localDir",
        ];
        for p in [Protocol::Sftp, Protocol::Scp] {
            let f = fields_for(p);
            for k in common
                .iter()
                .chain(&["auth", "keyPath", "legacyAlgorithms"])
            {
                assert!(f.contains(k), "{p:?} {k}");
            }
            assert!(
                !f.contains("ftpPassive") && !f.contains("ftpEncoding"),
                "{p:?}"
            );
        }
        for p in [Protocol::Ftp, Protocol::Ftps] {
            let f = fields_for(p);
            for k in common.iter().chain(&["ftpPassive", "ftpEncoding"]) {
                assert!(f.contains(k), "{p:?} {k}");
            }
            assert!(
                !f.contains("auth") && !f.contains("keyPath") && !f.contains("legacyAlgorithms"),
                "{p:?}"
            );
        }
    }

    #[test]
    fn connection_label_cloud_and_name() {
        let c = ConnectionInfo {
            name: "web-1".into(),
            display: "sftp://zb@h".into(),
            root: "sftp://web-1/".into(),
        };
        assert_eq!(connection_label(&c), "☁️ web-1");
    }

    #[test]
    fn host_key_text_new_and_changed_key_exact_text() {
        let r = HostKeyReply {
            host: "h".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
            changed_from: None,
        };
        assert_eq!(
            host_key_text(&r),
            "The authenticity of host 'h:22' can't be established.\nssh-ed25519 key fingerprint is SHA256:abc.\nConnect and remember this key?"
        );
        let r = HostKeyReply {
            port: 2222,
            key_type: "ssh-rsa".into(),
            fingerprint: "SHA256:new".into(),
            changed_from: Some("SHA256:old".into()),
            ..r
        };
        assert_eq!(
            host_key_text(&r),
            "WARNING: THE HOST KEY FOR 'h:2222' HAS CHANGED!\nSomeone may be intercepting the connection, or the server was reinstalled.\nOld: SHA256:old\nNew: SHA256:new\nReplace the stored key and connect?"
        );
    }

    #[test]
    fn port_after_protocol_change_only_a_default_port_follows_the_protocol() {
        use Protocol::*;
        assert_eq!(port_after_protocol_change(Sftp, Ftp, 22), 21);
        assert_eq!(port_after_protocol_change(Ftp, Ftps, 21), 21);
        assert_eq!(port_after_protocol_change(Ftps, Scp, 21), 22);
        assert_eq!(port_after_protocol_change(Sftp, Ftp, 2222), 2222);
        assert_eq!(port_after_protocol_change(Ftp, Sftp, 22), 22);
    }

    #[test]
    fn new_server_entry_sftp_defaults_with_the_given_id() {
        let e = new_server_entry("id1");
        assert_eq!(e.id, "id1");
        assert_eq!(e.protocol, Protocol::Sftp);
        assert_eq!((e.port, e.auth), (22, Auth::Password));
        assert!(e.name.is_empty() && e.host.is_empty() && e.user.is_empty() && e.share.is_empty());
        assert!(e.key_path.is_none() && e.remote_dir.is_none() && e.local_dir.is_none());
        assert!(!e.save_password && !e.legacy_algorithms && e.ftp_passive);
        assert_eq!(e.ftp_encoding, fxfm_core::servers::FtpEncoding::Utf8);
    }

    #[test]
    fn smb_port_445_share_required_only_the_smb_fields() {
        use Protocol::*;
        assert_eq!(
            server_defaults(Smb),
            ServerDefaults {
                port: 445,
                auth: Auth::Password
            }
        );
        assert_eq!(port_after_protocol_change(Sftp, Smb, 22), 445);
        assert_eq!(port_after_protocol_change(Smb, Ftp, 445), 21);
        let ok = ServerEntry {
            protocol: Smb,
            share: "data".into(),
            ..entry("nas", "nas.local")
        };
        assert_eq!(validate_server(&ok, &[]), None);
        let share = |s: &str| ServerEntry {
            share: s.into(),
            ..ok.clone()
        };
        assert_eq!(
            validate_server(&share(" "), &[]),
            Some("Share is required".into())
        );
        assert_eq!(
            validate_server(&share(""), &[]),
            Some("Share is required".into())
        );
        assert_eq!(
            validate_server(&share("a/b"), &[]),
            Some("Share cannot contain '/'".into())
        );
        // A key login left over from SFTP does not matter for SMB.
        assert_eq!(
            validate_server(
                &ServerEntry {
                    auth: Auth::Key,
                    ..ok.clone()
                },
                &[]
            ),
            None
        );
        let f = fields_for(Smb);
        for k in [
            "name",
            "protocol",
            "host",
            "port",
            "user",
            "share",
            "kerberos",
            "savePassword",
            "remoteDir",
            "autoConnect",
        ] {
            assert!(f.contains(k), "{k}");
        }
        assert!(!fields_for(Sftp).contains("kerberos"));
        for k in [
            "auth",
            "keyPath",
            "legacyAlgorithms",
            "ftpPassive",
            "ftpEncoding",
            "localDir",
        ] {
            assert!(!f.contains(k), "{k}");
        }
        assert!(!fields_for(Sftp).contains("share"));
        assert!(!fields_for(Sftp).contains("autoConnect"));
    }

    fn vol(name: &str, path: &str, kind: VolumeKind, total: u64, free: u64) -> Volume {
        Volume {
            name: name.into(),
            path: path.into(),
            kind,
            total,
            free,
        }
    }

    #[test]
    fn merge_shares_a_mounted_share_replaces_its_volumes_row_in_the_managers_order() {
        let vols = [
            vol("Macintosh HD", "/", VolumeKind::Root, 100, 50),
            vol("~", "/Users/zb", VolumeKind::Home, 100, 50),
            vol("Data", "/Volumes/Data", VolumeKind::Network, 9, 3),
            vol("USB", "/Volumes/USB", VolumeKind::Volume, 8, 1),
        ];
        let shares = [
            SmbShare {
                name: "office".into(),
                mount: None,
                total: 0,
                free: 0,
            },
            SmbShare {
                name: "nas data".into(),
                mount: Some("/Volumes/Data".into()),
                total: 9,
                free: 3,
            },
        ];
        let m = merge_shares(&vols, &shares);
        let n: Vec<&str> = m.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(n, ["Macintosh HD", "~", "USB", "office", "nas data"]);
        assert_eq!(
            m[3],
            Drive {
                name: "office".into(),
                path: "smb://office/".into(),
                kind: VolumeKind::Network,
                total: 0,
                free: 0,
                smb: Some("office".into()),
                mounted: Some(false),
            }
        );
        assert_eq!(
            m[4],
            Drive {
                name: "nas data".into(),
                path: "/Volumes/Data".into(),
                kind: VolumeKind::Network,
                total: 9,
                free: 3,
                smb: Some("nas data".into()),
                mounted: Some(true),
            }
        );
        // No shares: volumes as they are.
        let plain = merge_shares(&vols, &[]);
        assert_eq!(plain.len(), 4);
        assert!(plain
            .iter()
            .zip(&vols)
            .all(|(d, v)| d.name == v.name && d.path == v.path && d.smb.is_none()));
    }

    #[test]
    fn server_drives_lists_saved_non_smb_servers_in_tree_order_and_marks_connected_ones() {
        let nodes = vec![
            srv("web", Protocol::Sftp),
            ServerNode::Folder {
                name: "Work".into(),
                children: vec![
                    srv("nas", Protocol::Smb),
                    srv("old", Protocol::Scp),
                    srv("files", Protocol::Ftps),
                ],
            },
        ];
        let conns = [ConnectionInfo {
            name: "old".into(),
            display: String::new(),
            root: "scp://old/".into(),
        }];
        let d = server_drives(&nodes, &conns);
        let rows: Vec<(&str, &str, bool)> = d
            .iter()
            .map(|x| (x.name.as_str(), x.path.as_str(), x.connected))
            .collect();
        assert_eq!(
            rows,
            [
                ("web", "sftp://web/", false),
                ("old", "scp://old/", true),
                ("files", "ftps://files/", false)
            ]
        );
        assert!(d.iter().all(|x| x.server == x.name));
    }

    #[test]
    fn server_target_follows_the_other_panel_and_remembers_each_server() {
        let web = ServerDrive {
            name: "web".into(),
            server: "web".into(),
            connected: true,
            path: "sftp://web/".into(),
        };
        let off = ServerDrive {
            connected: false,
            ..web.clone()
        };
        let last = HashMap::from([("sftp://web/".to_string(), "sftp://web/var/log".to_string())]);
        let empty = HashMap::new();
        let t = |d: &ServerDrive, here, other, last| {
            server_target(d, &TargetContext { here, other, last })
        };
        let s = |x: &str| Some(x.to_string());
        assert_eq!(t(&off, "/Users/x", "sftp://web/etc", &last), None);
        assert_eq!(
            t(&web, "/Users/x", "sftp://web/etc", &last),
            s("sftp://web/etc")
        );
        assert_eq!(
            t(&web, "sftp://web/tmp", "/Users/x", &last),
            s("sftp://web/")
        );
        assert_eq!(t(&web, "/Users/x", "/tmp", &last), s("sftp://web/var/log"));
        assert_eq!(t(&web, "/Users/x", "/tmp", &empty), s("sftp://web/"));
    }

    #[test]
    fn smb_host_label_bonjour_host_name_or_netbios_address_next_to_the_name() {
        let h = |n: &str, host: &str, a: Option<&str>| SmbHost {
            name: n.into(),
            host: host.into(),
            address: a.map(Into::into),
        };
        assert_eq!(smb_host_label(&h("studio", "studio", None)), "studio");
        assert_eq!(
            smb_host_label(&h("My NAS", "my-nas.local", None)),
            "My NAS (my-nas.local)"
        );
        assert_eq!(
            smb_host_label(&h("PC-ANA", "PC-ANA", Some("192.168.1.20"))),
            "PC-ANA (192.168.1.20)"
        );
    }

    #[test]
    fn saved_shares_on_finds_the_saved_smb_connections_of_a_network_computer() {
        let e = |name: &str, host: &str, protocol| {
            ServerNode::Server(ServerEntry {
                protocol,
                ..entry(name, host)
            })
        };
        let list = [
            e("music", "NAS.local", Protocol::Smb),
            e("web", "nas.local", Protocol::Sftp),
            e("pub", "10.0.0.5", Protocol::Smb),
            e("f", "kodi", Protocol::Smb),
            e("x", "other", Protocol::Smb),
        ];
        let n = |h: SmbHost| -> Vec<String> {
            saved_shares_on(&list, &h)
                .iter()
                .map(|x| x.name.clone())
                .collect()
        };
        let h = |n: &str, host: &str, a: Option<&str>| SmbHost {
            name: n.into(),
            host: host.into(),
            address: a.map(Into::into),
        };
        assert_eq!(n(h("nas", "nas.local", None)), ["music"]);
        assert_eq!(n(h("KODI", "KODI", Some("10.0.0.5"))), ["pub", "f"]);
        assert!(n(h("none", "none.local", None)).is_empty());
    }
}
