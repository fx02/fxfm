//! The window's small menus (phase 6), as in `ui/app.js`: the drive menu (Alt+F1/F2, a click on
//! the drive box), the folder history (Alt+Down), the right-click menu (Shift+F10) and its
//! Open with list.
//!
//! The drive menu also has Network and the saved SFTP/SCP/FTP servers (phase 7).
//!
//! Delete on a mounted SMB share in the drive menu disconnects it.

use crate::app::App;
use crate::popup::{lines as to_lines, Line};
use fxfm_backend::openwith;
use fxfm_core::volumes::VolumeKind;
use fxfm_ui_model::archives::display_location;
use fxfm_ui_model::contextmenu::{context_menu_items, MenuItem};
use fxfm_ui_model::drives::disk_for;
use fxfm_ui_model::location::{archive_of, join_location, parse_remote, remote_root};
use fxfm_ui_model::servers::{server_drives, ConnectionInfo};

impl App {
    /// Where a menu opened from the keyboard goes: under the cursor row of side `i`.
    fn cursor_point(&self, i: usize) -> (f32, f32) {
        let (x, y, _, h) = self.list_rect(i);
        let p = self.panel_ref(i);
        let top = self.side_top(i);
        if self.thumbs(i) {
            // Under the cursor tile's picture, a little in from its left edge.
            let g = self.grid(i);
            let k = p.cursor.saturating_sub(top).min(g.page() - 1);
            return (
                x + (k % g.cols) as f32 * g.tile_w + 12.0,
                y + (k / g.cols + 1) as f32 * g.tile_h,
            );
        }
        let rows = ((h / self.row_h).floor() as usize).max(1);
        let row = p.cursor.saturating_sub(top).min(rows - 1);
        (x + 24.0, y + (row + 1) as f32 * self.row_h)
    }

    /// The drive menu of side `i` (TC Alt+F1 / Alt+F2): the drives, Network, then the saved
    /// SFTP/SCP/FTP servers (Ctrl+F order); the current one selected.
    pub(crate) fn drive_menu(&mut self, i: usize) {
        if self.dialogs.is_open() {
            return;
        }
        let at = self.combo_point(i);
        let here = self.panel_ref(i).location.clone();
        let drives = self.drives();
        let shares = drives.clone();
        let conns: Vec<ConnectionInfo> = fxfm_backend::remote::list_connections(&self.state)
            .into_iter()
            .map(|c| ConnectionInfo {
                name: c.name,
                display: c.display,
                root: c.root,
            })
            .collect();
        let servers = server_drives(
            &fxfm_backend::remote::servers_load(&self.state).nodes,
            &conns,
        );
        let sel = if let Some(root) = remote_root(&here) {
            servers
                .iter()
                .position(|s| s.path == root)
                .map_or(0, |k| drives.len() + 1 + k)
        } else {
            disk_for(&self.volumes, &here)
                .and_then(|d| drives.iter().position(|v| v.path == d.path))
                .or_else(|| {
                    drives
                        .iter()
                        .position(|v| v.kind == VolumeKind::Home && v.path == here)
                })
                .unwrap_or(0)
        };
        // The webview's tips: what picking a share or server does, and Delete on a share.
        let mut lines: Vec<Line> = drives
            .iter()
            .map(|v| {
                let l = Line::item(v.name.clone());
                match v.mounted {
                    _ if v.smb.is_none() => l,
                    Some(true) => l.tip(format!("{} (Delete: disconnect)", v.path)),
                    _ => l.tip("Not mounted: picking it mounts the share"),
                }
            })
            .collect();
        lines.push(
            Line::item("Network".to_string()).tip("Computers sharing files on the local network"),
        );
        lines.extend(servers.iter().map(|s| {
            Line::item(s.name.clone()).tip(if s.connected {
                "Connected"
            } else {
                "Not connected: picking it connects"
            })
        }));
        self.popup(at, lines, sel, move |app, path| {
            let k = path[0];
            app.set_active(i);
            if let Some(d) = drives.get(k) {
                app.pick_drive(i, d);
            } else if k == drives.len() {
                app.network_flow(i);
            } else if let Some(s) = servers.get(k - drives.len() - 1) {
                app.pick_server(i, s);
            }
        });
        self.popup_delete(
            shares
                .iter()
                .map(|v| v.smb.clone().filter(|_| v.mounted == Some(true)))
                .collect(),
        );
    }

