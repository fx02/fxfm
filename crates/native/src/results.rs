//! Results lists in a panel (phase 8), as the webview's `ui/app.js`: Ctrl+B Branch view (every
//! file below the folder as one list, named by the path below it) and the Find files list
//! ("Feed to listbox"). The list lives at `SEARCH_LOCATION`; Backspace and Ctrl+B go back to the
//! folder it came from. Refreshing a list drops the items that are gone. Commands that need a
//! folder say so instead of running.

use crate::app::{later, App};
use fxfm_backend::api;
use fxfm_core::listing::Entry;
use fxfm_ui_model::archives::SearchInfo;
use fxfm_ui_model::history::HistoryItem;
use fxfm_ui_model::listing::PanelEntry;
use fxfm_ui_model::location::{is_search_location, SEARCH_LOCATION};
use fxfm_ui_model::panel::NavToken;
use fxfm_ui_model::results::{
    keep_existing, paths_to_check, result_op_refusal, ResultEntry, ResultOp, ResultsBack,
    NOT_IN_RESULTS,
};
use fxfm_ui_model::sync::{branch_entries, branch_status, BranchList};

/// A panel's results list.
#[derive(Clone, Debug)]
pub struct Results {
    pub entries: Vec<ResultEntry>,
    pub query: String,
    pub title: Option<String>,
    /// The folder it came from (Backspace goes there).
    pub back: HistoryItem,
    /// A Ctrl+B list (Ctrl+B on it goes back).
    pub branch: bool,
}

fn row(e: &ResultEntry) -> PanelEntry {
    PanelEntry {
        entry: Entry {
            name: e.name.clone(),
            is_dir: e.is_dir,
            is_symlink: e.is_symlink,
            size: e.size.unwrap_or(0),
            mtime: e.mtime,
            mode: e.mode,
            hidden: e.hidden,
        },
        up: false,
        path: Some(e.path.clone()),
    }
}

impl App {
    /// The results list of side `i` while it shows one.
    pub(crate) fn results_of(&self, i: usize) -> Option<&Results> {
        self.results[i]
            .as_ref()
            .filter(|_| is_search_location(&self.panel_ref(i).location))
    }

    /// What the panel header and the prompt show for a results list.
    pub(crate) fn search_info(&self, i: usize) -> Option<SearchInfo> {
        self.results_of(i).map(|r| SearchInfo {
            query: Some(r.query.clone()),
            title: r.title.clone(),
        })
    }

    /// Where Backspace goes from side `i`'s results list.
    pub(crate) fn results_back(&self, i: usize) -> Option<HistoryItem> {
        self.results_of(i).map(|r| r.back.clone())
    }

    /// For the session: the folder a results list came from.
    pub(crate) fn session_back(&self, i: usize) -> Option<ResultsBack> {
        self.results[i].as_ref().map(|r| ResultsBack {
            location: Some(r.back.location.clone()),
            cursor_name: r.back.cursor_name.clone(),
        })
    }

    /// Shows `r` in side `i` (a new list starts unmarked).
    pub(crate) fn show_results(&mut self, i: usize, r: Results) {
        let first = r.entries.first().map(|e| e.name.clone());
        self.results[i] = Some(r);
        self.panel_mut(i).clear_marks();
        self.go(i, SEARCH_LOCATION, first);
    }

    /// The listing of a results list: the items that still exist.
    pub(crate) fn list_results(
        &mut self,
        i: usize,
        token: NavToken,
        cursor_name: Option<String>,
        history: bool,
    ) {
        let Some(r) = self.results[i].as_ref() else {
            let _ = self.panel_mut(i).finish_rows(token, None, None, history);
            self.show_message("No search results".into());
            return;
        };
        let entries = r.entries.clone();
        std::thread::spawn(move || {
            let existing = api::paths_exist(paths_to_check(&entries));
            let kept = keep_existing(&entries, &existing);
            later(move |app| {
                // Still this list? (A newer list, or a panel swap, replaced it meanwhile:
                // the token alone is per panel, so the entries are compared too.)
                if app.results[i].as_ref().map(|r| &r.entries) != Some(&entries) {
                    let _ = app.panel_mut(i).finish_rows(token, None, None, history);
                    return;
                }
                let rows = kept.iter().map(row).collect();
                let before = app.panel_ref(i).location.clone();
                let done = app.panel_mut(i).finish_rows(
                    token,
                    Some((SEARCH_LOCATION.to_string(), rows)),
                    cursor_name,
                    history,
                );
                if done {
                    if let Some(r) = app.results[i].as_mut() {
                        r.entries = kept;
                    }
                }
                if done && before != SEARCH_LOCATION {
                    app.results_shown(i);
                }
            });
        });
    }

