//! Connecting to servers (phase 7), as `connectFlow` in the webview's `ui/servers.js`: the
//! backend's questions (host key, password, passphrase, master password) are answered until it
//! is connected, then the panels go there. Also the password form those questions use (up to
//! three hidden fields, an optional checkbox, an error line that keeps the form open).

use crate::app::App;
use crate::dialog::{Btn, Spec};
use crate::keys::SlintMods;
use crate::SecretInfo;
use fxfm_backend::remote::{self, ConnectReply, ConnectRequest};
use fxfm_ui_model::location::parse_remote;
use fxfm_ui_model::serverlist::{master_partial, url_display_name};
use fxfm_ui_model::servers::{host_key_text, HostKeyReply};
use slint::{ModelRc, SharedString, VecModel};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

/// The busy note's dialogs are closed through this pseudo job id.
const BUSY: u64 = u64::MAX - 7;

/// What the password form returns: the fields (as many as it had) and the checkbox.
pub struct SecretValues {
    pub fields: Vec<Zeroizing<String>>,
    pub checked: bool,
}

/// Checks the typed values (and may act on them); an error text keeps the form open.
type Submit = Box<dyn FnMut(&mut App, &SecretValues) -> Result<(), String>>;
type SecretThen = Box<dyn FnOnce(&mut App, Option<SecretValues>)>;

pub struct SecretForm {
    title: String,
    /// Red line on top (a retry).
    retry: String,
    /// The text above each field.
    labels: Vec<String>,
    /// The checkbox's label; empty: none.
    check: String,
    checked: bool,
    error: String,
    submit: Submit,
    then: Option<SecretThen>,
    dirty: bool,
}

/// How the panels follow a connection.
#[derive(Clone, Copy)]
pub struct ConnectOpts {
    /// Open the server in a panel (and its local folder in the other one).
    pub navigate: bool,
    /// The panel to use; None: the active one.
    pub panel: Option<usize>,
    pub local_dir: bool,
    /// Give up (like Cancel) after this long.
    pub timeout: Option<Duration>,
}

impl Default for ConnectOpts {
    fn default() -> Self {
        ConnectOpts {
            navigate: true,
            panel: None,
            local_dir: true,
            timeout: None,
        }
    }
}

type ConnectThen = Box<dyn FnOnce(&mut App, Option<String>)>;

/// The connection being made (one at a time).
pub struct Connecting {
    attempt: String,
    req: ConnectRequest,
    opts: ConnectOpts,
    name: String,
    smb: bool,
    /// A saved entry: the password question offers "Save password" (default: its setting).
    saved: Option<bool>,
    then: Option<ConnectThen>,
    /// Waiting for the backend's answer (the busy note may be up).
    waiting: bool,
}

impl Drop for Connecting {
    fn drop(&mut self) {
        if let Some(p) = self.req.password.as_mut() {
            p.zeroize();
        }
        if let Some(p) = self.req.passphrase.as_mut() {
            p.zeroize();
        }
    }
}

