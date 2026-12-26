//! Archives in the native shell (phase 7), as the webview's `ui/dialogs.js`:
//! - the password question for encrypted archives (listing, copying out, packing),
//! - Alt+F5 Pack files (format, encryption, "already exists": Add / Overwrite),
//! - F4 on a file inside an archive: the changed copy is offered for upload back,
//! - the startup question about edited copies a previous session did not upload.

use crate::app::App;
use crate::dialog::{ok_cancel, yes_no, Btn, Spec};
use crate::keys::SlintMods;
use crate::PackInfo;
use fxfm_backend::api;
use fxfm_backend::jobs::JobRequest;
use fxfm_core::archive::pack::{Secret, ZipEncryption};
use fxfm_ui_model::archives::{
    discard_pending_confirm, password_archive, pending_edits_dialog, PendingEdit,
};
use fxfm_ui_model::dialogs::upload_succeeded;
use fxfm_ui_model::location::{join_location, last_component, parent_location};
use fxfm_ui_model::operations::{operation_paths, operation_sources};
use fxfm_ui_model::pack::{
    pack_archive_name, pack_cursor, pack_dialog_text, pack_form_error, pack_format_of,
    pack_target_dir, packed_text, with_pack_format, PackForm, PackSource, PACK_FORMATS,
};
use fxfm_ui_model::remote::edit_texts;
use slint::{ModelRc, SharedString, VecModel};
use zeroize::Zeroizing;

/// The Pack files dialog while open.
pub struct PackEdit {
    sources: Vec<PackSource>,
    paths: Vec<String>,
    cwd: String,
    source: usize,
    /// Index into PACK_FORMATS.
    format: usize,
    encrypt: bool,
    /// 0 AES-256, 1 ZipCrypto.
    method: usize,
    error: String,
    dirty: bool,
}

fn format_index(id: &str) -> usize {
    PACK_FORMATS.iter().position(|f| f.0 == id).unwrap_or(0)
}

/// A dialog button value the shell knows by name.
fn known(v: &str) -> Option<&'static str> {
    ["show", "keep", "discard", "yes", "no", "ok"]
        .into_iter()
        .find(|k| *k == v)
}

impl App {
    // ------------------------------------------------------------------ passwords

    /// For a "password required: …" / "wrong password: …" error: asks for the password and
    /// hands it to the backend, then `then(app, true)`; Cancel gives `then(app, false)`.
    /// False (and nothing asked) when the error is no password error.
    pub(crate) fn ask_password(
        &mut self,
        error: &str,
        then: impl FnOnce(&mut App, bool) + 'static,
    ) -> bool {
        let Some(archive) = password_archive(Some(error)) else {
            return false;
        };
        let name = last_component(&archive);
        let text = if error.starts_with("wrong password") {
            format!("Wrong password for {name}. Try again:")
        } else {
            format!("Password for {name}:")
        };
        let mut spec = Spec::new("Password", vec![text], ok_cancel());
        spec.input = Some(String::new());
        spec.secret = true;
        self.ask(spec, move |app, a| {
            let pw = Zeroizing::new(a.text);
            if a.value.is_none() || pw.is_empty() {
                return then(app, false);
            }
            api::set_archive_password(&app.state, &archive, pw.to_string());
            then(app, true);
        });
        true
    }

    // ------------------------------------------------------------------ pack

