//! Ported from `ui/lib.mjs`: which drive a folder is on, and where picking a drive
//! takes a panel; Options -> Search changes.

use std::collections::HashMap;

use fxfm_core::config::{SearchSettings, SearchVolume, MAX_UNLOAD_SECS};
use fxfm_core::volumes::{Volume, VolumeKind};

use crate::location::{is_search_location, parse_remote};

/// The disk a local location is on: the longest volume path containing it, ignoring the home
/// shortcut (`VolumeKind::Home`), so `~/Desktop` is on "Macintosh HD". None on a server and for
/// the search results list.
pub fn disk_for<'a>(volumes: &'a [Volume], location: &str) -> Option<&'a Volume> {
    if location.is_empty() || parse_remote(location).is_some() || is_search_location(location) {
        return None;
    }
    let mut best: Option<&Volume> = None;
    for v in volumes {
        if v.kind == VolumeKind::Home {
            continue;
        }
        let p = v.path.as_str();
        let inside = p == "/" || location == p || location.starts_with(&format!("{p}/"));
        if inside && best.is_none_or(|b| p.len() > b.path.len()) {
            best = Some(v);
        }
    }
    best
}

/// What [`drive_target`] looks at.
#[derive(Debug, Clone, Copy)]
pub struct DriveContext<'a> {
    pub volumes: &'a [Volume],
    /// This panel's folder.
    pub here: &'a str,
    /// The other panel's folder.
    pub other: &'a str,
    /// Disk path -> the last location visited on it.
    pub last: &'a HashMap<String, String>,
}

/// Where picking drive `vol` takes a panel (TC: each drive keeps a current folder):
/// - the home shortcut always goes home;
/// - the other panel's folder when it is on that drive (and not where this panel already is);
/// - else the drive's root when this panel is already on it;
/// - else the last folder visited on it, else its root.
pub fn drive_target(vol: &Volume, c: &DriveContext) -> String {
    if vol.kind == VolumeKind::Home {
        return vol.path.clone();
    }
    if c.other != c.here && disk_for(c.volumes, c.other).is_some_and(|d| d.path == vol.path) {
        return c.other.to_string();
    }
    if disk_for(c.volumes, c.here).is_some_and(|d| d.path == vol.path) {
        return vol.path.clone();
    }
    c.last.get(&vol.path).unwrap_or(&vol.path).clone()
}

/// One Options -> Search change; the fields left None change nothing. The number fields are the
/// input's text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchChange {
    /// Some(None) = back to "never asked".
    pub index: Option<Option<bool>>,
    /// A volume's checkbox: its path and whether it is on (added when not listed).
    pub volume: Option<SearchVolume>,
    pub add_exclude: Option<String>,
    pub remove_exclude: Option<String>,
    pub archives: Option<bool>,
    pub network_archives: Option<bool>,
    /// Integer >= 1.
    pub gz_limit_mb: Option<String>,
    /// Integer >= 0, 0 = by hand.
    pub network_refresh_hours: Option<String>,
    /// Integer 0-60, 0 = keep the index in memory.
    pub unload_secs: Option<String>,
}

/// A whole number from an input's text (at least `min`), else None.
fn whole_number(text: &str, min: u64) -> Option<u64> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<u64>().ok().filter(|n| *n >= min)
}