fn attempt_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    format!("{t:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

impl App {
    // ------------------------------------------------------------------ password form

    /// Opens the password form: `labels` one hidden field each; `check` a checkbox label (empty:
    /// none). `submit` checks OK (an Err stays in the form); `then` gets the values, or None
    /// when cancelled.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn secret_form(
        &mut self,
        title: &str,
        retry: Option<&str>,
        labels: Vec<String>,
        check: Option<(&str, bool)>,
        submit: impl FnMut(&mut App, &SecretValues) -> Result<(), String> + 'static,
        then: impl FnOnce(&mut App, Option<SecretValues>) + 'static,
    ) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_secret_pw0("".into());
            ui.set_secret_pw1("".into());
            ui.set_secret_pw2("".into());
        }
        self.secret = Some(SecretForm {
            title: title.into(),
            retry: retry.unwrap_or("").into(),
            labels,
            check: check.map_or(String::new(), |c| c.0.into()),
            checked: check.is_some_and(|c| c.1),
            error: String::new(),
            submit: Box::new(submit),
            then: Some(Box::new(then)),
            dirty: true,
        });
        self.focus_changed = true;
    }

    fn secret_close(&mut self, values: Option<SecretValues>) {
        let Some(mut f) = self.secret.take() else {
            return;
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_secret_pw0("".into());
            ui.set_secret_pw1("".into());
            ui.set_secret_pw2("".into());
        }
        self.focus_changed = true;
        if let Some(t) = f.then.take() {
            t(self, values);
        }
    }

    /// "ok", "cancel", "check" (0/1).
    pub fn secret_set(&mut self, id: &str, n: i32) {
        match id {
            "ok" => self.secret_ok(),
            "cancel" => self.secret_close(None),
            "check" => {
                if let Some(f) = &mut self.secret {
                    f.checked = n != 0;
                    f.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn secret_ok(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(mut f) = self.secret.take() else {
            return;
        };
        let all = [
            ui.get_secret_pw0(),
            ui.get_secret_pw1(),
            ui.get_secret_pw2(),
        ];
        let values = SecretValues {
            fields: all
                .iter()
                .take(f.labels.len())
                .map(|s| Zeroizing::new(s.to_string()))
                .collect(),
            checked: f.checked,
        };
        let r = (f.submit)(self, &values);
        match r {
            Ok(()) => {
                self.secret = Some(f);
                self.secret_close(Some(values));
            }
            Err(e) => {
                f.error = e;
                f.dirty = true;
                // `submit` may have opened another form meanwhile; this one stays first.
                self.secret = Some(f);
            }
        }
    }

    pub fn secret_key(&mut self, text: &str, _m: SlintMods) -> bool {
        if self.dialogs.is_open() {
            return false;
        }
        match text {
            "\u{1b}" => self.secret_close(None),
            "\n" | "\r" => self.secret_ok(),
            _ => return false,
        }
        true
    }

    /// Puts the form on screen; true while it is open.
    pub(crate) fn render_secret(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(f) = &mut self.secret else {
            if ui.get_secretcfg().open {
                ui.set_secretcfg(SecretInfo::default());
            }
            return false;
        };
        if std::mem::take(&mut f.dirty) {
            let labels: Vec<SharedString> = f.labels.iter().map(|l| l.into()).collect();
            ui.set_secretcfg(SecretInfo {
                open: true,
                title: f.title.as_str().into(),
                retry: f.retry.as_str().into(),
                labels: ModelRc::new(VecModel::from(labels)),
                check: f.check.as_str().into(),
                checked: f.checked,
                error: f.error.as_str().into(),
            });
        }
        true
    }

    // ------------------------------------------------------------------ master password

    /// Asks for the master password and unlocks the vault (`create`: sets a new one, asked
    /// twice); `then(app, true)` when it is unlocked afterwards.
    pub(crate) fn ask_master(&mut self, create: bool, then: impl FnOnce(&mut App, bool) + 'static) {
        let labels = if create {
            vec![
                "Saved passwords are encrypted with a master password. Choose one:".into(),
                "Repeat it:".into(),
            ]
        } else {
            vec!["Enter the master password to use the saved passwords:".into()]
        };
        self.secret_form(
            "Master password",
            None,
            labels,
            None,
            move |app, v| {
                let pw = &v.fields[0];
                if pw.is_empty() {
                    return Err("The master password cannot be empty".into());
                }
                if create && v.fields[1] != *pw {
                    return Err("The passwords do not match".into());
                }
                let r = if create {
                    remote::master_set(&app.state, None, pw)
                } else {
                    remote::master_unlock(&app.state, pw)
                };
                match r {
                    Ok(()) => Ok(()),
                    // Unlocked anyway; some queued passwords stay queued.
                    Err(e) if master_partial(&e) => {
                        app.message("Master password", &e);
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            },
            move |app, v| then(app, v.is_some()),
        );
    }

    /// Encrypt…: sets or changes the master password (portable mode only).
    pub(crate) fn encrypt_dialog(&mut self) {
        let st = remote::master_status(&self.state);
        if st.mode != fxfm_core::storage::StorageMode::Portable {
            self.message(
                "Encrypt",
                "In system mode passwords are stored in the macOS Keychain.",
            );
            return;
        }
        let exists = st.exists;
        let mut labels = Vec::new();
        if exists {
            labels.push("Current master password:".to_string());
        }
        labels.push(if exists {
            "New master password:".into()
        } else {
            "Saved passwords are encrypted with a master password.\nNew master password:".into()
        });
        labels.push("Repeat the new master password:".into());
        self.secret_form(
            "Master password",
            None,
            labels,
            None,
            move |app, v| {
                let (old, pw, again) = if exists {
                    (Some(&v.fields[0]), &v.fields[1], &v.fields[2])
                } else {
                    (None, &v.fields[0], &v.fields[1])
                };
                if old.is_some_and(|o| o.is_empty()) {
                    return Err("Enter the current master password".into());
                }
                if pw.is_empty() {
                    return Err("The master password cannot be empty".into());
                }
                if pw != again {
                    return Err("The passwords do not match".into());
                }
                match remote::master_set(&app.state, old.map(|o| o.to_string()), pw) {
                    Ok(()) => Ok(()),
                    Err(e) if master_partial(&e) => {
                        app.message("Master password", &e);
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            },
            |app, v| {
                if v.is_some() {
                    app.show_message("Master password set".into());
                }
            },
        );
    }

    // ------------------------------------------------------------------ connect

    /// Connects `req` (a saved server or a URL), answering the backend's questions; `then` gets
    /// the server location, or None (cancelled, or the error was shown).
    pub(crate) fn connect_flow(
        &mut self,
        mut req: ConnectRequest,
        opts: ConnectOpts,
        then: impl FnOnce(&mut App, Option<String>) + 'static,
    ) {
        if self.connecting.is_some() {
            self.show_message("Already connecting".into());
            return then(self, None);
        }
        // Never the URL itself: it may hold a password.
        let name = req
            .server
            .clone()
            .unwrap_or_else(|| url_display_name(req.url.as_deref().unwrap_or("")));
        let entry = req
            .server
            .as_deref()
            .and_then(|s| remote::servers_load(&self.state).find_by_name(s).cloned());
        let smb = entry
            .as_ref()
            .is_some_and(|e| e.protocol == fxfm_core::servers::Protocol::Smb);
        req.attempt = None;
        self.connecting = Some(Connecting {
            attempt: String::new(),
            req,
            opts,
            name,
            smb,
            saved: entry.map(|e| e.save_password),
            then: Some(Box::new(then)),
            waiting: false,
        });
        self.connect_send();
    }

    /// Sends the request (again) on a worker thread.
    fn connect_send(&mut self) {
        let Some(c) = &mut self.connecting else {
            return;
        };
        let attempt = attempt_id();
        c.attempt = attempt.clone();
        c.req.attempt = Some(attempt.clone());
        c.waiting = true;
        let req = ConnectRequest {
            server: c.req.server.clone(),
            url: c.req.url.clone(),
            password: c.req.password.clone(),
            passphrase: c.req.passphrase.clone(),
            save: c.req.save,
            attempt: c.req.attempt.clone(),
            accept_fingerprint: c.req.accept_fingerprint.clone(),
        };
        let timeout = c.opts.timeout;
        let state = self.state.clone();
        std::thread::spawn(move || {
            let mut req = req;
            let r = api_connect(&state, &req);
            if let Some(p) = req.password.as_mut() {
                p.zeroize();
            }
            if let Some(p) = req.passphrase.as_mut() {
                p.zeroize();
            }
            crate::app::later(move |app| app.connect_reply(&attempt, r));
        });
        // Fast answers (a known host, an open session) do not flash a dialog.
        let a = c.attempt.clone();
        slint::Timer::single_shot(Duration::from_millis(250), move || {
            crate::app::with(|app| app.connect_busy(&a));
        });
        if let Some(t) = timeout {
            let a = c.attempt.clone();
            slint::Timer::single_shot(t, move || {
                crate::app::with(|app| app.connect_give_up(&a, true));
            });
        }
    }

    fn connect_busy(&mut self, attempt: &str) {
        let Some(c) = self
            .connecting
            .as_ref()
            .filter(|c| c.waiting && c.attempt == attempt)
        else {
            return;
        };
        let text = if c.smb {
            format!("Mounting {}…", c.name)
        } else {
            format!("Connecting to {}…", c.name)
        };
        let mut spec = Spec::new("Connect", vec![text], vec![Btn::new("Cancel", None)]);
        spec.job = Some(BUSY);
        let a = attempt.to_string();
        self.ask(spec, move |app, _| app.connect_give_up(&a, false));
    }

    /// Cancel (or the time limit): stops waiting; a late answer is dropped.
    fn connect_give_up(&mut self, attempt: &str, timed_out: bool) {
        if !self
            .connecting
            .as_ref()
            .is_some_and(|c| c.waiting && c.attempt == attempt)
        {
            return;
        }
        self.close_job_dialogs(BUSY);
        let Some(mut c) = self.connecting.take() else {
            return;
        };
        remote::connect_cancel(&self.state, attempt);
        if timed_out {
            let secs = c.opts.timeout.map_or(0, |t| t.as_secs());
            let text = if c.smb {
                format!(
                    "{} did not answer within {secs} seconds. macOS may still mount it later.",
                    c.name
                )
            } else {
                format!("{} did not answer within {secs} seconds.", c.name)
            };
            self.message("Connect", &text);
            if c.smb {
                self.refresh_volumes();
            }
        } else if c.smb {
            self.show_message(format!(
                "Stopped waiting for {}; macOS may still mount it",
                c.name
            ));
        } else {
            self.show_message(format!("Connecting to {} was cancelled", c.name));
        }
        if let Some(t) = c.then.take() {
            t(self, None);
        }
    }

    fn connect_finish(&mut self, location: Option<String>) {
        if let Some(mut c) = self.connecting.take() {
            if let Some(t) = c.then.take() {
                t(self, location);
            }
        }
    }

    fn connect_reply(&mut self, attempt: &str, r: Result<ConnectReply, String>) {
        let Some(c) = self
            .connecting
            .as_mut()
            .filter(|c| c.waiting && c.attempt == attempt)
        else {
            return;
        };
        c.waiting = false;
        self.close_job_dialogs(BUSY);
        let reply = match r {
            Ok(r) => r,
            Err(e) => {
                self.message("Connect", &e);
                return self.connect_finish(None);
            }
        };
        let Some(c) = &self.connecting else {
            return;
        };
        let (opts, name, smb, saved) = (c.opts, c.name.clone(), c.smb, c.saved);
        match reply {
            ConnectReply::Connected {
                location,
                local_dir,
                note,
            } => {
                if smb {
                    self.refresh_volumes();
                }
                if opts.navigate {
                    let target = opts.panel.unwrap_or(self.active);
                    self.go(target, &location, None);
                    if opts.local_dir {
                        if let Some(l) = local_dir {
                            self.go(1 - target, &l, None);
                        }
                    }
                    let server = parse_remote(&location).map_or(name, |r| r.server);
                    self.show_message(note.unwrap_or_else(|| format!("Connected to {server}")));
                }
                self.connect_finish(Some(location));
            }
            ConnectReply::HostKey {
                host,
                port,
                key_type,
                fingerprint,
                changed_from,
            } => {
                let changed = changed_from.is_some();
                let text = host_key_text(&HostKeyReply {
                    host,
                    port,
                    key_type,
                    fingerprint: fingerprint.clone(),
                    changed_from,
                });
                let mut spec = Spec::new(
                    if changed {
                        "Host key changed"
                    } else {
                        "Unknown host key"
                    },
                    text.lines().map(str::to_string).collect(),
                    if changed {
                        vec![
                            Btn::new("Replace and connect", Some("yes")),
                            Btn::new("Cancel", None),
                        ]
                    } else {
                        vec![Btn::new("Connect", Some("yes")), Btn::new("Cancel", None)]
                    },
                );
                spec.danger = changed;
                spec.default = usize::from(changed);
                self.ask(spec, move |app, a| {
                    if a.value.is_none() {
                        return app.connect_finish(None);
                    }
                    if let Some(c) = &mut app.connecting {
                        c.req.accept_fingerprint = Some(fingerprint);
                    }
                    app.connect_send();
                });
            }
            ConnectReply::NeedPassword { retry } | ConnectReply::NeedPassphrase { retry } => {
                let phrase = matches!(reply, ConnectReply::NeedPassphrase { .. });
                let retry_text = retry.then_some(if phrase {
                    "Wrong passphrase, try again"
                } else if smb {
                    "Wrong user name or password."
                } else {
                    "Wrong password, try again"
                });
                let text = if phrase {
                    format!("Passphrase for the key of {name}:")
                } else {
                    format!("Password for {name}:")
                };
                self.secret_form(
                    if phrase { "Passphrase" } else { "Password" },
                    retry_text,
                    vec![text],
                    saved.map(|s| ("Save password", s)),
                    |_, _| Ok(()),
                    move |app, v| {
                        let Some(v) = v else {
                            return app.connect_finish(None);
                        };
                        if let Some(c) = &mut app.connecting {
                            let s = Some(v.fields[0].to_string());
                            if phrase {
                                c.req.passphrase = s;
                            } else {
                                c.req.password = s;
                            }
                            c.req.save = v.checked;
                            // A retry after a wrong password shows the tick as just left.
                            if c.saved.is_some() {
                                c.saved = Some(v.checked);
                            }
                        }
                        app.connect_send();
                    },
                );
            }
            ConnectReply::NeedMaster { create } => {
                self.ask_master(create, |app, ok| {
                    if ok {
                        app.connect_send();
                    } else {
                        app.connect_finish(None);
                    }
                });
            }
        }
    }
}

fn api_connect(
    state: &fxfm_backend::state::AppState,
    req: &ConnectRequest,
) -> Result<ConnectReply, String> {
    remote::connect(state, req)
}
