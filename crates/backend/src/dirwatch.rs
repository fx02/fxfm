//! Watches the local folder each panel shows (as TC does) and tells the UI when something in it
//! changed outside fxfm: a file created, renamed, deleted or written by another program.
//!
//! One `notify` watcher (FSEvents on macOS, inotify on Linux) watches at most two folders,
//! non-recursively. The UI debounces the `folder://changed` events and re-lists the panel.
//!
//! Everything that touches the disk (checking the folder, `watch`, `unwatch`) runs on one
//! worker thread, in the order the panels moved: a dead network mount can stall that thread
//! but never the app's main thread.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::host::HostCell;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;

/// A watched folder: as the panel shows it, as the file system reports it (FSEvents gives
/// real paths: `/private/tmp/x` for `/tmp/x`), and its inode, so a folder deleted and made
/// again under the same name is watched anew (inotify drops the old watch).
#[derive(Clone, Debug, PartialEq)]
struct Watched {
    shown: String,
    real: PathBuf,
    ino: u64,
}

type Folders = Arc<Mutex<[Option<Watched>; 2]>>;
/// Panel index and its new location.
type Request = (usize, Option<String>);

/// Requests to the worker: panel index and its new location.
#[derive(Default)]
pub struct PanelWatch {
    tx: Mutex<Option<Sender<Request>>>,
}

#[derive(Serialize, Clone)]
struct Changed {
    path: String,
}

/// The shown folders an event about `paths` concerns: an entry directly in a folder, or the
/// folder itself (renamed or deleted).
fn touched(folders: &[Option<Watched>; 2], paths: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in folders.iter().flatten() {
        let hit = paths
            .iter()
            .any(|p| p == &w.real || p.parent() == Some(w.real.as_path()));
        if hit && !out.contains(&w.shown) {
            out.push(w.shown.clone());
        }
    }
    out
}

fn side_index(side: &str) -> Option<usize> {
    match side {
        "left" => Some(0),
        "right" => Some(1),
        _ => None,
    }
}

/// What `location` should be watched as: a local folder only (not an archive, server or
/// results list).
fn resolve(location: Option<&str>) -> Option<Watched> {
    use std::os::unix::fs::MetadataExt;
    let p = location.filter(|p| p.starts_with('/'))?;
    let md = std::fs::metadata(p).ok().filter(|m| m.is_dir())?;
    Some(Watched {
        shown: p.to_string(),
        real: std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p)),
        ino: md.ino(),
    })
}

/// Watched real paths (with the inode watched) that must stop, and those to start, to go from
/// `active` to what the panels show. One watch per real path, however many panels or spellings
/// (`/tmp/a`, `/private/tmp/a`) show it; a folder made again (new inode) is watched anew.
fn plan(
    active: &HashMap<PathBuf, u64>,
    wanted: &[Option<Watched>; 2],
) -> (Vec<PathBuf>, Vec<(PathBuf, u64)>) {
    let mut desired: HashMap<PathBuf, u64> = HashMap::new();
    for w in wanted.iter().flatten() {
        desired.insert(w.real.clone(), w.ino);
    }
    let mut stop: Vec<PathBuf> = active
        .iter()
        .filter(|(p, ino)| desired.get(*p) != Some(*ino))
        .map(|(p, _)| p.clone())
        .collect();
    stop.sort();
    let mut start: Vec<(PathBuf, u64)> = desired
        .into_iter()
        .filter(|(p, ino)| active.get(p) != Some(ino))
        .collect();
    start.sort();
    (stop, start)
}

/// The worker: owns the watcher and applies the requests in order (only the newest per panel
/// when several are waiting), then makes the watches match both panels.
fn worker(host: HostCell, rx: Receiver<Request>) {
    let folders: Folders = Arc::default();
    let mut watcher: Option<RecommendedWatcher> = None;
    let mut wanted: [Option<Watched>; 2] = [None, None];
    let mut active: HashMap<PathBuf, u64> = HashMap::new();
    while let Ok(first) = rx.recv() {
        let mut latest: [Option<Option<String>>; 2] = [None, None];
        latest[first.0] = Some(first.1);
        for (side, loc) in rx.try_iter() {
            latest[side] = Some(loc);
        }
        for (side, loc) in latest.into_iter().enumerate() {
            if let Some(loc) = loc {
                wanted[side] = resolve(loc.as_deref());
            }
        }
        let (stop, start) = plan(&active, &wanted);
        for p in stop {
            if let Some(w) = watcher.as_mut() {
                let _ = w.unwatch(&p);
            }
            active.remove(&p);
        }
        for (p, ino) in start {
            if watcher.is_none() {
                match make_watcher(&host, &folders) {
                    Ok(w) => watcher = Some(w),
                    Err(e) => {
                        eprintln!("fxfm: folder watcher: {e}");
                        break;
                    }
                }
            }
            let w = watcher.as_mut().expect("made above");
            match w.watch(&p, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    active.insert(p, ino);
                }
                // The folder still works; it just is not refreshed by itself (a later visit
                // tries again, as it is not in `active`).
                Err(e) => eprintln!("fxfm: watching {}: {e}", p.display()),
            }
        }
        // The callback maps events to the panels whose folder really is watched.
        let mut f = folders.lock().unwrap_or_else(|e| e.into_inner());
        for (slot, w) in f.iter_mut().zip(&wanted) {
            *slot = w.clone().filter(|w| active.get(&w.real) == Some(&w.ino));
        }
    }
}

