//! The "Edit connection" dialog of Ctrl+F (phase 7), as `editServer` in the webview's
//! `ui/servers.js`: the fields the protocol uses, Browse… and Shares… for SMB, key files for
//! SFTP/SCP. OK saves the list, then the typed password (keychain or vault).

use crate::app::App;
use crate::dialog::{Btn, Spec};
use crate::keys::SlintMods;
use crate::srvcfg::{place_node, Place};
use crate::SrvFormInfo;
use fxfm_backend::remote::{self, SecretKind, SecretSetError};
use fxfm_core::archive::pack::Secret;
use fxfm_core::servers::{Auth, FtpEncoding, Protocol, ServerEntry, ServerNode};
use fxfm_ui_model::serverlist::{secret_changes, server_names};
use fxfm_ui_model::servers::{
    fields_for, port_after_protocol_change, smb_host_label, validate_server, SmbHost,
};
use zeroize::Zeroizing;

const PROTOCOLS: [Protocol; 5] = [
    Protocol::Sftp,
    Protocol::Scp,
    Protocol::Ftp,
    Protocol::Ftps,
    Protocol::Smb,
];
const AUTHS: [Auth; 3] = [Auth::Password, Auth::Key, Auth::KeyPassphrase];
const ENCODINGS: [FtpEncoding; 3] = [
    FtpEncoding::Utf8,
    FtpEncoding::Windows1250,
    FtpEncoding::Latin1,
];

pub struct SrvForm {
    /// The entry as it came in (id, and the fields the form does not show).
    initial: ServerEntry,
    /// The saved entry this one replaces (None: a new one).
    before: Option<ServerEntry>,
    place: Place,
    /// Opened from Network: after saving, mount the share in this panel.
    connect_in: Option<usize>,
    protocol: Protocol,
    auth: Auth,
    encoding: FtpEncoding,
    kerberos: bool,
    save: bool,
    legacy: bool,
    passive: bool,
    auto: bool,
    error: String,
    /// A password typed for Shares… (`user@host:port`, secret), kept while it works.
    shares_password: Option<(String, Zeroizing<String>)>,
    dirty: bool,
}

/// The text fields of the form.
struct Texts {
    name: String,
    host: String,
    port: String,
    user: String,
    share: String,
    key: String,
    remote: String,
    local: String,
}

fn opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

impl App {
    fn srvform_texts(&self) -> Option<Texts> {
        let ui = self.ui.upgrade()?;
        Some(Texts {
            name: ui.get_sf_name().into(),
            host: ui.get_sf_host().into(),
            port: ui.get_sf_port().into(),
            user: ui.get_sf_user().into(),
            share: ui.get_sf_share().into(),
            key: ui.get_sf_key().into(),
            remote: ui.get_sf_remote().into(),
            local: ui.get_sf_local().into(),
        })
    }