    /// Ctrl+B: every file below the active folder as one list; on that list, back to the
    /// folder. Ctrl+B or Escape while it reads stops it.
    pub(crate) fn branch_view(&mut self) {
        let a = self.active;
        if is_search_location(&self.panel_ref(a).location) {
            match self
                .results_of(a)
                .filter(|r| r.branch)
                .map(|r| r.back.clone())
            {
                Some(b) => self.go(a, &b.location, b.cursor_name),
                None => self.show_message("Branch view needs a folder".into()),
            }
            return;
        }
        if self.branch_busy {
            fxfm_backend::branchview::branch_cancel();
            return;
        }
        let location = self.panel_ref(a).location.clone();
        let back = HistoryItem {
            location: location.clone(),
            cursor_name: self.panel_ref(a).cursor_name().map(str::to_string),
        };
        self.branch_busy = true;
        self.show_message("Branch view: reading… (Esc stops)".into());
        let state = self.state.clone();
        std::thread::spawn(move || {
            let r = fxfm_backend::branchview::branch_list(&state, location.clone())
                .and_then(|l| serde_json::to_value(l).map_err(|e| e.to_string()))
                .and_then(|v| serde_json::from_value::<BranchList>(v).map_err(|e| e.to_string()));
            later(move |app| {
                app.branch_busy = false;
                // The user went elsewhere meanwhile: that panel is theirs now.
                if app.panel_ref(a).location != location {
                    return;
                }
                match r {
                    Ok(found) => {
                        let entries: Vec<ResultEntry> = branch_entries(&found.items)
                            .into_iter()
                            .map(|b| ResultEntry {
                                name: b.name,
                                path: b.path,
                                is_dir: b.is_dir,
                                size: Some(b.size),
                                mtime: b.mtime,
                                hidden: b.hidden,
                                in_archive: b.in_archive,
                                mounted: b.mounted,
                                mode: b.mode,
                                is_symlink: b.is_symlink,
                            })
                            .collect();
                        let shown = fxfm_ui_model::archives::display_location(
                            &location,
                            &app.archives,
                            None,
                        );
                        app.show_results(
                            a,
                            Results {
                                entries,
                                query: String::new(),
                                title: Some(format!("Branch view: {shown}")),
                                back,
                                branch: true,
                            },
                        );
                        app.show_message(branch_status(&found));
                    }
                    Err(e) if e == "cancelled" => {
                        app.show_message("Branch view stopped".into());
                    }
                    Err(e) => app.show_error(format!("Branch view: {e}")),
                }
            });
        });
    }

    /// Escape while Ctrl+B reads: stops it.
    pub(crate) fn escape_stops_branch(&mut self) -> bool {
        if self.branch_busy {
            fxfm_backend::branchview::branch_cancel();
            return true;
        }
        false
    }

    /// In a results list: says the command needs a folder and returns true.
    pub(crate) fn not_in_results(&mut self) -> bool {
        if is_search_location(&self.panel_ref(self.active).location) {
            self.show_message(NOT_IN_RESULTS.into());
            return true;
        }
        false
    }

    /// In a results list: the reason `op` cannot run on `names` (said), else false.
    pub(crate) fn refused_in_results(&mut self, i: usize, names: &[String], op: ResultOp) -> bool {
        let Some(r) = self.results_of(i) else {
            return false;
        };
        let wanted: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
        let picked: Vec<ResultEntry> = r
            .entries
            .iter()
            .filter(|e| wanted.contains(e.name.as_str()))
            .cloned()
            .collect();
        if let Some(why) = result_op_refusal(&picked, op) {
            self.show_message(why.into());
            return true;
        }
        false
    }
}
