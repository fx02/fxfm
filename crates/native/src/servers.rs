//! Server connections in the panels (phase 7), as the webview's `ui/servers.js`: SMB shares
//! mounted at start and unmounted on Disconnect, Ctrl+Shift+F, "Connection lost" with Reconnect,
//! and servers connected before a job or a hotlist item uses them.

use crate::app::App;
use crate::connect::ConnectOpts;
use crate::dialog::{Btn, Spec};
use fxfm_backend::remote::{self, ConnectReply, ConnectRequest};
use fxfm_core::servers::Protocol;
use fxfm_ui_model::location::{on_root, parse_remote, remote_root};
use fxfm_ui_model::remote::lost_to_show;

fn inside(loc: &str, mount: &str) -> bool {
    loc == mount || loc.starts_with(&format!("{mount}/"))
}

impl App {
    /// Unmounts the saved SMB share `name` (never forced); panels inside it go home. True when
    /// it was unmounted; a busy share shows the system's text.
    pub(crate) fn disconnect_share(&mut self, name: &str) -> bool {
        // The panels inside the share are taken before unmounting: the volume watcher may move
        // them before the unmount returns.
        let share = remote::smb_shares(&self.state)
            .into_iter()
            .find(|s| s.name == name)
            .and_then(|s| s.mount);
        let affected: Vec<usize> = (0..2)
            .filter(|&i| {
                share
                    .as_deref()
                    .is_some_and(|m| inside(&self.panel_ref(i).location, m))
            })
            .collect();
        let mount = match remote::smb_unmount(&self.state, name) {
            Ok(m) => m,
            Err(e) => {
                self.message("Disconnect", &e);
                return false;
            }
        };
        let home = self.home.clone();
        for i in 0..2 {
            if affected.contains(&i) || inside(&self.panel_ref(i).location, &mount) {
                self.go(i, &home, None);
            }
        }
        self.refresh_volumes();
        self.show_message(format!("Disconnected {name}"));
        true
    }

    /// Ctrl+Shift+F: closes the active panel's connection; its panels go to the server's local
    /// folder or home. On a mounted share: unmounts it.
    pub(crate) fn disconnect_active(&mut self) {
        let loc = self.panel_ref(self.active).location.clone();
        // Inside the copy of a server archive counts as being on that server.
        let Some(server) = self.server_of(&loc) else {
            let share = remote::smb_shares(&self.state)
                .into_iter()
                .find(|s| s.mount.as_deref().is_some_and(|m| inside(&loc, m)));
            match share {
                Some(s) => {
                    self.disconnect_share(&s.name);
                }
                None => self.show_message(
                    "Disconnect: this panel is not on a server or a mounted share".into(),
                ),
            }
            return;
        };
        let local = remote::servers_load(&self.state)
            .find_by_name(&server)
            .and_then(|e| e.local_dir.clone());
        // Taken before the disconnect: it deletes the copies the panels may be inside.
        let affected: Vec<usize> = (0..2)
            .filter(|&i| self.server_of(&self.panel_ref(i).location).as_deref() == Some(&server))
            .collect();
        // A job still running on it may report this name as lost: that is no news to the user.
        self.closed_on_purpose.insert(server.clone());
        remote::disconnect(&self.state, &server);
        self.forget_archives(&server);
        let to = local.unwrap_or_else(|| self.home.clone());
        for i in affected {
            self.go(i, &to, None);
        }
        self.show_message(format!("Disconnected from {server}"));
    }

    /// At start: mounts the saved SMB shares marked "Connect at startup" (saved passwords only,
    /// never asks), on a worker thread.
    pub(crate) fn auto_connect_shares(&mut self) {
        let entries: Vec<String> = remote::servers_load(&self.state)
            .all()
            .into_iter()
            .filter(|e| e.protocol == Protocol::Smb && e.auto_connect)
            .map(|e| e.name.clone())
            .collect();
        if entries.is_empty() {
            return;
        }
        let state = self.state.clone();
        std::thread::spawn(move || {
            let mut failed = Vec::new();
            let mut mounted = 0;
            for name in entries {
                let req = ConnectRequest {
                    server: Some(name.clone()),
                    ..Default::default()
                };
                match remote::connect(&state, &req) {
                    Ok(ConnectReply::Connected { .. }) => mounted += 1,
                    Ok(ConnectReply::NeedMaster { .. }) => {
                        failed.push(format!("{name} (the password vault is locked)"))
                    }
                    Ok(_) => failed.push(format!("{name} (no saved password)")),
                    Err(e) => failed.push(format!("{name} ({e})")),
                }
            }
            crate::app::later(move |app| {
                if mounted > 0 {
                    app.refresh_volumes();
                }
                if !failed.is_empty() {
                    app.show_error(format!("Not connected at startup: {}", failed.join(", ")));
                }
            });
        });
    }