    /// Alt+F5: packs the marked entries (or the one under the cursor).
    pub(crate) fn pack_files(&mut self) {
        let a = self.active;
        let p = self.panel_ref(a);
        let src = operation_sources(&p.entries, &p.marked, p.cursor);
        if src.is_empty() {
            return;
        }
        let sources: Vec<PackSource> = src
            .iter()
            .map(|e| PackSource {
                name: e.entry.name.clone(),
                is_dir: e.entry.is_dir,
            })
            .collect();
        let op = operation_paths(&p.location, &src);
        let dir = pack_target_dir(&p.location, &self.panel_ref(1 - a).location, &op.cwd);
        let last = self.last_pack_format.clone();
        let ext = PACK_FORMATS
            .iter()
            .find(|f| f.0 == last)
            .map_or(".zip", |f| f.2);
        // GZ packs one file only.
        let ext = if last == "gz" && (sources.len() != 1 || sources[0].is_dir) {
            ".zip"
        } else {
            ext
        };
        let initial = join_location(&dir, &pack_archive_name(&sources, &p.location, ext));
        let format = format_index(pack_format_of(&initial).unwrap_or("zip"));
        if let Some(ui) = self.ui.upgrade() {
            ui.set_pack_target(initial.as_str().into());
            ui.set_pack_pw("".into());
            ui.set_pack_pw2("".into());
            let (s, e) = pack_cursor(&initial);
            ui.set_pack_sel_start(s as i32);
            ui.set_pack_sel_end(e as i32);
        }
        self.pack = Some(PackEdit {
            sources,
            paths: op.paths,
            cwd: op.cwd,
            source: a,
            format,
            encrypt: false,
            method: 0,
            error: String::new(),
            dirty: true,
        });
        self.focus_changed = true;
    }