    /// Alt+Down: the active panel's earlier folders, newest first.
    pub(crate) fn history_menu(&mut self) {
        let a = self.active;
        let back = self.panel_ref(a).back.clone();
        if back.is_empty() {
            self.show_message("No earlier folders".into());
            return;
        }
        let lines = back
            .iter()
            .rev()
            .map(|h| Line::item(display_location(&h.location, &self.archives, None)))
            .collect();
        let (x, y, _, _) = self.list_rect(a);
        let n = back.len();
        self.popup((x + 24.0, y), lines, 0, move |app, path| {
            app.go_back_to(a, n - 1 - path[0]);
        });
    }

    /// The right-click menu for entry `index` of side `i` (None: empty space), at `at` (None:
    /// under the cursor row). The marked entries when the row is one of them, else only it.
    pub(crate) fn context_menu(&mut self, i: usize, index: Option<usize>, at: Option<(f32, f32)>) {
        if self.dialogs.is_open() {
            return;
        }
        self.set_active(i);
        let p = self.panel_ref(i);
        let entry = index.and_then(|k| p.entries.get(k)).cloned();
        if let Some(e) = &entry {
            if !e.up && !p.marked.contains(&e.entry.name) && !p.marked.is_empty() {
                self.panel_mut(i).clear_marks();
            }
        }
        let p = self.panel_ref(i);
        let n = p.marked.len().max(1);
        let path = entry.as_ref().filter(|e| !e.up).map(|e| {
            e.path
                .clone()
                .unwrap_or_else(|| join_location(&p.location, &e.entry.name))
        });
        // Show in Finder needs a file on this computer (for an archive item: its archive).
        let local = path.as_deref().is_some_and(|p| parse_remote(p).is_none());
        let network = local
            && path.as_deref().is_some_and(|p| archive_of(p).is_none())
            && path.as_deref().is_some_and(|p| {
                disk_for(&self.volumes, p).is_some_and(|v| v.kind == VolumeKind::Network)
            });
        let off: Vec<&str> = self
            .settings
            .context_menu_off
            .iter()
            .map(String::as_str)
            .collect();
        let items = context_menu_items(entry.as_ref().map(|e| e.up), n, &off, local, network);
        let ids: Vec<Option<&'static str>> = items
            .iter()
            .map(|m| match m {
                MenuItem::Item(id, _) => Some(*id),
                MenuItem::Separator => None,
            })
            .collect();
        let lines: Vec<Line> = to_lines(
            items
                .into_iter()
                .map(|m| match m {
                    MenuItem::Item(_, label) => Some(label),
                    MenuItem::Separator => None,
                })
                .collect(),
        );
        let at = at.unwrap_or_else(|| self.cursor_point(i));
        self.popup(at, lines, 0, move |app, picked| {
            let Some(id) = ids[picked[0]] else {
                return;
            };
            let path = path.unwrap_or_default();
            match id {
                "open" => app.enter_side(i),
                // An archive or server item is copied out first, as Enter does.
                "open_with" => app.with_local_copy(i, path, false, move |app, local| {
                    app.open_with_menu(local, at)
                }),
                "quick_look" => {
                    app.with_local_copy(i, path, false, |app, local| app.quick_look(local))
                }
                "show_in_finder" => {
                    let shown = archive_of(&path).unwrap_or(path);
                    if let Err(e) = openwith::show_in_finder(&shown) {
                        app.show_message(format!(
                            "{}: {e}",
                            fxfm_ui_model::keys::SHOW_IN_FILE_MANAGER
                        ));
                    }
                }
                cmd => app.command(cmd),
            }
        });
    }