    /// `connections://changed`: the connections `lost` died. One "Connection lost" question
    /// per server.
    pub(crate) fn servers_lost(&mut self, lost: &[String]) {
        for name in lost_to_show(lost, &self.closed_on_purpose) {
            if !self.lost_open.insert(name.clone()) {
                continue;
            }
            self.lost_dialog(name);
        }
    }

    fn lost_dialog(&mut self, name: String) {
        let spec = Spec::new(
            "Connection lost",
            vec![format!("Connection to {name} lost")],
            vec![
                Btn::new("Reconnect", Some("reconnect")),
                Btn::new("Close", None),
            ],
        );
        self.ask(spec, move |app, a| {
            if a.value.is_none() {
                app.lost_open.remove(&name);
                app.closed_on_purpose.insert(name.clone());
                let affected: Vec<usize> = (0..2)
                    .filter(|&i| {
                        app.server_of(&app.panel_ref(i).location).as_deref() == Some(&name)
                    })
                    .collect();
                // Also removes the temporary copies of its files.
                remote::disconnect(&app.state, &name);
                app.forget_archives(&name);
                let home = app.home.clone();
                for i in affected {
                    app.go(i, &home, None);
                }
                return;
            }
            let req = ConnectRequest {
                server: Some(name.clone()),
                ..Default::default()
            };
            let opts = ConnectOpts {
                navigate: false,
                ..Default::default()
            };
            app.connect_flow(req, opts, move |app, at| {
                let Some(at) = at else {
                    // A cancelled or failed reconnect asks again.
                    return app.lost_dialog(name);
                };
                app.lost_open.remove(&name);
                app.closed_on_purpose.remove(&name);
                let root = remote_root(&at).unwrap_or(at);
                for i in 0..2 {
                    let loc = app.panel_ref(i).location.clone();
                    if parse_remote(&loc).is_some_and(|p| p.server == name) {
                        let cursor = app
                            .panel_ref(i)
                            .cursor_entry()
                            .filter(|e| !e.up)
                            .map(|e| e.entry.name.clone());
                        app.go(i, &on_root(&root, &loc), cursor);
                    }
                }
                app.show_message(format!("Reconnected to {name}"));
            });
        });
    }

    /// Connects every server in `servers` that is not connected (no navigation), then `then`
    /// (true: all connected; false: one was cancelled or failed, the caller must not go on).
    pub(crate) fn connect_servers(
        &mut self,
        mut servers: Vec<String>,
        then: impl FnOnce(&mut App, bool) + 'static,
    ) {
        let open: Vec<String> = remote::list_connections(&self.state)
            .into_iter()
            .map(|c| c.name)
            .collect();
        servers.retain(|s| !open.contains(s));
        let Some(name) = servers.first().cloned() else {
            return then(self, true);
        };
        let req = ConnectRequest {
            server: Some(name.clone()),
            ..Default::default()
        };
        let opts = ConnectOpts {
            navigate: false,
            ..Default::default()
        };
        self.connect_flow(req, opts, move |app, at| {
            if at.is_none() {
                app.show_error(format!("Not connected to {name}"));
                return then(app, false);
            }
            app.closed_on_purpose.remove(&name);
            app.connect_servers(servers, then);
        });
    }