    /// Opens the editor for `entry`; OK saves it at `place` in the Ctrl+F list.
    pub(crate) fn edit_server(
        &mut self,
        entry: ServerEntry,
        before: Option<ServerEntry>,
        place: Place,
    ) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_sf_name(entry.name.as_str().into());
            ui.set_sf_host(entry.host.as_str().into());
            ui.set_sf_port(entry.port.to_string().into());
            ui.set_sf_user(entry.user.as_str().into());
            ui.set_sf_share(entry.share.as_str().into());
            ui.set_sf_key(entry.key_path.as_deref().unwrap_or("").into());
            ui.set_sf_remote(entry.remote_dir.as_deref().unwrap_or("").into());
            ui.set_sf_local(entry.local_dir.as_deref().unwrap_or("").into());
            ui.set_sf_secret("".into());
        }
        self.srvedit = Some(SrvForm {
            protocol: entry.protocol,
            auth: entry.auth,
            encoding: entry.ftp_encoding,
            kerberos: entry.kerberos,
            save: entry.save_password,
            legacy: entry.legacy_algorithms,
            passive: entry.ftp_passive,
            auto: entry.auto_connect,
            initial: entry,
            before,
            place,
            connect_in: None,
            error: String::new(),
            shares_password: None,
            dirty: true,
        });
        self.focus_changed = true;
    }

    /// Network: the editor for a new share; OK saves it at the end of the list and mounts it
    /// in panel `panel`.
    pub(crate) fn edit_server_for(&mut self, entry: ServerEntry, panel: usize) {
        self.edit_server(entry, None, Place::Insert(None));
        if let Some(f) = &mut self.srvedit {
            f.connect_in = Some(panel);
        }
    }

    fn srvform_close(&mut self) {
        self.srvedit = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_sf_secret("".into());
        }
        if let Some(s) = &mut self.srvcfg {
            s.dirty = true;
        }
        self.focus_changed = true;
    }

    /// A control: "protocol"/"auth"/"encoding" (index), "kerberos"/"save"/"legacy"/"passive"/
    /// "auto" (0/1), "browse", "shares", "choose-key", "import-key", "choose-local", "ok",
    /// "cancel".
    pub fn srvform_set(&mut self, id: &str, n: i32) {
        let Some(f) = &mut self.srvedit else {
            return;
        };
        f.dirty = true;
        let on = n != 0;
        let i = n.max(0) as usize;
        match id {
            "protocol" => {
                let p = PROTOCOLS[i.min(PROTOCOLS.len() - 1)];
                if let Some(ui) = self.ui.upgrade() {
                    let port = ui.get_sf_port().trim().parse::<u16>().unwrap_or(0);
                    let new = port_after_protocol_change(f.protocol, p, port);
                    ui.set_sf_port(new.to_string().into());
                }
                f.protocol = p;
            }
            "auth" => f.auth = AUTHS[i.min(AUTHS.len() - 1)],
            "encoding" => f.encoding = ENCODINGS[i.min(ENCODINGS.len() - 1)],
            "kerberos" => f.kerberos = on,
            "save" => f.save = on,
            "legacy" => f.legacy = on,
            "passive" => f.passive = on,
            "auto" => f.auto = on,
            "browse" => self.srvform_browse(),
            "shares" => self.srvform_shares(),
            "choose-key" => {
                let start = format!("{}/.ssh", self.home);
                crate::pickers::file(&start, |app, p| {
                    if let Some(ui) = app.ui.upgrade() {
                        ui.set_sf_key(p.into());
                    }
                });
            }
            "import-key" => {
                let start = format!("{}/.ssh", self.home);
                crate::pickers::file(&start, |app, p| match remote::import_key(&app.state, &p) {
                    Ok(k) => {
                        if let Some(ui) = app.ui.upgrade() {
                            ui.set_sf_key(k.into());
                        }
                    }
                    Err(e) => app.message("Import key", &e),
                });
            }
            "choose-local" => {
                let start = self
                    .srvform_texts()
                    .and_then(|t| opt(&t.local))
                    .unwrap_or_else(|| self.home.clone());
                crate::pickers::folder(&start, |app, p| {
                    if let Some(ui) = app.ui.upgrade() {
                        ui.set_sf_local(p.into());
                    }
                });
            }
            "ok" => self.srvform_ok(),
            "cancel" => self.srvform_close(),
            _ => {}
        }
    }

    /// Browse…: the computers sharing files on the local network.
    fn srvform_browse(&mut self) {
        let spec = Spec::new(
            "Connect",
            vec!["Looking for computers that share files…".into()],
            vec![],
        );
        // Cannot be cancelled (as the webview's note); it closes when the search ends.
        let mut spec = spec;
        spec.job = Some(BROWSE);
        self.ask(spec, |_, _| {});
        std::thread::spawn(|| {
            let hosts: Vec<SmbHost> = fxfm_backend::smb::smb_browse()
                .into_iter()
                .map(|h| SmbHost {
                    name: h.name,
                    host: h.host,
                    address: h.address,
                })
                .collect();
            crate::app::later(move |app| {
                app.close_job_dialogs(BROWSE);
                if hosts.is_empty() {
                    return app.message(
                        "Browse",
                        "No computers sharing files were found on the local network.",
                    );
                }
                let mut buttons: Vec<Btn> = hosts
                    .iter()
                    .take(crate::dialog::ROWS.len())
                    .enumerate()
                    .map(|(i, h)| Btn::new(&smb_host_label(h), Some(crate::dialog::ROWS[i])))
                    .collect();
                buttons.push(Btn::new("Cancel", None));
                let spec = Spec::new(
                    "Browse",
                    vec!["Computers sharing files on the local network:".into()],
                    buttons,
                );
                let spec = Spec {
                    choice: true,
                    ..spec
                };
                app.ask(spec, move |app, a| {
                    let Some(i) = a
                        .value
                        .and_then(|v| crate::dialog::ROWS.iter().position(|x| *x == v))
                    else {
                        return;
                    };
                    let h = &hosts[i];
                    if let Some(ui) = app.ui.upgrade() {
                        ui.set_sf_host(h.host.as_str().into());
                        if ui.get_sf_name().trim().is_empty() {
                            ui.set_sf_name(h.name.as_str().into());
                        }
                    }
                });
            });
        });
    }

    /// Shares…: the shares the server lists for the entered user.
    fn srvform_shares(&mut self) {
        let (Some(t), Some(f), Some(ui)) = (self.srvform_texts(), &self.srvedit, self.ui.upgrade())
        else {
            return;
        };
        let host = t.host.trim().to_string();
        if host.is_empty() {
            return self.message("Shares", "Enter the host first.");
        }
        let user = t.user.trim().to_string();
        let kerberos = f.kerberos;
        let port = t
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .unwrap_or(445);
        let initial = &f.initial;
        // The saved connection's own password serves its own user, host and port only.
        let use_saved = initial.save_password
            && !initial.id.is_empty()
            && user == initial.user.trim()
            && host.eq_ignore_ascii_case(initial.host.trim())
            && port == initial.port;
        let id = use_saved.then(|| initial.id.clone());
        let typed = if f.save {
            Zeroizing::new(ui.get_sf_secret().to_string())
        } else {
            Zeroizing::new(String::new())
        };
        let mut password: Option<Zeroizing<String>> = None;
        if !user.is_empty() && !kerberos {
            if !typed.is_empty() {
                password = Some(typed);
            } else if let Some((u, s)) = &f.shares_password {
                if *u == format!("{user}@{host}:{port}") {
                    password = Some(s.clone());
                }
            }
            if password.is_none() && !use_saved {
                return self.srvform_shares_ask(host, port, user, id);
            }
        }
        self.srvform_list_shares(host, port, user, kerberos, password, id, true);
    }

    fn srvform_shares_ask(&mut self, host: String, port: u16, user: String, id: Option<String>) {
        let text = format!("Password of {user} on {host}:");
        self.secret_form(
            "Shares",
            None,
            vec![text],
            None,
            |_, _| Ok(()),
            move |app, v| {
                let Some(v) = v else {
                    return;
                };
                let pw = v.fields[0].clone();
                if let Some(f) = &mut app.srvedit {
                    f.shares_password = Some((format!("{user}@{host}:{port}"), pw.clone()));
                }
                let kerberos = app.srvedit.as_ref().is_some_and(|f| f.kerberos);
                app.srvform_list_shares(host, port, user, kerberos, Some(pw), id, false);
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn srvform_list_shares(
        &mut self,
        host: String,
        port: u16,
        user: String,
        kerberos: bool,
        password: Option<Zeroizing<String>>,
        id: Option<String>,
        first: bool,
    ) {
        let mut spec = Spec::new(
            "Connect",
            vec![format!("Asking {host} for its shares…")],
            vec![],
        );
        spec.job = Some(BROWSE);
        self.ask(spec, |_, _| {});
        let state = self.state.clone();
        let had_password = password.as_ref().is_some_and(|p| !p.is_empty());
        std::thread::spawn(move || {
            let secret = password.filter(|p| !p.is_empty()).map(Secret);
            let r = fxfm_backend::smb::smb_list_shares(
                &state,
                host.clone(),
                port,
                user.clone(),
                kerberos,
                secret,
                id.clone(),
            );
            crate::app::later(move |app| {
                app.close_job_dialogs(BROWSE);
                let shares = match r {
                    Ok(s) => s,
                    // No saved password after all: ask once.
                    Err(e)
                        if first
                            && !had_password
                            && !user.is_empty()
                            && !kerberos
                            && e == "Enter the password" =>
                    {
                        return app.srvform_shares_ask(host, port, user, id);
                    }
                    Err(e) => {
                        // A password typed here that failed is asked again next time.
                        if let Some(f) = &mut app.srvedit {
                            f.shares_password = None;
                        }
                        return app.message("Shares", &e);
                    }
                };
                if shares.is_empty() {
                    let who = if user.is_empty() { "a guest" } else { &user };
                    return app.message("Shares", &format!("{host} lists no shares for {who}."));
                }
                let mut buttons: Vec<Btn> = shares
                    .iter()
                    .take(crate::dialog::ROWS.len())
                    .enumerate()
                    .map(|(i, s)| {
                        let label = if s.comment.is_empty() {
                            s.name.clone()
                        } else {
                            format!("{} — {}", s.name, s.comment)
                        };
                        Btn::new(&label, Some(crate::dialog::ROWS[i]))
                    })
                    .collect();
                buttons.push(Btn::new("Cancel", None));
                let spec = Spec {
                    choice: true,
                    ..Spec::new("Shares", vec![format!("Shares on {host}:")], buttons)
                };
                app.ask(spec, move |app, a| {
                    let Some(i) = a
                        .value
                        .and_then(|v| crate::dialog::ROWS.iter().position(|x| *x == v))
                    else {
                        return;
                    };
                    if let Some(ui) = app.ui.upgrade() {
                        ui.set_sf_share(shares[i].name.as_str().into());
                    }
                });
            });
        });
    }

    fn srvform_ok(&mut self) {
        let (Some(t), Some(ui)) = (self.srvform_texts(), self.ui.upgrade()) else {
            return;
        };
        let Some(f) = &self.srvedit else {
            return;
        };
        let fields = fields_for(f.protocol);
        let ssh = fields.contains("auth");
        let auth = if ssh { f.auth } else { Auth::Password };
        let smb = f.protocol == Protocol::Smb;
        let kerberos = smb && f.kerberos;
        let port = t.port.trim().parse::<u32>().unwrap_or(0);
        let entry = ServerEntry {
            name: t.name.trim().into(),
            protocol: f.protocol,
            host: t.host.trim().into(),
            port: port.min(65535) as u16,
            user: t.user.trim().into(),
            auth,
            key_path: opt(&t.key),
            save_password: auth != Auth::Key && !kerberos && f.save,
            remote_dir: opt(&t.remote),
            local_dir: opt(&t.local),
            legacy_algorithms: f.legacy,
            ftp_passive: f.passive,
            ftp_encoding: f.encoding,
            share: if smb {
                t.share.trim().into()
            } else {
                String::new()
            },
            auto_connect: smb && f.auto,
            kerberos,
            ..f.initial.clone()
        };
        // The list the entry goes into: Ctrl+F's copy, or the saved one (Network).
        let base = match &self.srvcfg {
            Some(s) => s.work.clone(),
            None => remote::servers_load(&self.state),
        };
        let others: Vec<String> = server_names(&base.nodes)
            .into_iter()
            .filter(|n| f.before.as_ref().is_none_or(|b| *n != b.name))
            .collect();
        let problem = validate_server(&entry, &others).or_else(|| {
            (!(1..=65535).contains(&port)).then(|| "Port must be a number from 1 to 65535".into())
        });
        if let Some(p) = problem {
            return self.srvform_error(p);
        }
        // Save the list with the entry.
        let place = f.place.clone();
        let connect_in = f.connect_in;
        let mut next = base;
        let sel = place_node(&mut next.nodes, ServerNode::Server(entry.clone()), &place);
        if let Err(e) = remote::servers_save(&self.state, next.clone()) {
            return self.srvform_error(e);
        }
        let secret = Zeroizing::new(if entry.save_password {
            ui.get_sf_secret().to_string()
        } else {
            String::new()
        });
        let before = f.before.clone();
        if let Some(s) = &mut self.srvcfg {
            s.work = next;
            s.sel = Some(sel);
            s.dirty = true;
        }
        self.refresh_volumes();
        self.srvform_close();
        let name = entry.name.clone();
        self.store_secrets(&entry, before.as_ref(), &secret, move |app| {
            let Some(panel) = connect_in else {
                return;
            };
            let req = fxfm_backend::remote::ConnectRequest {
                server: Some(name),
                ..Default::default()
            };
            let opts = crate::connect::ConnectOpts {
                panel: Some(panel),
                local_dir: false,
                timeout: Some(crate::servers::NETWORK_WAIT),
                ..Default::default()
            };
            app.connect_flow(req, opts, |_, _| {});
        });
    }

    fn srvform_error(&mut self, e: String) {
        if let Some(f) = &mut self.srvedit {
            f.error = e;
            f.dirty = true;
        }
    }

    /// Stores (or deletes) the entry's password or passphrase after it was saved.
    /// Then `then` (after the master password question, when one was needed).
    fn store_secrets(
        &mut self,
        entry: &ServerEntry,
        before: Option<&ServerEntry>,
        secret: &str,
        then: impl FnOnce(&mut App) + 'static,
    ) {
        let mut master: Option<bool> = None;
        let mut errors = Vec::new();
        for (kind, value) in secret_changes(before, entry, secret) {
            let k = if kind == "passphrase" {
                SecretKind::Passphrase
            } else {
                SecretKind::Password
            };
            match remote::server_secret_set(&self.state, &entry.id, k, value) {
                Ok(()) => {}
                Err(SecretSetError::Reply(fxfm_backend::remote::ConnectReply::NeedMaster {
                    create,
                })) => master = Some(create),
                Err(SecretSetError::Reply(_)) => {}
                Err(SecretSetError::Message(m)) => errors.push(m),
            }
        }
        if !errors.is_empty() {
            self.message("Password", &errors.join("\n"));
        }
        let Some(create) = master else {
            return then(self);
        };
        self.ask_master(create, |app, ok| {
            if !ok {
                app.show_message(
                    "The password change waits until you enter the master password".into(),
                );
            }
            then(app);
        });
    }

    pub fn srvform_key(&mut self, text: &str, _m: SlintMods) -> bool {
        if self.dialogs.is_open() || self.secret.is_some() {
            return false;
        }
        match text {
            "\u{1b}" => self.srvform_close(),
            "\n" | "\r" => self.srvform_ok(),
            _ => return false,
        }
        true
    }

    /// Puts the form on screen; true while it is open.
    pub(crate) fn render_srvform(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(f) = &mut self.srvedit else {
            if ui.get_srvform().open {
                ui.set_srvform(SrvFormInfo::default());
            }
            return false;
        };
        if !std::mem::take(&mut f.dirty) {
            return true;
        }
        let vis = fields_for(f.protocol);
        let smb = f.protocol == Protocol::Smb;
        let auth = if vis.contains("auth") {
            f.auth
        } else {
            Auth::Password
        };
        let kerberos = smb && f.kerberos;
        let mut placeholder = if auth == Auth::KeyPassphrase {
            "Passphrase".to_string()
        } else {
            "Password".to_string()
        };
        if f.initial.save_password {
            placeholder += " (leave empty to keep the saved one)";
        }
        ui.set_srvform(SrvFormInfo {
            open: true,
            protocol: PROTOCOLS.iter().position(|p| *p == f.protocol).unwrap_or(0) as i32,
            auth: AUTHS.iter().position(|a| *a == f.auth).unwrap_or(0) as i32,
            encoding: ENCODINGS.iter().position(|e| *e == f.encoding).unwrap_or(0) as i32,
            smb,
            ssh: vis.contains("auth"),
            ftp: vis.contains("ftpPassive"),
            key_row: vis.contains("keyPath") && auth != Auth::Password,
            save_row: vis.contains("savePassword") && auth != Auth::Key && !kerberos,
            local_row: vis.contains("localDir"),
            kerberos: f.kerberos,
            save: f.save,
            legacy: f.legacy,
            passive: f.passive,
            auto: f.auto,
            secret_placeholder: placeholder.into(),
            user_placeholder: if kerberos {
                "optional with Kerberos".into()
            } else if smb {
                "empty: guest; DOMAIN\\user for a domain".into()
            } else {
                "".into()
            },
            remote_label: if smb {
                "Folder in share:".into()
            } else {
                "Remote dir:".into()
            },
            error: f.error.as_str().into(),
        });
        true
    }
}

/// The busy notes of Browse… and Shares… close through this pseudo job id.
const BROWSE: u64 = u64::MAX - 8;