    fn pack_close(&mut self) {
        self.pack = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_pack_pw("".into());
            ui.set_pack_pw2("".into());
        }
        self.focus_changed = true;
    }

    /// A control of the Pack dialog: "format" (index), "encrypt" (0/1), "method" (index),
    /// "target" (the name was edited), "ok", "cancel".
    pub fn pack_set(&mut self, id: &str, n: i32) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(pk) = &mut self.pack else {
            return;
        };
        pk.dirty = true;
        match id {
            "format" => {
                let i = (n.max(0) as usize).min(PACK_FORMATS.len() - 1);
                pk.format = i;
                let id = PACK_FORMATS[i].0;
                let t = with_pack_format(ui.get_pack_target().trim(), id);
                ui.set_pack_target(t.into());
                self.last_pack_format = id.to_string();
                if id != "zip" {
                    pk.encrypt = false;
                }
            }
            "target" => {
                if let Some(f) = pack_format_of(ui.get_pack_target().trim()) {
                    pk.format = format_index(f);
                    if f != "zip" {
                        pk.encrypt = false;
                    }
                }
            }
            "encrypt" => pk.encrypt = n != 0 && PACK_FORMATS[pk.format].0 == "zip",
            "method" => pk.method = n.clamp(0, 1) as usize,
            "ok" => self.pack_ok(),
            "cancel" => self.pack_close(),
            _ => {}
        }
    }

    fn pack_ok(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(pk) = &mut self.pack else {
            return;
        };
        let pw = Zeroizing::new(ui.get_pack_pw().to_string());
        let form = PackForm {
            target: ui.get_pack_target().to_string(),
            encrypt: pk.encrypt,
            password: pw.to_string(),
            repeat: ui.get_pack_pw2().to_string(),
            sources: Some(pk.sources.clone()),
        };
        if let Some(problem) = pack_form_error(&form) {
            pk.error = problem.to_string();
            pk.dirty = true;
            return;
        }
        let target = form.target.trim().to_string();
        let req = JobRequest::Pack {
            sources: pk.paths.clone(),
            cwd: pk.cwd.clone(),
            target: target.clone(),
            password: pk.encrypt.then(|| Secret(pw.clone())),
            encryption: if pk.method == 1 {
                ZipEncryption::ZipCrypto
            } else {
                ZipEncryption::Aes256
            },
            overwrite: false,
            add: false,
        };
        let (source, cwd) = (pk.source, pk.cwd.clone());
        self.pack_close();
        self.run_job_pub(req, Some(source), move |app, done| {
            let added = std::mem::take(&mut app.pack_added);
            let Some(s) = done.summary.as_ref().filter(|s| !s.cancelled) else {
                return;
            };
            if done.error.is_some() {
                return;
            }
            // The cursor goes to the new archive in the panel showing its folder (the target
            // panel first).
            let full = if target.starts_with('/') || target.contains("://") {
                target.clone()
            } else {
                join_location(&cwd, &target)
            };
            let Some(folder) = parent_location(&full) else {
                return app.show_message(packed_text(s.done as usize, &full, added));
            };
            let name = last_component(&full);
            for i in [1 - source, source] {
                if app.panel_ref(i).location == folder {
                    app.go(i, &folder, Some(name.clone()));
                    break;
                }
            }
            app.show_message(packed_text(s.done as usize, &full, added));
        });
    }

    /// The job ended with "exists": Add to archive / Overwrite / Cancel, then the same job
    /// again. True when asked.
    pub(crate) fn pack_exists(
        &mut self,
        req: &JobRequest,
        source: Option<usize>,
        then: Option<crate::ops::AfterJob>,
    ) -> bool {
        let JobRequest::Pack {
            target, password, ..
        } = req
        else {
            return false;
        };
        let can_add = password.is_none() && pack_format_of(target) != Some("gz");
        let mut buttons = Vec::new();
        if can_add {
            buttons.push(Btn::new("Add to archive", Some("add")));
        }
        buttons.push(Btn::new("Overwrite", Some("overwrite")));
        buttons.push(Btn::new("Cancel", None));
        let spec = Spec::new(
            "Pack files",
            vec![format!("\"{}\" already exists.", last_component(target))],
            buttons,
        );
        let req = req.clone();
        self.ask(spec, move |app, a| {
            let Some(v) = a.value else {
                return;
            };
            let mut again = req;
            if let JobRequest::Pack { overwrite, add, .. } = &mut again {
                if v == "add" {
                    *add = true;
                } else {
                    *overwrite = true;
                }
            }
            let add = v == "add";
            app.run_job_pub(again, source, move |app, done| {
                app.pack_added = add;
                if let Some(t) = then {
                    t(app, done);
                }
            });
        });
        true
    }

    pub fn pack_key(&mut self, text: &str, _m: SlintMods) -> bool {
        if self.dialogs.is_open() {
            return false;
        }
        match text {
            "\u{1b}" => self.pack_close(),
            "\n" | "\r" => self.pack_ok(),
            _ => return false,
        }
        true
    }

    /// Puts the dialog on screen; true while it is open.
    pub(crate) fn render_pack(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(pk) = &mut self.pack else {
            if ui.get_packcfg().open {
                ui.set_packcfg(PackInfo::default());
            }
            return false;
        };
        if !std::mem::take(&mut pk.dirty) {
            return true;
        }
        let names: Vec<SharedString> = PACK_FORMATS.iter().map(|f| f.1.into()).collect();
        ui.set_packcfg(PackInfo {
            open: true,
            text: pack_dialog_text(&pk.sources).into(),
            formats: ModelRc::new(VecModel::from(names)),
            format: pk.format as i32,
            can_encrypt: PACK_FORMATS[pk.format].0 == "zip",
            encrypt: pk.encrypt,
            method: pk.method as i32,
            linux: cfg!(target_os = "linux"),
            error: pk.error.as_str().into(),
        });
        true
    }

    // ------------------------------------------------------------------ edit and upload back

    /// `edit://changed`: the edited copy of a file in an archive changed.
    pub(crate) fn edit_changed(&mut self, p: &serde_json::Value) {
        let Some(id) = p.get("id").and_then(|v| v.as_u64()) else {
            return;
        };
        let s = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let (location, name) = (s("location"), s("name"));
        let texts = edit_texts(&location, &name);
        let server = fxfm_ui_model::location::parse_remote(&location).map(|r| r.server);
        self.ask(
            Spec::new("Edit", vec![texts.upload], yes_no()),
            move |app, a| {
                if a.value.is_none() {
                    api::edit_confirm(&app.state, id, false);
                    return;
                }
                app.upload_back(id, name, texts.conflict, server, false);
            },
        );
    }

    fn upload_back(
        &mut self,
        id: u64,
        name: String,
        conflict: String,
        server: Option<String>,
        force: bool,
    ) {
        match api::upload_back(&self.state, id, force) {
            Ok(job) => {
                self.track_job(job, "upload", move |app, done| {
                    let ok = upload_succeeded(done);
                    // The connection broke during the upload: offer to reconnect and retry.
                    let lost = done
                        .error
                        .as_ref()
                        .map(|e| e.to_string())
                        .filter(|e| fxfm_ui_model::remote::connection_lost(e));
                    if let (false, Some(why), Some(_)) = (ok, lost, server.as_ref()) {
                        return app.offer_reconnect(id, name, conflict, server, force, why);
                    }
                    api::edit_confirm(&app.state, id, ok);
                    if !ok {
                        let why = done
                            .error
                            .as_ref()
                            .map(|e| format!(": {e}"))
                            .unwrap_or_default();
                        app.message("Error", &format!("\"{name}\" was not uploaded{why}"));
                    }
                });
            }
            Err(e) if !force && e.starts_with("conflict: ") => {
                self.ask(
                    Spec::new("Edit", vec![conflict.clone()], yes_no()),
                    move |app, a| {
                        if a.value.is_some() {
                            app.upload_back(id, name, conflict, server, true);
                        } else {
                            api::edit_confirm(&app.state, id, false);
                        }
                    },
                );
            }
            Err(e) if server.is_some() && e.starts_with("Not connected to ") => {
                self.offer_reconnect(id, name, conflict, server, force, e);
            }
            Err(e) => {
                api::edit_confirm(&self.state, id, false);
                self.message("Error", &format!("\"{name}\" was not uploaded: {e}"));
            }
        }
    }

    /// A server file whose connection is gone: Reconnect and upload, or Not now (the edit is
    /// then dropped, as in the webview build).
    fn offer_reconnect(
        &mut self,
        id: u64,
        name: String,
        conflict: String,
        server: Option<String>,
        force: bool,
        why: String,
    ) {
        let Some(srv) = server.clone() else {
            return;
        };
        self.ask(
            Spec::new(
                "Edit",
                vec![format!("\"{name}\" was not uploaded: {why}")],
                vec![
                    Btn::new("Reconnect and upload", Some("yes")),
                    Btn::new("Not now", None),
                ],
            ),
            move |app, a| {
                if a.value.is_none() {
                    api::edit_confirm(&app.state, id, false);
                    return;
                }
                app.connect_servers(vec![srv], move |app, ok| {
                    if ok {
                        app.upload_back(id, name, conflict, server, force);
                    } else {
                        api::edit_confirm(&app.state, id, false);
                    }
                });
            },
        );
    }

    /// At start: edited archive copies a previous session did not upload. Keep (default,
    /// also Escape) leaves them for the next start; Discard moves them to the Trash.
    pub(crate) fn pending_edits(&mut self, edits: Vec<PendingEdit>) {
        // (the backend's PendingEdit carries a hash the question does not need)
        if edits.is_empty() {
            return;
        }
        let d = pending_edits_dialog(&edits);
        let mut spec = Spec::new(
            &d.title,
            d.text,
            d.buttons
                .iter()
                .map(|b| Btn::new(&b.label, b.value.as_deref().and_then(known)))
                .collect(),
        );
        spec.default = d.buttons.iter().position(|b| b.default).unwrap_or(0);
        self.ask(spec, move |app, a| match a.value {
            Some("show") => {
                for e in &edits {
                    if let Err(err) = api::reveal_file(&e.local) {
                        app.show_error(err);
                    }
                }
                app.pending_edits(edits);
            }
            Some("discard") => {
                let c = discard_pending_confirm();
                let mut spec = Spec::new(&c.title, vec![c.text], yes_no());
                // Enter and Escape answer No.
                spec.default = 1;
                app.ask(spec, move |app, a| {
                    if a.value.is_none() {
                        return app.pending_edits(edits);
                    }
                    if let Err(e) = api::discard_pending_edits(&app.state) {
                        app.message("Error", &e);
                    }
                });
            }
            _ => {}
        });
    }
}
