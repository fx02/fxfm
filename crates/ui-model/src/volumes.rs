//! Volumes of the search index and how results relate to them (`ui/lib.mjs`: staleVolume,
//! volumeOf, volumeName, parseMountSource, smbServerForVolume, volumeMounted, missingAction,
//! mountedAt).

use fxfm_core::servers::{Protocol, ServerNode};
use serde::{Deserialize, Serialize};

use crate::results::SearchStatus;

/// What kind of volume a `search_status` volume is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum VolKind {
    /// The startup disk.
    Startup,
    /// Another local volume.
    #[default]
    Local,
    /// A network volume.
    Network,
}

/// One volume of a `search_status` answer (same fields and names as the backend's `VolStatus`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VolStatus {
    /// Mount point.
    pub path: String,
    pub name: String,
    pub kind: VolKind,
    pub enabled: bool,
    pub mounted: bool,
    pub entries: u64,
    /// Unix seconds of the last scan; 0 = never.
    pub refreshed: i64,
    /// "building" | "ready" | "stale" | "off"
    pub state: String,
    /// `mntfrom` of a network volume (`//user@host/share`), also while it is not mounted.
    pub source: Option<String>,
}

/// The stale volume the status line names: its name and when it was last refreshed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleVolume {
    pub name: String,
    pub date: String,
}

/// "dd.MM.yyyy HH:mm" in the system zone, or in UTC.
pub(crate) fn format_date(unix_secs: i64, utc: bool) -> String {
    let off = if utc {
        0
    } else {
        crate::listing::local_utc_offset(unix_secs)
    };
    crate::listing::format_date(unix_secs, off)
}

/// The first enabled, unmounted volume of a `search_status` answer, or None. `utc`: show its
/// date in UTC instead of the system zone.
pub fn stale_volume(status: Option<&SearchStatus>, utc: bool) -> Option<StaleVolume> {
    let v = status?.volumes.iter().find(|x| x.enabled && !x.mounted)?;
    Some(StaleVolume {
        name: v.name.clone(),
        date: if v.refreshed > 0 {
            format_date(v.refreshed, utc)
        } else {
            "never".to_string()
        },
    })
}

/// True for "/Volumes/<x>..." (another volume's path, never the startup disk's).
fn on_other_volume(path: &str) -> bool {
    path.strip_prefix("/Volumes/")
        .is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
}

/// The `search_status` volume holding `path` (the longest prefix), or None. "/" holds everything
/// but /Volumes/<x> (the startup index excludes /Volumes; such a path is another volume's).
pub fn volume_of<'a>(path: &str, volumes: &'a [VolStatus]) -> Option<&'a VolStatus> {
    let mut best: Option<&VolStatus> = None;
    let other = on_other_volume(path);
    for v in volumes {
        let inside = if v.path == "/" {
            !other
        } else {
            path == v.path
                || path
                    .strip_prefix(&v.path)
                    .is_some_and(|r| r.starts_with('/'))
        };
        if inside && best.is_none_or(|b| v.path.len() > b.path.len()) {
            best = Some(v);
        }
    }
    best
}

/// Name of the volume of `path` for messages: `vol.name`, else the /Volumes/<name> component.
pub fn volume_name(path: &str, vol: Option<&VolStatus>) -> String {
    if let Some(v) = vol.filter(|v| !v.name.is_empty()) {
        return v.name.clone();
    }
    match path.strip_prefix("/Volumes/") {
        Some(r) if !r.is_empty() && !r.starts_with('/') => r.split('/').next().unwrap().to_string(),
        _ => "/".to_string(),
    }
}

/// Host and share of an SMB mount source, both lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountSource {
    pub host: String,
    pub share: String,
}

/// `host[:port]/share[/]` after the optional user info; (host, share) or None.
fn mount_tail(s: &str) -> Option<(&str, &str)> {
    let host_end = s.find(['/', ':']).unwrap_or(s.len());
    let host = &s[..host_end];
    if host.is_empty() {
        return None;
    }
    let mut rest = &s[host_end..];
    if let Some(p) = rest.strip_prefix(':') {
        let digits = p.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &p[digits..];
    }
    let share_part = rest.strip_prefix('/')?;
    let share_end = share_part.find('/').unwrap_or(share_part.len());
    let share = &share_part[..share_end];
    if share.is_empty() || !(share_part[share_end..].is_empty() || &share_part[share_end..] == "/")
    {
        return None;
    }
    Some((host, share))
}