    /// A server location on its open connection, after connecting when it is not open; local
    /// paths as they are. `then` gets None when connecting was cancelled or failed.
    pub(crate) fn resolve_location(
        &mut self,
        loc: String,
        then: impl FnOnce(&mut App, Option<String>) + 'static,
    ) {
        let Some(r) = parse_remote(&loc) else {
            return then(self, Some(loc));
        };
        if let Some(c) = remote::list_connections(&self.state)
            .into_iter()
            .find(|c| c.name == r.server)
        {
            return then(self, Some(on_root(&c.root, &loc)));
        }
        let req = ConnectRequest {
            server: Some(r.server.clone()),
            ..Default::default()
        };
        let opts = ConnectOpts {
            navigate: false,
            ..Default::default()
        };
        self.connect_flow(req, opts, move |app, at| {
            let to = at.map(|at| on_root(&remote_root(&at).unwrap_or(at), &loc));
            then(app, to);
        });
    }
}

/// The saved SMB shares and where they are mounted.
pub(crate) fn read_shares(
    state: &fxfm_backend::state::AppState,
) -> Vec<fxfm_ui_model::servers::SmbShare> {
    remote::smb_shares(state)
        .into_iter()
        .map(|s| fxfm_ui_model::servers::SmbShare {
            name: s.name,
            mount: s.mount,
            total: s.total,
            free: s.free,
        })
        .collect()
}

/// Waiting for computers on the network (Network) gives up after this long.
pub(crate) const NETWORK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The Network busy note closes through this pseudo job id.
const NETWORK: u64 = u64::MAX - 9;

impl App {
    /// The drive list: the volumes and the saved SMB shares (mounted or not).
    pub(crate) fn drives(&self) -> Vec<fxfm_ui_model::servers::Drive> {
        fxfm_ui_model::servers::merge_shares(&self.volumes, &self.shares)
    }

    /// A drive from the drive bar or menu: a saved SMB share that is not mounted is mounted
    /// first and opens at its folder.
    pub(crate) fn pick_drive(&mut self, i: usize, d: &fxfm_ui_model::servers::Drive) {
        if let (Some(name), Some(false)) = (&d.smb, d.mounted) {
            let req = ConnectRequest {
                server: Some(name.clone()),
                ..Default::default()
            };
            let opts = ConnectOpts {
                panel: Some(i),
                ..Default::default()
            };
            return self.connect_flow(req, opts, |_, _| {});
        }
        self.go_drive(i, &d.path);
    }

    /// A saved server from the drive menu: a connected one goes to its current folder;
    /// otherwise it connects and opens the server's start folder in this panel.
    pub(crate) fn pick_server(&mut self, i: usize, d: &fxfm_ui_model::servers::ServerDrive) {
        let to = fxfm_ui_model::servers::server_target(
            d,
            &fxfm_ui_model::servers::TargetContext {
                here: &self.panel_ref(i).location,
                other: &self.panel_ref(1 - i).location,
                last: &self.last_on_server,
            },
        );
        if let Some(to) = to {
            return self.go(i, &to, None);
        }
        let req = ConnectRequest {
            server: Some(d.server.clone()),
            ..Default::default()
        };
        let opts = ConnectOpts {
            panel: Some(i),
            local_dir: false,
            ..Default::default()
        };
        self.connect_flow(req, opts, |_, _| {});
    }

    /// Drive menu → Network: the computers sharing files on the local network. A computer with
    /// saved shares offers them; a new share opens the connection editor filled in for it, and
    /// the saved share is mounted in panel `i`.
    pub(crate) fn network_flow(&mut self, i: usize) {
        let mut spec = Spec::new(
            "Connect",
            vec!["Looking for computers that share files…".into()],
            vec![Btn::new("Cancel", None)],
        );
        spec.job = Some(NETWORK);
        let round = {
            self.network_round += 1;
            self.network_round
        };
        self.ask(spec, move |app, _| {
            // Cancel: stop waiting (the search ends on its own).
            if app.network_round == round {
                app.network_round += 1;
            }
        });
        slint::Timer::single_shot(NETWORK_WAIT, move || {
            crate::app::with(|app| {
                if app.network_round == round {
                    app.network_round += 1;
                    app.close_job_dialogs(NETWORK);
                    app.message(
                        "Network",
                        "No computers sharing files answered on the local network.",
                    );
                }
            });
        });
        std::thread::spawn(move || {
            let hosts: Vec<fxfm_ui_model::servers::SmbHost> = fxfm_backend::smb::smb_browse()
                .into_iter()
                .map(|h| fxfm_ui_model::servers::SmbHost {
                    name: h.name,
                    host: h.host,
                    address: h.address,
                })
                .collect();
            crate::app::later(move |app| {
                if app.network_round != round {
                    return;
                }
                app.network_round += 1;
                app.close_job_dialogs(NETWORK);
                app.network_hosts(i, hosts);
            });
        });
    }