    /// Open with…: the apps the system offers for `path`, the default one first.
    fn open_with_menu(&mut self, path: String, at: (f32, f32)) {
        let p = path.clone();
        std::thread::spawn(move || {
            let apps = openwith::open_with_apps(&p);
            crate::app::later(move |app| {
                if app.dialogs.is_open() || app.popups.is_open() {
                    return;
                }
                if apps.is_empty() {
                    app.show_message("No application to open it with".into());
                    return;
                }
                let lines = apps
                    .iter()
                    .enumerate()
                    .map(|(k, a)| {
                        Line::item(if k == 0 {
                            format!("{} (default)", a.name)
                        } else {
                            a.name.clone()
                        })
                    })
                    .collect();
                app.popup(at, lines, 0, move |_, picked| {
                    let target = apps[picked[0]].path.clone();
                    let path = path.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = openwith::open_with(&path, &target) {
                            crate::app::later(move |app| {
                                app.show_error(format!("Open with: {e}"));
                            });
                        }
                    });
                });
            });
        });
    }

    /// Quick Look, else the default app.
    pub(crate) fn quick_look(&mut self, path: String) {
        std::thread::spawn(move || {
            let r = fxfm_backend::api::quick_look(&path);
            let r = match r {
                Ok(true) => Ok(()),
                Ok(false) => crate::app::open_default(&path),
                Err(e) => Err(e),
            };
            if let Err(e) = r {
                crate::app::later(move |app| app.show_error(format!("Quick Look: {e}")));
            }
        });
    }
}

impl App {
    /// Copy network path (Windows / Mac)…: a menu to copy the SMB addresses of the marked
    /// entries (or the one under the cursor) as Windows paths, Mac links or both.
    pub(crate) fn share_links_menu(&mut self) {
        let Some((_, paths, _)) = self.sources() else {
            return;
        };
        let a = self.active;
        let at = self.cursor_point(a);
        let local = paths
            .iter()
            .all(|p| p.starts_with('/') && archive_of(p).is_none());
        let n = paths.len();
        std::thread::spawn(move || {
            let links = if local {
                fxfm_backend::smb::share_links(&paths)
            } else {
                Vec::new()
            };
            crate::app::later(move |app| {
                let links: Option<Vec<_>> = links.into_iter().collect();
                let Some(links) = links.filter(|l| !l.is_empty()) else {
                    app.show_message(if n > 1 {
                        "Not all of them are on an SMB share".into()
                    } else {
                        "Not on an SMB share".into()
                    });
                    return;
                };
                if app.dialogs.is_open() || app.popups.is_open() {
                    return;
                }
                let one = links.len() == 1;
                let short = |s: &str| {
                    let c: Vec<char> = s.chars().collect();
                    if c.len() > 72 {
                        let head: String = c[..34].iter().collect();
                        let tail: String = c[c.len() - 37..].iter().collect();
                        format!("{head}…{tail}")
                    } else {
                        s.to_string()
                    }
                };
                let win: Vec<String> = links.iter().map(|l| l.windows.clone()).collect();
                let mac: Vec<String> = links.iter().map(|l| l.smb.clone()).collect();
                let both = links
                    .iter()
                    .map(|l| format!("Windows: {}\nMac: {}", l.windows, l.smb))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let lines = vec![
                    Line::item(if one {
                        format!("Windows: {}", short(&win[0]))
                    } else {
                        format!("Windows paths ({})", links.len())
                    }),
                    Line::item(if one {
                        format!("Mac: {}", short(&mac[0]))
                    } else {
                        format!("Mac links ({})", links.len())
                    }),
                    Line::item("Both (Windows and Mac)".to_string()),
                ];
                let texts = [
                    (win.join("\n"), "Windows path"),
                    (mac.join("\n"), "Mac link"),
                    (both, "network path"),
                ];
                app.popup(at, lines, 0, move |app, picked| {
                    let (text, what) = texts[picked[0]].clone();
                    let host = app.state.host.clone();
                    // The pasteboard is written on the UI thread through the host: not from it.
                    std::thread::spawn(move || {
                        fxfm_backend::clipboard::clipboard_write(&host, text, &[]);
                        crate::app::later(move |app| {
                            let s = if one { "" } else { "s" };
                            app.show_message(format!("Copied {what}{s} to the clipboard"));
                        });
                    });
                });
            });
        });
    }
}