/// `decodeURIComponent`: None on a malformed escape or invalid UTF-8.
fn percent_decode(s: &str) -> Option<String> {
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

/// {host, share} of an SMB `mntfrom` ("//[DOMAIN;][user@]host[:port]/share", the share
/// percent-encoded), lower case; None for anything else.
pub fn parse_mount_source(source: Option<&str>) -> Option<MountSource> {
    let rest = source?.strip_prefix("//")?;
    // The user info is up to the first "@" when no "/" comes before it.
    let with_user = rest
        .find(['@', '/'])
        .filter(|&i| rest.as_bytes()[i] == b'@')
        .and_then(|i| mount_tail(&rest[i + 1..]));
    let (host, share) = with_user.or_else(|| mount_tail(rest))?;
    let share = percent_decode(share).unwrap_or_else(|| share.to_string());
    Some(MountSource {
        host: host.to_lowercase(),
        share: share.to_lowercase(),
    })
}

/// First SMB server (pre-order, the connection manager's order) whose entry satisfies `pred`.
fn find_smb(
    nodes: &[ServerNode],
    pred: &dyn Fn(&fxfm_core::servers::ServerEntry) -> bool,
) -> Option<String> {
    for n in nodes {
        match n {
            ServerNode::Folder { children, .. } => {
                if let Some(f) = find_smb(children, pred) {
                    return Some(f);
                }
            }
            ServerNode::Server(e) if e.protocol == Protocol::Smb && pred(e) => {
                return Some(e.name.clone())
            }
            ServerNode::Server(_) => {}
        }
    }
    None
}

/// The saved SMB entry (its name, for `connectFlow`) that mounts the network volume `vol`, or
/// None. When the volume's `source` (mntfrom) is known, an entry with the same host and share
/// wins, so a share mounted under another name is still found. Otherwise macOS mounts a share
/// at /Volumes/<share>, or /Volumes/<share>-N when that name is taken, so the mount point's
/// last component is compared with each entry's `share`, ignoring case. The first match in the
/// connection manager's order wins.
pub fn smb_server_for_volume(vol: Option<&VolStatus>, nodes: &[ServerNode]) -> Option<String> {
    let vol = vol.filter(|v| v.kind == VolKind::Network)?;
    let src = parse_mount_source(vol.source.as_deref());
    let share_of = |n: &fxfm_core::servers::ServerEntry| n.share.trim().to_lowercase();
    if let Some(s) = &src {
        let by_host = find_smb(nodes, &|n| {
            n.host.trim().to_lowercase() == s.host && share_of(n) == s.share
        });
        if by_host.is_some() {
            return by_host;
        }
    }
    let base = vol.path.rsplit('/').next().unwrap_or("").to_lowercase();
    // `base` without a trailing "-N".
    let digits = base.bytes().rev().take_while(u8::is_ascii_digit).count();
    let stripped = match base[..base.len() - digits].strip_suffix('-') {
        Some(s) if digits > 0 => s.to_string(),
        _ => base.clone(),
    };
    let passes = [src.map(|s| s.share).unwrap_or_default(), base, stripped];
    for pass in passes {
        if pass.is_empty() {
            continue;
        }
        if let Some(found) = find_smb(nodes, &|n| share_of(n) == pass) {
            return Some(found);
        }
    }
    None
}

/// Whether the volume holding `path` is mounted now (`search_status` volumes). A path that no
/// listed volume holds (an ejected /Volumes/<x>) is not mounted.
pub fn volume_mounted(path: &str, volumes: &[VolStatus]) -> bool {
    volume_of(path, volumes).is_some_and(|v| v.mounted)
}

/// What Enter on a result does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingAction {
    /// The folder lists and has the file: go there.
    Go,
    /// The file is really gone: drop the result.
    Forget,
    /// The volume went away after the search: offer to mount it (its index entries stay).
    Mount,
}