fn make_watcher(host: &HostCell, folders: &Folders) -> Result<RecommendedWatcher, String> {
    let folders = Arc::clone(folders);
    let host = host.clone();
    notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        // Reading is no change (Linux reports opens and reads).
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        let hits = touched(
            &folders.lock().unwrap_or_else(|e| e.into_inner()),
            &ev.paths,
        );
        for path in hits {
            if let Ok(v) = serde_json::to_value(Changed { path }) {
                host.emit_to("main", "folder://changed", v);
            }
        }
    })
    .map_err(|e| e.to_string())
}

impl PanelWatch {
    /// The UI's panel `side` ("left"/"right") moved to `location`; local folders are watched
    /// and changes go to the main window as `folder://changed`. Returns at once: the worker
    /// thread does the rest.
    pub fn watch_panel_folder(
        &self,
        host: &HostCell,
        side: &str,
        location: Option<String>,
    ) -> Result<(), String> {
        let i = side_index(side).ok_or_else(|| format!("unknown panel {side}"))?;
        let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        if tx.is_none() {
            let (s, rx) = channel();
            let host = host.clone();
            std::thread::Builder::new()
                .name("fxfm-dirwatch".into())
                .spawn(move || worker(host, rx))
                .map_err(|e| e.to_string())?;
            *tx = Some(s);
        }
        tx.as_ref()
            .expect("made above")
            .send((i, location))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(shown: &str, real: &str) -> Option<Watched> {
        Some(Watched {
            shown: shown.into(),
            real: real.into(),
            ino: 1,
        })
    }

    #[test]
    fn events_map_to_the_shown_folders() {
        let f = [w("/tmp/a", "/private/tmp/a"), w("/Users/x", "/Users/x")];
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(touched(&f, &[p("/private/tmp/a/new.txt")]), ["/tmp/a"]);
        // The folder itself renamed or deleted.
        assert_eq!(touched(&f, &[p("/private/tmp/a")]), ["/tmp/a"]);
        // Deeper inside: not shown in the panel.
        assert!(touched(&f, &[p("/private/tmp/a/sub/deep.txt")]).is_empty());
        // A rename from one shown folder to the other touches both.
        assert_eq!(
            touched(&f, &[p("/private/tmp/a/old"), p("/Users/x/new")]),
            ["/tmp/a", "/Users/x"]
        );
        // Both panels on the same folder: one event.
        let same = [w("/tmp/a", "/private/tmp/a"), w("/tmp/a", "/private/tmp/a")];
        assert_eq!(touched(&same, &[p("/private/tmp/a/n")]), ["/tmp/a"]);
        assert!(touched(&[None, None], &[p("/x")]).is_empty());
    }

    #[test]
    fn one_watch_per_folder_whatever_the_panels_do() {
        let ws = |shown: &str, real: &str, ino: u64| {
            Some(Watched {
                shown: shown.into(),
                real: real.into(),
                ino,
            })
        };
        let act = |v: &[(&str, u64)]| -> HashMap<PathBuf, u64> {
            v.iter().map(|(p, i)| (PathBuf::from(p), *i)).collect()
        };
        let pb = PathBuf::from;
        // Both panels on dist; dist deleted and made again: one fresh watch, nothing lost.
        let both = [ws("/d", "/d", 2), ws("/d", "/d", 2)];
        assert_eq!(
            plan(&act(&[("/d", 1)]), &both),
            (vec![pb("/d")], vec![(pb("/d"), 2)])
        );
        // Only one panel refreshed so far: the right slot decides for now (the other panel
        // refreshes on the same event and catches up); never two watches.
        let half = [ws("/d", "/d", 2), ws("/d", "/d", 1)];
        let (stop, start) = plan(&act(&[("/d", 1)]), &half);
        assert_eq!(stop.len(), start.len());
        // Same folder under two spellings: one watch, kept while either panel shows it.
        let two = [
            ws("/tmp/a", "/private/tmp/a", 5),
            ws("/private/tmp/a", "/private/tmp/a", 5),
        ];
        assert_eq!(
            plan(&act(&[]), &two),
            (vec![], vec![(pb("/private/tmp/a"), 5)])
        );
        let one_left = [None, ws("/private/tmp/a", "/private/tmp/a", 5)];
        assert_eq!(
            plan(&act(&[("/private/tmp/a", 5)]), &one_left),
            (vec![], vec![])
        );
        // Both panels leave: the watch stops.
        assert_eq!(
            plan(&act(&[("/private/tmp/a", 5)]), &[None, None]),
            (vec![pb("/private/tmp/a")], vec![])
        );
    }

    #[test]
    fn only_local_folders_are_watched_and_a_new_folder_differs() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("dist");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(d.path().join("f.zip"), b"x").unwrap();
        let s = dir.to_str().unwrap();
        let a = resolve(Some(s)).unwrap();
        assert_eq!(a.shown, s);
        assert!(resolve(Some(d.path().join("f.zip").to_str().unwrap())).is_none());
        assert!(resolve(Some("sftp://srv/x")).is_none());
        assert!(resolve(None).is_none());
        // Deleted and made again (rm -rf dist && mkdir dist): not the same watch any more.
        // A placeholder keeps the old inode from being reused at once.
        std::fs::rename(&dir, d.path().join("old")).unwrap();
        std::fs::create_dir(&dir).unwrap();
        assert_ne!(resolve(Some(s)).unwrap(), a);
    }
}
