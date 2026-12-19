//! Options > Search (the index), as the Search section of `configureOptions` in
//! `ui/config.js`: index on/off, volumes, excluded folders, archives and the timing numbers go
//! to the edited settings (OK saves); Refresh now, Retry and Rebuild index act at once.

use crate::app::{later, App};
use crate::{OptSearch, SearchVolRow};
use fxfm_backend::api;
use fxfm_core::config::SearchVolume;
use fxfm_ui_model::drives::{search_settings_patch, SearchChange};
use fxfm_ui_model::format::group_thousands;
use fxfm_ui_model::listing::{format_date, local_utc_offset};
use fxfm_ui_model::results::{IndexState, SearchStatus};
use fxfm_ui_model::volumes::VolKind;
use slint::{ModelRc, SharedString, VecModel};

fn strings(v: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

impl App {
    /// Reads the index state for the open Options dialog (off the UI thread).
    pub(crate) fn opt_search_reload(&mut self) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let status = serde_json::to_value(state.search.status())
                .ok()
                .and_then(|v| serde_json::from_value::<SearchStatus>(v).ok());
            if let Some(s) = status {
                later(move |app| app.opt_search_status(s));
            }
        });
    }

    /// A `search://status` (or the answer above): the Search section shows it.
    pub(crate) fn opt_search_status(&mut self, s: SearchStatus) {
        if let Some(o) = self.optcfg.as_mut() {
            o.search = Some(s);
            o.dirty = true;
        }
    }

    /// The number fields when the dialog opens.
    pub(crate) fn opt_search_fields(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let s = &self.settings.search;
        ui.set_opt_s_gz(s.gz_limit_mb.to_string().into());
        ui.set_opt_s_hours(s.network_refresh_hours.to_string().into());
        ui.set_opt_s_unload(s.unload_secs.to_string().into());
    }

    fn opt_search_patch(&mut self, change: SearchChange) {
        if let Some(o) = self.optcfg.as_mut() {
            o.work.search = search_settings_patch(&o.work.search, &change);
            o.dirty = true;
        }
    }

    /// A Search check box: "s-index", "s-archives", "s-netarch", "s-vol:<i>".
    pub(crate) fn opt_search_set(&mut self, id: &str, on: bool) {
        match id {
            "s-index" => self.opt_search_index(on),
            "s-archives" => self.opt_search_patch(SearchChange {
                archives: Some(on),
                ..Default::default()
            }),
            "s-netarch" => self.opt_search_patch(SearchChange {
                network_archives: Some(on),
                ..Default::default()
            }),
            _ => {
                let Some(i) = id
                    .strip_prefix("s-vol:")
                    .and_then(|k| k.parse::<usize>().ok())
                else {
                    return;
                };
                let Some(v) = self
                    .optcfg
                    .as_ref()
                    .and_then(|o| o.search.as_ref())
                    .and_then(|s| s.volumes.get(i))
                    .filter(|v| v.kind != VolKind::Startup)
                    .cloned()
                else {
                    return;
                };
                self.opt_search_patch(SearchChange {
                    volume: Some(SearchVolume {
                        path: v.path,
                        enabled: on,
                    }),
                    ..Default::default()
                });
            }
        }
    }

    /// The index check box shows the kept value again after the user's click was refused: the
    /// box only follows a change of its value, so it is set to what was clicked first.
    fn opt_search_index_back(&mut self, clicked: bool) {
        if let Some(ui) = self.ui.upgrade() {
            let mut s = ui.get_opt_search();
            s.index = clicked;
            ui.set_opt_search(s);
        }
        if let Some(o) = self.optcfg.as_mut() {
            o.dirty = true;
        }
    }

    /// "Index while fxfm is running": on builds the index now (the backend saves that); off
    /// asks first (the index file is deleted on OK).
    fn opt_search_index(&mut self, on: bool) {
        if on {
            if self.settings.search.index != Some(true) {
                if let Err(e) = fxfm_backend::search::commands::search_build(&self.state) {
                    self.opt_search_index_back(true);
                    return self.message("Search", &format!("Cannot build the index: {e}"));
                }
                self.settings.search.index = Some(true);
            }
            self.opt_search_patch(SearchChange {
                index: Some(Some(true)),
                ..Default::default()
            });
            self.opt_search_reload();
            return;
        }
        let spec = crate::dialog::Spec::new(
            "Search",
            vec![
                "Turn off the index? Its file is deleted; searches then walk the current folder."
                    .into(),
            ],
            crate::dialog::yes_no(),
        );
        self.ask(spec, |app, a| {
            if a.value == Some("yes") {
                app.opt_search_patch(SearchChange {
                    index: Some(Some(false)),
                    ..Default::default()
                });
            } else {
                app.opt_search_index_back(false);
            }
        });
    }

    /// A Search button: "s-refresh:<i>", "s-unex:<i>", "s-addex", "s-retry", "s-rebuild",
    /// "s-privacy".
    pub(crate) fn opt_search_button(&mut self, id: &str) {
        let status = self.optcfg.as_ref().and_then(|o| o.search.clone());
        match id {
            "s-addex" => {
                let start = self.home.clone();
                crate::pickers::folder(&start, |app, dir| {
                    if !dir.is_empty() {
                        app.opt_search_patch(SearchChange {
                            add_exclude: Some(dir),
                            ..Default::default()
                        });
                    }
                });
            }
            "s-rebuild" => {
                self.state.search.rebuild(None);
                self.opt_search_reload();
            }
            "s-retry" => {
                for d in status.map(|s| s.denied).unwrap_or_default() {
                    self.state.search.rebuild(Some(d));
                }
                self.opt_search_reload();
            }
            "s-privacy" => {
                if let Err(e) = api::open_fda_settings() {
                    self.show_error(e);
                }
            }
            _ => {
                if let Some(i) = id
                    .strip_prefix("s-unex:")
                    .and_then(|k| k.parse::<usize>().ok())
                {
                    let path = self
                        .optcfg
                        .as_ref()
                        .and_then(|o| o.work.search.exclude.get(i).cloned());
                    if let Some(p) = path {
                        self.opt_search_patch(SearchChange {
                            remove_exclude: Some(p),
                            ..Default::default()
                        });
                    }
                } else if let Some(i) = id
                    .strip_prefix("s-refresh:")
                    .and_then(|k| k.parse::<usize>().ok())
                {
                    if let Some(v) = status.and_then(|s| s.volumes.get(i).cloned()) {
                        self.state.search.refresh(&v.path);
                        self.opt_search_reload();
                    }
                }
            }
        }
    }

    /// OK: the number fields go into the settings (an invalid entry keeps the old value).
    pub(crate) fn opt_search_numbers(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.opt_search_patch(SearchChange {
            gz_limit_mb: Some(ui.get_opt_s_gz().to_string()),
            network_refresh_hours: Some(ui.get_opt_s_hours().to_string()),
            unload_secs: Some(ui.get_opt_s_unload().to_string()),
            ..Default::default()
        });
    }

    /// The Search section for the dialog.
    pub(crate) fn opt_search_info(&self) -> OptSearch {
        let Some(o) = self.optcfg.as_ref() else {
            return OptSearch::default();
        };
        let w = &o.work.search;
        let on = w.index == Some(true);
        let s = o.search.clone().unwrap_or_default();
        let info = match s.state {
            IndexState::Building => "Building index…".to_string(),
            IndexState::Ready => format!(
                "Index: {} files, up to date",
                group_thousands(s.entries as i64)
            ),
            IndexState::NotAsked => "The index has not been built yet. Turn on “Index while fxfm is running” to build it.".to_string(),
            IndexState::Off => String::new(),
        };
        let vols: Vec<SearchVolRow> = s
            .volumes
            .iter()
            .map(|v| {
                let saved = w.volumes.iter().find(|x| x.path == v.path);
                let enabled = saved.map_or(v.enabled, |x| x.enabled);
                let kind = match v.kind {
                    VolKind::Startup => "startup",
                    VolKind::Local => "local",
                    VolKind::Network => "network",
                };
                let state = if on {
                    match v.state.as_str() {
                        "building" => "indexing…",
                        "ready" => "up to date",
                        other => other,
                    }
                } else {
                    "off"
                };
                let mut text = format!(
                    "{} · {kind} · {} files · {state}",
                    v.name,
                    group_thousands(v.entries as i64)
                );
                if v.kind == VolKind::Network && v.refreshed > 0 {
                    text += &format!(
                        " · last refreshed {}",
                        format_date(v.refreshed, local_utc_offset(v.refreshed))
                    );
                }
                if !v.mounted {
                    text += " · not mounted";
                }
                SearchVolRow {
                    text: text.into(),
                    on: v.kind == VolKind::Startup || enabled,
                    fixed: v.kind == VolKind::Startup,
                    network: v.kind == VolKind::Network,
                    refresh_ok: on && v.mounted && enabled,
                }
            })
            .collect();
        OptSearch {
            index: on,
            info: info.into(),
            vols: ModelRc::new(VecModel::from(vols)),
            defaults: if s.exclude_defaults.is_empty() {
                "".into()
            } else {
                format!("Always skipped: {}", s.exclude_defaults.join("  ")).into()
            },
            excludes: strings(w.exclude.iter().cloned()),
            archives: w.archives,
            net_archives: w.network_archives,
            denied: strings(s.denied.iter().cloned()),
            unreadable: strings(s.unreadable.iter().cloned()),
            fda: s.fda_needed,
            on,
        }
    }
}
