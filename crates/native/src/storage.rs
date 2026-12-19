//! Options > Storage (phase 7), as in the webview's `ui/config.js`: Portable (the data folder
//! beside the app, passwords in an encrypted file) or System (the system data folder, passwords
//! in the keychain). Apply moves the files at once, after asking for the master password the
//! move needs (`moveStorage` in `ui/servers.js`).

use crate::app::App;
use crate::dialog::{yes_no, Spec};
use fxfm_backend::api;
use fxfm_backend::remote;
use fxfm_core::storage::StorageMode;
use fxfm_ui_model::serverlist::{storage_master_prompt, MasterPrompt, MasterStatus};

fn mode_id(m: StorageMode) -> &'static str {
    match m {
        StorageMode::Portable => "portable",
        StorageMode::System => "system",
    }
}

impl App {
    /// The Storage radios as shown: 0 Portable, 1 System.
    pub(crate) fn storage_texts(&self) -> (String, String, bool) {
        let s = &self.storage;
        let portable_off = !s.portable_writable && s.mode != StorageMode::Portable;
        let note = if portable_off {
            match &s.portable_dir {
                Some(d) => format!(
                    "Portable is not available: the folder next to fxfm.app is not writable ({d})."
                ),
                None => "Portable is not available: fxfm.app has no folder.".into(),
            }
        } else {
            String::new()
        };
        (format!("Current folder: {}", s.dir), note, !portable_off)
    }

    /// Apply: moves the settings to the chosen mode (0 Portable, 1 System).
    pub(crate) fn storage_apply(&mut self, sel: i32) {
        let mode = if sel == 0 {
            StorageMode::Portable
        } else {
            StorageMode::System
        };
        if mode == self.storage.mode {
            return;
        }
        let target = match mode {
            StorageMode::Portable => self.storage.portable_dir.clone().unwrap_or_default(),
            StorageMode::System => self.storage.system_dir.clone(),
        };
        let text = if mode == StorageMode::System {
            format!("Move all settings to {target}? An older copy there is kept as fxfm.old.")
        } else {
            format!("Move all settings to {target}?")
        };
        self.ask(Spec::new("Storage", vec![text], yes_no()), move |app, a| {
            if a.value.is_some() {
                app.storage_move(mode);
            } else {
                app.storage_shown();
            }
        });
    }

    /// The radios show the current mode again.
    fn storage_shown(&mut self) {
        let m = self.storage.mode;
        if let Some(o) = &mut self.optcfg {
            o.storage = if m == StorageMode::Portable { 0 } else { 1 };
            o.dirty = true;
        }
    }

    fn storage_done(&mut self, r: Result<api::StorageChange, String>) {
        match r {
            Ok(c) => {
                let msg = c.message.clone();
                self.storage = c.info;
                self.storage_shown();
                if !msg.is_empty() {
                    self.message("Storage", &msg);
                }
            }
            Err(e) => {
                self.storage_shown();
                self.message("Error", &format!("Cannot move settings: {e}"));
            }
        }
    }

    fn storage_move(&mut self, mode: StorageMode) {
        let st = remote::master_status(&self.state);
        let status = MasterStatus {
            mode: mode_id(st.mode).into(),
            exists: st.exists,
            unlocked: st.unlocked,
        };
        let need = storage_master_prompt(mode_id(self.storage.mode), mode_id(mode), Some(&status));
        if need == MasterPrompt::None {
            let r = api::set_storage_mode(&self.state, mode, None);
            return self.storage_done(r);
        }
        let labels = if need == MasterPrompt::New {
            vec![
                "In portable mode saved passwords are encrypted with a master password. Choose one:"
                    .to_string(),
                "Repeat it:".to_string(),
            ]
        } else if cfg!(target_os = "linux") {
            vec![
                "Enter the master password to move the saved passwords to the system keyring:"
                    .to_string(),
            ]
        } else {
            vec![
                "Enter the master password to move the saved passwords to the macOS Keychain:"
                    .to_string(),
            ]
        };
        let new = need == MasterPrompt::New;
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
                if new && v.fields[1] != *pw {
                    return Err("The passwords do not match".into());
                }
                match api::set_storage_mode(&app.state, mode, Some(pw.to_string())) {
                    Ok(c) => {
                        app.storage_done(Ok(c));
                        Ok(())
                    }
                    Err(e) => Err(format!("Cannot move settings: {e}")),
                }
            },
            |app, v| {
                if v.is_none() {
                    app.storage_shown();
                }
            },
        );
    }
}