/// What Enter does after listing the result's folder: `Go` when it is there; otherwise `Forget`
/// only when its volume is still mounted (the file is really gone), else `Mount`.
pub fn missing_action(list_ok: bool, found: bool, volume_mounted: bool) -> MissingAction {
    if list_ok && found {
        MissingAction::Go
    } else if volume_mounted {
        MissingAction::Forget
    } else {
        MissingAction::Mount
    }
}

/// True when a share mounted at `location` (`connectFlow`'s answer) is the volume `vol_path`.
pub fn mounted_at(location: &str, vol_path: &str) -> bool {
    location == vol_path
        || location
            .strip_prefix(vol_path)
            .is_some_and(|r| r.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::servers::ServerEntry;

    fn vol(path: &str, name: &str) -> VolStatus {
        VolStatus {
            path: path.into(),
            name: name.into(),
            mounted: true,
            ..Default::default()
        }
    }

    fn srv(name: &str, protocol: Protocol, host: &str, share: &str) -> ServerNode {
        ServerNode::Server(ServerEntry {
            name: name.into(),
            protocol,
            host: host.into(),
            share: share.into(),
            ..Default::default()
        })
    }

    fn net(path: &str, source: Option<&str>) -> VolStatus {
        VolStatus {
            path: path.into(),
            kind: VolKind::Network,
            source: source.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn stale_volume_picks_an_enabled_unmounted_volume() {
        let mk = |path: &str, name: &str, kind, enabled, mounted, refreshed| VolStatus {
            path: path.into(),
            name: name.into(),
            kind,
            enabled,
            mounted,
            refreshed,
            ..Default::default()
        };
        let mut status = SearchStatus {
            volumes: vec![
                mk("/", "Macintosh HD", VolKind::Startup, true, true, 1),
                mk("/Volumes/Off", "Off", VolKind::Network, false, false, 1),
                mk("/Volumes/Data", "Data", VolKind::Network, true, false, 0),
            ],
            ..Default::default()
        };
        let data = |date: &str| StaleVolume {
            name: "Data".into(),
            date: date.into(),
        };
        assert_eq!(stale_volume(Some(&status), true), Some(data("never")));
        status.volumes[2].refreshed = 1762000000;
        assert_eq!(
            stale_volume(Some(&status), true),
            Some(data(&format_date(1762000000, true)))
        );
        assert_eq!(format_date(1762000000, true), "01.11.2025 12:26");
        let only_first = SearchStatus {
            volumes: vec![status.volumes[0].clone()],
            ..Default::default()
        };
        assert_eq!(stale_volume(Some(&only_first), false), None);
        assert_eq!(stale_volume(None, false), None);
    }

    #[test]
    fn volume_of_picks_the_longest_volume_prefix() {
        let vols = [
            vol("/", "HD"),
            vol("/Volumes/Data", "Data"),
            vol("/Volumes/Data2", "Data2"),
        ];
        let name = |p: &str, v: &[VolStatus]| volume_of(p, v).map(|x| x.name.clone());
        assert_eq!(name("/Volumes/Data/a/b", &vols).as_deref(), Some("Data"));
        assert_eq!(name("/Volumes/Data2/a", &vols).as_deref(), Some("Data2"));
        assert_eq!(name("/Users/x/a", &vols).as_deref(), Some("HD"));
        assert_eq!(
            name("/Volumes/Gone/a", &[vol("/Volumes/Data", "Data")]),
            None
        );
        // The startup disk does not hold /Volumes.
        assert_eq!(name("/Volumes/Gone/a", &vols), None);
    }

    #[test]
    fn volume_name_falls_back_to_the_volumes_component() {
        assert_eq!(volume_name("/Volumes/Gone/a/b", None), "Gone");
        assert_eq!(volume_name("/x/a", Some(&vol("/", "HD"))), "HD");
        assert_eq!(volume_name("/x/a", None), "/");
    }

    #[test]
    fn smb_server_for_volume_matches_a_saved_smb_share_by_mount_name() {
        let nodes = vec![
            srv("web", Protocol::Sftp, "", ""),
            ServerNode::Folder {
                name: "Home".into(),
                children: vec![
                    srv("NAS data", Protocol::Smb, "", "Data"),
                    srv("NAS media", Protocol::Smb, "", "media"),
                ],
            },
        ];
        let f = |p: &str| smb_server_for_volume(Some(&net(p, None)), &nodes);
        assert_eq!(f("/Volumes/Data").as_deref(), Some("NAS data"));
        assert_eq!(f("/Volumes/MEDIA").as_deref(), Some("NAS media"));
        assert_eq!(f("/Volumes/Data-1").as_deref(), Some("NAS data"));
        assert_eq!(f("/Volumes/web"), None);
        let local = VolStatus {
            path: "/Volumes/Data".into(),
            ..Default::default()
        };
        assert_eq!(smb_server_for_volume(Some(&local), &nodes), None);
        assert_eq!(smb_server_for_volume(None, &nodes), None);
    }

    #[test]
    fn smb_server_for_volume_prefers_the_mount_sources_host_and_share() {
        let nodes = vec![
            srv("Old NAS", Protocol::Smb, "old.example.com", "Data"),
            srv("NAS", Protocol::Smb, "nas.example.com", "Data"),
            srv("Media", Protocol::Smb, "nas.example.com", "My Media"),
        ];
        let f = |p: &str, s: Option<&str>| smb_server_for_volume(Some(&net(p, s)), &nodes);
        assert_eq!(
            f("/Volumes/Data", Some("//joe@NAS.example.com/Data")).as_deref(),
            Some("NAS")
        );
        // Mounted under another name: the source still finds it.
        assert_eq!(
            f(
                "/Volumes/x",
                Some("//DOMAIN;joe@nas.example.com:445/My%20Media")
            )
            .as_deref(),
            Some("Media")
        );
        // Unknown host: the share name decides (first in order).
        assert_eq!(
            f("/Volumes/y", Some("//other.example.com/data")).as_deref(),
            Some("Old NAS")
        );
        assert_eq!(f("/Volumes/Data", None).as_deref(), Some("Old NAS"));
        assert_eq!(
            parse_mount_source(Some("//h/s")),
            Some(MountSource {
                host: "h".into(),
                share: "s".into()
            })
        );
        assert_eq!(parse_mount_source(Some("/dev/disk3s1")), None);
        assert_eq!(parse_mount_source(Some("//h/s/sub")), None);
        assert_eq!(parse_mount_source(None), None);
    }

    #[test]
    fn mounted_at_the_share_must_come_back_where_the_index_has_it() {
        assert!(mounted_at("/Volumes/Data", "/Volumes/Data"));
        assert!(mounted_at("/Volumes/Data/sub", "/Volumes/Data"));
        assert!(!mounted_at("/Volumes/Data-1", "/Volumes/Data"));
    }

    #[test]
    fn missing_action_is_forgotten_only_on_a_mounted_volume() {
        use MissingAction::*;
        assert_eq!(missing_action(true, true, true), Go);
        assert_eq!(missing_action(true, false, true), Forget);
        assert_eq!(missing_action(false, false, true), Forget);
        // The volume was ejected after the search: never forget, offer the mount instead.
        assert_eq!(missing_action(false, false, false), Mount);
        assert_eq!(missing_action(true, false, false), Mount);
    }

    #[test]
    fn volume_mounted_a_volumes_path_the_status_does_not_list_is_not_mounted() {
        let mut net = vol("/Volumes/Net", "Net");
        net.mounted = false;
        let vols = [vol("/", "HD"), vol("/Volumes/Data", "Data"), net];
        assert!(volume_mounted("/Users/x/a", &vols));
        assert!(volume_mounted("/Volumes/Data/a", &vols));
        assert!(!volume_mounted("/Volumes/Net/a", &vols));
        assert!(!volume_mounted("/Volumes/Ejected/a", &vols));
        assert!(!volume_mounted("/Volumes/Ejected/a", &[]));
    }
}