    fn network_hosts(&mut self, i: usize, hosts: Vec<fxfm_ui_model::servers::SmbHost>) {
        if hosts.is_empty() {
            return self.message(
                "Network",
                "No computers sharing files answered on the local network.",
            );
        }
        let mut buttons: Vec<Btn> = hosts
            .iter()
            .take(crate::dialog::ROWS.len())
            .enumerate()
            .map(|(k, h)| {
                Btn::new(
                    &fxfm_ui_model::servers::smb_host_label(h),
                    Some(crate::dialog::ROWS[k]),
                )
            })
            .collect();
        buttons.push(Btn::new("Cancel", None));
        let spec = Spec::new(
            "Network",
            vec!["Computers sharing files on the local network:".into()],
            buttons,
        );
        let spec = Spec {
            choice: true,
            ..spec
        };
        self.ask(spec, move |app, a| {
            let Some(k) = a
                .value
                .and_then(|v| crate::dialog::ROWS.iter().position(|x| *x == v))
            else {
                return;
            };
            app.network_host(i, hosts[k].clone());
        });
    }

    fn network_host(&mut self, i: usize, h: fxfm_ui_model::servers::SmbHost) {
        let list = remote::servers_load(&self.state);
        let flat: Vec<fxfm_core::servers::ServerNode> = list
            .all()
            .into_iter()
            .map(|e| fxfm_core::servers::ServerNode::Server(e.clone()))
            .collect();
        let saved: Vec<fxfm_core::servers::ServerEntry> =
            fxfm_ui_model::servers::saved_shares_on(&flat, &h)
                .into_iter()
                .cloned()
                .collect();
        let names = fxfm_ui_model::serverlist::server_names(&list.nodes);
        let mut entry = fxfm_ui_model::servers::new_server_entry(&crate::srvcfg::new_id());
        entry.protocol = Protocol::Smb;
        entry.port = 445;
        entry.host = h.host.clone();
        entry.name = if names.contains(&h.name) {
            fxfm_ui_model::serverlist::duplicate_name(&h.name, &names)
        } else {
            h.name.clone()
        };
        if saved.is_empty() {
            return self.edit_server_for(entry, i);
        }
        let mut buttons: Vec<Btn> = saved
            .iter()
            .take(crate::dialog::ROWS.len() - 1)
            .enumerate()
            .map(|(k, e)| {
                let label = if !e.share.is_empty() && e.share != e.name {
                    format!("{} ({})", e.name, e.share)
                } else {
                    e.name.clone()
                };
                Btn::new(&label, Some(crate::dialog::ROWS[k]))
            })
            .collect();
        let new_share = crate::dialog::ROWS[buttons.len()];
        buttons.push(Btn::new("New share…", Some(new_share)));
        buttons.push(Btn::new("Cancel", None));
        let spec = Spec::new(
            "Network",
            vec![format!("Saved shares on {}:", h.name)],
            buttons,
        );
        let spec = Spec {
            choice: true,
            ..spec
        };
        self.ask(spec, move |app, a| {
            let Some(k) = a
                .value
                .and_then(|v| crate::dialog::ROWS.iter().position(|x| *x == v))
            else {
                return;
            };
            if k < saved.len().min(crate::dialog::ROWS.len() - 1) {
                let req = ConnectRequest {
                    server: Some(saved[k].name.clone()),
                    ..Default::default()
                };
                let opts = ConnectOpts {
                    panel: Some(i),
                    local_dir: false,
                    timeout: Some(NETWORK_WAIT),
                    ..Default::default()
                };
                return app.connect_flow(req, opts, |_, _| {});
            }
            app.edit_server_for(entry, i);
        });
    }
}