/// The `search` part of the settings after one Options -> Search change (the input is not
/// modified). Invalid number text keeps the previous value.
pub fn search_settings_patch(settings: &SearchSettings, change: &SearchChange) -> SearchSettings {
    let mut s = settings.clone();
    if let Some(index) = change.index {
        s.index = index;
    }
    if let Some(v) = &change.volume {
        match s.volumes.iter_mut().find(|x| x.path == v.path) {
            Some(x) => x.enabled = v.enabled,
            None => s.volumes.push(v.clone()),
        }
    }
    if let Some(p) = change.add_exclude.as_ref().filter(|p| !p.is_empty()) {
        if !s.exclude.contains(p) {
            s.exclude.push(p.clone());
        }
    }
    if let Some(p) = change.remove_exclude.as_ref().filter(|p| !p.is_empty()) {
        s.exclude.retain(|x| x != p);
    }
    if let Some(a) = change.archives {
        s.archives = a;
    }
    if let Some(a) = change.network_archives {
        s.network_archives = a;
    }
    if let Some(t) = &change.gz_limit_mb {
        s.gz_limit_mb = whole_number(t, 1).unwrap_or(s.gz_limit_mb);
    }
    if let Some(t) = &change.network_refresh_hours {
        if let Some(n) = whole_number(t, 0).and_then(|n| u32::try_from(n).ok()) {
            s.network_refresh_hours = n;
        }
    }
    if let Some(t) = &change.unload_secs {
        if let Some(n) = whole_number(t, 0).filter(|n| *n <= u64::from(MAX_UNLOAD_SECS)) {
            s.unload_secs = n as u32;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(name: &str, path: &str, kind: VolumeKind) -> Volume {
        Volume {
            name: name.into(),
            path: path.into(),
            kind,
            total: 0,
            free: 0,
        }
    }
    fn vols() -> Vec<Volume> {
        vec![
            vol("Macintosh HD", "/", VolumeKind::Root),
            vol("~", "/Users/x", VolumeKind::Home),
            vol("USB", "/Volumes/USB", VolumeKind::Volume),
        ]
    }

    #[test]
    fn drive_target_follows_the_other_panel_and_remembers_each_drive() {
        let vols = vols();
        let (hd, home, usb) = (&vols[0], &vols[1], &vols[2]);
        assert_eq!(disk_for(&vols, "/Users/x/Desktop").unwrap().path, "/");
        assert_eq!(
            disk_for(&vols, "/Volumes/USB/a").unwrap().path,
            "/Volumes/USB"
        );
        assert_eq!(disk_for(&vols, "sftp://m/var"), None);
        let mut last = HashMap::new();
        let t = |vol: &Volume, here, other, last: &HashMap<String, String>| {
            drive_target(
                vol,
                &DriveContext {
                    volumes: &vols,
                    here,
                    other,
                    last,
                },
            )
        };
        // Panel on USB, other panel on the Desktop: Macintosh HD goes to the Desktop.
        assert_eq!(
            t(hd, "/Volumes/USB/a", "/Users/x/Desktop", &last),
            "/Users/x/Desktop"
        );
        // Other panel elsewhere: the last folder visited on that drive, else its root.
        last.insert("/".to_string(), "/Users/x/Projects".to_string());
        assert_eq!(
            t(hd, "/Volumes/USB/a", "/Volumes/USB/b", &last),
            "/Users/x/Projects"
        );
        assert_eq!(
            t(usb, "/Users/x", "/Users/x/Desktop", &last),
            "/Volumes/USB"
        );
        // Already on that drive (e.g. in the home folder): still the other panel's folder there.
        assert_eq!(
            t(hd, "/Users/x", "/Users/x/Desktop", &last),
            "/Users/x/Desktop"
        );
        // Already on that drive, other panel elsewhere or in the same folder: the drive's root.
        assert_eq!(t(hd, "/Users/x", "/Volumes/USB", &last), "/");
        assert_eq!(t(hd, "/Users/x", "/Users/x", &last), "/");
        // The home shortcut always goes home.
        assert_eq!(
            t(home, "/Volumes/USB/a", "/Users/x/Desktop", &last),
            "/Users/x"
        );
    }

    #[test]
    fn disk_for_results_location_is_on_no_disk() {
        let v = vec![
            vol("", "/", VolumeKind::Root),
            vol("", "/Users/x", VolumeKind::Home),
        ];
        assert_eq!(disk_for(&v, crate::location::SEARCH_LOCATION), None);
        assert_eq!(disk_for(&v, "/Users/x/a").unwrap().path, "/");
    }

    fn vp(path: &str, enabled: bool) -> SearchVolume {
        SearchVolume {
            path: path.into(),
            enabled,
        }
    }
    fn change() -> SearchChange {
        SearchChange::default()
    }

    #[test]
    fn patch_volume_added_then_updated() {
        let s = SearchSettings::default();
        let a = search_settings_patch(
            &s,
            &SearchChange {
                volume: Some(vp("/Volumes/A", true)),
                ..change()
            },
        );
        assert_eq!(a.volumes, vec![vp("/Volumes/A", true)]);
        assert!(s.volumes.is_empty()); // the input is not changed
        let b = search_settings_patch(
            &a,
            &SearchChange {
                volume: Some(vp("/Volumes/A", false)),
                ..change()
            },
        );
        assert_eq!(b.volumes, vec![vp("/Volumes/A", false)]);
    }

    #[test]
    fn patch_gz_limit() {
        let s = SearchSettings::default();
        let g = |t: &str| {
            search_settings_patch(
                &s,
                &SearchChange {
                    gz_limit_mb: Some(t.into()),
                    ..change()
                },
            )
            .gz_limit_mb
        };
        assert_eq!(g("abc"), 500);
        assert_eq!(g("0"), 500);
        assert_eq!(g(""), 500);
        assert_eq!(g("250"), 250);
    }

    #[test]
    fn patch_hours_and_unload_secs() {
        let s = SearchSettings::default();
        let h = |t: &str| {
            search_settings_patch(
                &s,
                &SearchChange {
                    network_refresh_hours: Some(t.into()),
                    ..change()
                },
            )
            .network_refresh_hours
        };
        assert_eq!(h("0"), 0);
        assert_eq!(h("6"), 6);
        assert_eq!(h("-1"), 24);
        assert_eq!(h("x"), 24);
        // Seconds the index stays in memory after Find files closes: 0-60, 0 = always loaded.
        let u = |t: &str| {
            search_settings_patch(
                &s,
                &SearchChange {
                    unload_secs: Some(t.into()),
                    ..change()
                },
            )
            .unload_secs
        };
        assert_eq!(search_settings_patch(&s, &change()).unload_secs, 5);
        assert_eq!(u("0"), 0);
        assert_eq!(u("60"), 60);
        assert_eq!(u("61"), 5);
        assert_eq!(u("-1"), 5);
    }

    #[test]
    fn patch_excludes_flags_and_index() {
        let mut s = SearchSettings {
            exclude: vec!["/a".into()],
            ..Default::default()
        };
        s = search_settings_patch(
            &s,
            &SearchChange {
                add_exclude: Some("/b".into()),
                ..change()
            },
        );
        s = search_settings_patch(
            &s,
            &SearchChange {
                add_exclude: Some("/a".into()),
                ..change()
            },
        );
        assert_eq!(s.exclude, vec!["/a", "/b"]);
        s = search_settings_patch(
            &s,
            &SearchChange {
                remove_exclude: Some("/a".into()),
                ..change()
            },
        );
        assert_eq!(s.exclude, vec!["/b"]);
        assert!(
            search_settings_patch(
                &s,
                &SearchChange {
                    archives: Some(true),
                    ..change()
                }
            )
            .archives
        );
        assert!(
            search_settings_patch(
                &s,
                &SearchChange {
                    network_archives: Some(true),
                    ..change()
                }
            )
            .network_archives
        );
        assert_eq!(
            search_settings_patch(
                &s,
                &SearchChange {
                    index: Some(Some(false)),
                    ..change()
                }
            )
            .index,
            Some(false)
        );
    }
}
