//! One file panel's state without a toolkit (what `ui/panel.js` keeps): the location and its
//! rows, cursor, marks, quick filter, sort, folder history and quick search.
//!
//! Listing is the shell's job (it may block, so a shell runs it off its UI thread): it calls
//! [`Panel::start_nav`], lists (see [`crate::listing::navigate`]) and hands the result to
//! [`Panel::finish_nav`], which drops answers a newer navigation has overtaken.

use std::collections::{HashMap, HashSet};

use fxfm_core::listing::{Entry, ListError};

use crate::archives::{archive_leave, RemoteArchives};
use crate::history::{filter_match, push_history, HistoryItem};
use crate::listing::{mark_summary, navigate, side_jump, FullRows, NavigateOpts, Navigated};
use crate::location::{
    archive_kind_of, is_search_location, join_location, parent_location, parse_remote,
};
use crate::operations::mask_selects;
use crate::quicksearch::{quick_search_find, QuickSearchRow};
use crate::sort::{next_panel_sort, sort_panel_entries, PanelSort, SortBy};

pub use crate::listing::PanelEntry;

impl QuickSearchRow for PanelEntry {
    fn is_up(&self) -> bool {
        self.up
    }
    fn row_name(&self) -> &str {
        &self.entry.name
    }
}

/// A navigation the shell started ([`Panel::start_nav`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavToken(u64);

/// How [`Panel::finish_nav`] went.
#[derive(Clone, Debug, PartialEq)]
pub enum NavOutcome {
    /// The panel shows the new listing.
    Done,
    /// A newer navigation took over: nothing changed (callers must not act on it).
    Superseded,
    /// Listing failed; the panel is unchanged (the shell reports the error).
    Failed(ListError),
}

/// What Enter on the cursor row asks the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum EnterAction {
    Nothing,
    /// Navigate there (cursor on `cursor_name` when given).
    Go {
        location: String,
        cursor_name: Option<String>,
    },
    /// Open with the default app.
    OpenDefault(String),
    /// An archive on a server: download a tracked copy, then enter it.
    RemoteArchive(String),
    /// A link on a server: open it; when the backend says it is a folder, enter it instead.
    OpenLink(String),
    /// A search result on a volume that is not mounted.
    Message(String),
}

/// Keys a panel handles itself (not remappable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
}

#[derive(Clone, Debug, Default)]
pub struct Panel {
    /// Where the panel is ("" before the first listing).
    pub location: String,
    /// The listing as received (hidden items included).
    raw: Vec<PanelEntry>,
    /// The rows shown: hidden items and the filter applied, sorted, "[..]" first.
    pub entries: Vec<PanelEntry>,
    pub cursor: usize,
    /// Marked names.
    pub marked: HashSet<String>,
    /// Computed folder sizes by name (Space on a folder).
    pub dir_sizes: HashMap<String, u64>,
    /// Quick filter (Ctrl+S); "" shows everything.
    pub filter: String,
    pub sort: PanelSort,
    pub show_hidden: bool,
    /// Places before (newest last) and after, for Alt+Left / Alt+Right.
    pub back: Vec<HistoryItem>,
    pub forward: Vec<HistoryItem>,
    /// A status message instead of the cursor's details (cleared when the cursor moves).
    pub message: Option<String>,
    nav_seq: u64,
    /// The location of the navigation the user started and is still waiting for.
    pending: Option<(u64, String, bool)>,
    /// Quick search text while its box is open.
    quick: Option<String>,
}

impl Panel {
    pub fn new(sort: PanelSort, show_hidden: bool) -> Panel {
        Panel {
            sort,
            show_hidden,
            ..Panel::default()
        }
    }

    pub fn cursor_entry(&self) -> Option<&PanelEntry> {
        self.entries.get(self.cursor)
    }

    /// The cursor row's name (None on "[..]" or in an empty panel).
    pub fn cursor_name(&self) -> Option<&str> {
        self.cursor_entry()
            .filter(|e| !e.up)
            .map(|e| e.entry.name.as_str())
    }

    // ------------------------------------------------------------------ navigation

    /// Where a navigation the user started is going, while its listing has not arrived.
    pub fn pending_target(&self) -> Option<&str> {
        self.pending.as_ref().map(|(_, t, _)| t.as_str())
    }

    /// A user navigation to `target` (`refresh`: a re-list of the current folder, which never
    /// replaces a navigation the user started: then None). The shell lists and calls
    /// [`Panel::finish_nav`].
    pub fn start_nav(&mut self, target: &str, refresh: bool) -> Option<NavToken> {
        if refresh && self.pending.is_some() {
            return None;
        }
        if !refresh {
            self.quick_search_end();
        }
        self.nav_seq += 1;
        if !refresh {
            self.pending = Some((self.nav_seq, target.to_string(), true));
        }
        Some(NavToken(self.nav_seq))
    }

    /// Applies the listing of navigation `token`. `history`: a move is recorded for Back
    /// (false for Back/Forward themselves).
    pub fn finish_nav(
        &mut self,
        token: NavToken,
        result: Result<Navigated, ListError>,
        history: bool,
    ) -> NavOutcome {
        if token.0 != self.nav_seq {
            return NavOutcome::Superseded;
        }
        self.pending = None;
        let nav = match result {
            Ok(n) => n,
            Err(e) => return NavOutcome::Failed(e),
        };
        let rows = nav.entries.into_iter().map(PanelEntry::new).collect();
        self.show(nav.location, rows, nav.cursor_name, history);
        NavOutcome::Done
    }

    /// Every row of the listing, also those the filter and hidden files hide.
    pub fn raw(&self) -> &[PanelEntry] {
        &self.raw
    }

    /// Ends navigation `token` with rows the shell made (a results list); `None`: it failed
    /// (the panel stays). False when a newer navigation superseded it.
    pub fn finish_rows(
        &mut self,
        token: NavToken,
        rows: Option<(String, Vec<PanelEntry>)>,
        cursor_name: Option<String>,
        history: bool,
    ) -> bool {
        if token.0 != self.nav_seq {
            return false;
        }
        self.pending = None;
        match rows {
            Some((location, rows)) => {
                self.show(location, rows, cursor_name, history);
                true
            }
            None => false,
        }
    }

    /// Shows `rows` as the listing of `location` (a navigation's result, or rows the shell made
    /// itself, such as search results). Moving elsewhere records history and clears the filter,
    /// marks and folder sizes; the cursor goes to `cursor_name`.
    pub fn show(
        &mut self,
        location: String,
        rows: Vec<PanelEntry>,
        cursor_name: Option<String>,
        history: bool,
    ) {
        let moved = location != self.location;
        if moved {
            // A new place for Back (not a results list, not when Back/Forward itself moved).
            if history && !self.location.is_empty() && !is_search_location(&self.location) {
                let from = HistoryItem {
                    location: self.location.clone(),
                    cursor_name: self.cursor_name().map(str::to_string),
                };
                self.back = push_history(&self.back, from);
                self.forward.clear();
            }
            self.filter.clear();
            self.marked.clear();
            self.dir_sizes.clear();
        }
        self.location = location;
        self.raw = rows;
        self.message = None;
        let fallback = if moved { 0 } else { self.cursor };
        self.rebuild(cursor_name.as_deref(), fallback);
    }

    /// Synchronous navigation (tests, and shells that list on the spot): [`navigate`] with
    /// `list` and `nearest`, then [`Panel::finish_nav`].
    pub fn go(
        &mut self,
        target: &str,
        cursor_name: Option<&str>,
        list: &dyn Fn(&str) -> Result<Vec<Entry>, ListError>,
        nearest: Option<&crate::listing::NearestFn>,
        history: bool,
    ) -> NavOutcome {
        let Some(token) = self.start_nav(target, false) else {
            return NavOutcome::Superseded;
        };
        let opts = NavigateOpts {
            cursor_name: cursor_name.map(str::to_string),
            nearest,
        };
        let r = navigate(&self.location, target, list, &opts);
        self.finish_nav(token, r, history)
    }

    /// Where Backspace / "[..]" goes: nothing at "/" or a server root; the results list goes
    /// back where it came from (`results_back`); a server archive's copy back to the server.
    pub fn parent_target(
        &self,
        remote_archives: &RemoteArchives,
        results_back: Option<&HistoryItem>,
    ) -> Option<HistoryItem> {
        if is_search_location(&self.location) {
            return results_back.cloned();
        }
        if let Some(left) = archive_leave(&self.location, remote_archives) {
            return Some(HistoryItem {
                location: left.location,
                cursor_name: Some(left.cursor),
            });
        }
        if self.location == "/" {
            return None;
        }
        parent_location(&self.location).map(|location| HistoryItem {
            location,
            cursor_name: None,
        })
    }

    /// What Enter on the cursor row does (TC).
    pub fn enter_action(
        &self,
        remote_archives: &RemoteArchives,
        results_back: Option<&HistoryItem>,
    ) -> EnterAction {
        let Some(e) = self.cursor_entry() else {
            return EnterAction::Nothing;
        };
        if e.up {
            return match self.parent_target(remote_archives, results_back) {
                Some(h) => EnterAction::Go {
                    location: h.location,
                    cursor_name: h.cursor_name,
                },
                None => EnterAction::Nothing,
            };
        }
        // A search result (file or folder): its folder, cursor on it.
        if is_search_location(&self.location) {
            return self.result_target();
        }
        let path = join_location(&self.location, &e.entry.name);
        if e.entry.is_dir {
            return EnterAction::Go {
                location: path,
                cursor_name: None,
            };
        }
        let remote = parse_remote(&self.location).is_some();
        // An archive opens as a folder (also nested); on a server it is downloaded first.
        if archive_kind_of(&e.entry.name).is_some() {
            return if remote {
                EnterAction::RemoteArchive(path)
            } else {
                EnterAction::Go {
                    location: path,
                    cursor_name: None,
                }
            };
        }
        if e.entry.is_symlink && remote {
            return EnterAction::OpenLink(path);
        }
        EnterAction::OpenDefault(path)
    }

    /// Enter / Ctrl+PgUp on a search result: its folder with the cursor on it.
    pub fn result_target(&self) -> EnterAction {
        let Some(e) = self.cursor_entry().filter(|e| !e.up) else {
            return EnterAction::Nothing;
        };
        let Some(path) = &e.path else {
            return EnterAction::Nothing;
        };
        let (folder, name) = match path.rfind('/') {
            Some(0) => ("/".to_string(), path[1..].to_string()),
            Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
            None => return EnterAction::Nothing,
        };
        EnterAction::Go {
            location: folder,
            cursor_name: Some(name),
        }
    }

    /// Alt+Left (`dir` < 0) / Alt+Right: the place to go, or None at the end of the history.
    /// After the navigation succeeds, call [`Panel::history_moved`].
    pub fn history_target(&self, dir: i32) -> Option<HistoryItem> {
        let from = if dir < 0 { &self.back } else { &self.forward };
        from.last().cloned()
    }

    /// Records a Back/Forward step after its navigation (made with `history: false`)
    /// succeeded; `here` is where the panel was before.
    pub fn history_moved(&mut self, dir: i32, here: HistoryItem) {
        let keep = !is_search_location(&here.location);
        if dir < 0 {
            self.back.pop();
            if keep {
                self.forward = push_history(&self.forward, here);
            }
        } else {
            self.forward.pop();
            if keep {
                self.back = push_history(&self.back, here);
            }
        }
    }

    /// Alt+Down list: jumped to `back[index]` (after its navigation succeeded); the places
    /// skipped move to Forward as repeated Back would.
    pub fn history_jumped(&mut self, index: usize, here: HistoryItem) {
        if index >= self.back.len() {
            return;
        }
        let skipped: Vec<HistoryItem> = self.back.split_off(index + 1).into_iter().rev().collect();
        self.back.truncate(index);
        let mut fwd = std::mem::take(&mut self.forward);
        if !is_search_location(&here.location) {
            fwd = push_history(&fwd, here);
        }
        for h in skipped {
            fwd = push_history(&fwd, h);
        }
        self.forward = fwd;
    }

    // ------------------------------------------------------------------ rows

    /// Rebuilds the rows (hidden items, filter, sort, "[..]") and puts the cursor on
    /// `cursor_name`, or at `fallback` when that name is not listed. Marks of rows no longer
    /// shown go: no command acts on what cannot be seen.
    pub fn rebuild(&mut self, cursor_name: Option<&str>, fallback: usize) {
        let matching: Vec<&PanelEntry> = self
            .raw
            .iter()
            .filter(|e| self.show_hidden || !e.entry.hidden)
            .filter(|e| self.filter.is_empty() || filter_match(&e.entry.name, &self.filter))
            .collect();
        let plain: Vec<Entry> = matching.iter().map(|e| e.entry.clone()).collect();
        let by_name: HashMap<&str, &PanelEntry> = matching
            .iter()
            .map(|e| (e.entry.name.as_str(), *e))
            .collect();
        let shown: Vec<PanelEntry> = sort_panel_entries(&plain, self.sort, &self.dir_sizes)
            .into_iter()
            .map(|e| {
                by_name
                    .get(e.name.as_str())
                    .map_or_else(|| PanelEntry::new(e.clone()), |p| (*p).clone())
            })
            .collect();
        let names: HashSet<&str> = shown.iter().map(|e| e.entry.name.as_str()).collect();
        self.marked.retain(|n| names.contains(n.as_str()));
        // No "[..]" where there is no parent: "/" and a server root. The results list has one.
        let no_parent = self.location == "/" || parent_location(&self.location).is_none();
        self.entries = if no_parent && !is_search_location(&self.location) {
            shown
        } else {
            std::iter::once(PanelEntry::up_row()).chain(shown).collect()
        };
        let found =
            cursor_name.and_then(|n| self.entries.iter().position(|e| !e.up && e.entry.name == n));
        self.cursor = found.unwrap_or_else(|| fallback.min(self.entries.len().saturating_sub(1)));
    }

    /// How many rows are filtered out: `(shown, visible)` while a filter is on.
    pub fn filter_count(&self) -> Option<(usize, usize)> {
        if self.filter.is_empty() {
            return None;
        }
        let visible = self
            .raw
            .iter()
            .filter(|e| self.show_hidden || !e.entry.hidden)
            .count();
        let shown = self.entries.iter().filter(|e| !e.up).count();
        Some((shown, visible))
    }

    pub fn set_filter(&mut self, text: &str) {
        self.filter = text.to_string();
        let name = self.cursor_name().map(str::to_string);
        self.rebuild(name.as_deref(), 0);
    }

    pub fn set_show_hidden(&mut self, on: bool) {
        self.show_hidden = on;
        self.rebuild_keeping_cursor();
    }

    /// Ctrl+F3…F7 or a sort tab: that mode, or the same one turned round (TC).
    pub fn sort_by(&mut self, by: SortBy) {
        self.set_sort(next_panel_sort(self.sort, by));
    }

    /// Puts the rows in `sort` order, keeping the cursor on its entry and the marks.
    pub fn set_sort(&mut self, sort: PanelSort) {
        self.sort = sort;
        self.rebuild_keeping_cursor();
    }

    fn rebuild_keeping_cursor(&mut self) {
        let name = self.cursor_name().map(str::to_string);
        let at = self.cursor;
        self.rebuild(name.as_deref(), at);
    }

    /// A marked folder's size arrived (for the listing of `location`); sorted by size, the
    /// folder moves to its place.
    pub fn set_dir_size(&mut self, location: &str, name: &str, bytes: u64) {
        if location != self.location {
            return;
        }
        self.dir_sizes.insert(name.to_string(), bytes);
        if self.sort.by == SortBy::Size {
            self.rebuild_keeping_cursor();
        }
    }

    // ------------------------------------------------------------------ cursor

    pub fn set_cursor(&mut self, i: i64) {
        if self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() as i64 - 1;
        self.cursor = i.clamp(0, last) as usize;
        self.message = None;
    }

    /// A cursor key. `page`: rows per page; `visible`: the rows fully in view (Left/Right
    /// jump to the first/last of them, then a page further, as TC does).
    pub fn key(&mut self, key: PanelKey, page: usize, visible: FullRows) {
        let c = self.cursor as i64;
        let page = page.max(1) as i64;
        let to = match key {
            PanelKey::Up => c - 1,
            PanelKey::Down => c + 1,
            PanelKey::PageUp => c - page,
            PanelKey::PageDown => c + page,
            PanelKey::Home => 0,
            PanelKey::End => self.entries.len() as i64 - 1,
            PanelKey::Left | PanelKey::Right => side_jump(
                c,
                visible.first as i64,
                visible.last as i64,
                if key == PanelKey::Left { -1 } else { 1 },
            ),
        };
        self.set_cursor(to);
    }

    // ------------------------------------------------------------------ marking

    /// Space/Insert: toggles the cursor row and moves down. Returns a folder that was just
    /// marked (the shell computes its size: [`Panel::set_dir_size`]).
    pub fn toggle_mark(&mut self) -> Option<PanelEntry> {
        let mut size_me = None;
        if let Some(e) = self.cursor_entry().filter(|e| !e.up).cloned() {
            if !self.marked.remove(&e.entry.name) {
                self.marked.insert(e.entry.name.clone());
                if e.entry.is_dir {
                    size_me = Some(e);
                }
            }
        }
        self.set_cursor(self.cursor as i64 + 1);
        size_me
    }

    /// Ctrl+click: marks or unmarks row `i`.
    pub fn toggle_at(&mut self, i: usize) {
        if let Some(e) = self.entries.get(i).filter(|e| !e.up) {
            let n = e.entry.name.clone();
            if !self.marked.remove(&n) {
                self.marked.insert(n);
            }
        }
    }

    /// Shift+click: marks rows `a` to `b` (both included; "[..]" stays unmarked).
    pub fn mark_range(&mut self, a: usize, b: usize) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        for e in self.entries.iter().skip(lo).take(hi + 1 - lo) {
            if !e.up {
                self.marked.insert(e.entry.name.clone());
            }
        }
    }

    pub fn mark_all(&mut self) {
        for e in self.entries.iter().filter(|e| !e.up) {
            self.marked.insert(e.entry.name.clone());
        }
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    pub fn invert_marks(&mut self) {
        for e in self.entries.iter().filter(|e| !e.up) {
            if !self.marked.remove(&e.entry.name) {
                self.marked.insert(e.entry.name.clone());
            }
        }
    }

    /// Marks (`on`) or unmarks the rows `mask` selects (folders only through "name/"
    /// patterns). Returns the folders newly marked, to be sized.
    pub fn mark_mask(&mut self, mask: &str, on: bool) -> Vec<PanelEntry> {
        let mut size_me = Vec::new();
        for e in self
            .entries
            .iter()
            .filter(|e| !e.up && mask_selects(e, mask))
        {
            if !on {
                self.marked.remove(&e.entry.name);
            } else if self.marked.insert(e.entry.name.clone()) && e.entry.is_dir {
                size_me.push(e.clone());
            }
        }
        size_me
    }

    /// The status line: what is marked of what is listed (TC).
    pub fn summary(&self) -> String {
        mark_summary(&self.entries, &self.marked, &self.dir_sizes)
    }

    // ------------------------------------------------------------------ quick search

    /// The quick search text while its box is open.
    pub fn quick_search_text(&self) -> Option<&str> {
        self.quick.as_deref()
    }

    /// Adds `ch` and puts the cursor on the first name starting with the text. A character
    /// that matches nothing is not added (TC); returns the missed text then (the box shows it).
    pub fn quick_search_type(&mut self, ch: &str) -> Option<String> {
        let text = format!("{}{ch}", self.quick.as_deref().unwrap_or(""));
        match quick_search_find(&self.entries, &text, 0, 1) {
            Some(i) => {
                self.quick = Some(text);
                self.set_cursor(i as i64);
                None
            }
            None => {
                self.quick.get_or_insert_with(String::new);
                Some(text)
            }
        }
    }

    /// Backspace: drops the last character; the cursor goes to the first match of the rest.
    pub fn quick_search_back(&mut self) {
        let Some(text) = self.quick.as_mut().filter(|t| !t.is_empty()) else {
            return;
        };
        text.pop();
        let text = text.clone();
        if let Some(i) = quick_search_find(&self.entries, &text, 0, 1) {
            self.set_cursor(i as i64);
        }
    }

    /// Up/Down while searching: the previous/next name with the same start, wrapping.
    pub fn quick_search_step(&mut self, dir: i32) {
        let text = self.quick.clone().unwrap_or_default();
        if let Some(i) = quick_search_find(&self.entries, &text, self.cursor, dir) {
            self.set_cursor(i as i64);
        }
    }

    /// Closes the box (Escape, a 3 s pause, a navigation).
    pub fn quick_search_end(&mut self) {
        self.quick = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::NearestFn;

    fn e(name: &str, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir: dir,
            is_symlink: false,
            size: name.len() as u64,
            mtime: 0,
            mode: 0,
            hidden: name.starts_with('.'),
        }
    }

    /// A small tree: /, /a (b/, c.txt, .h, z.zip), /a/b (x).
    fn fs(loc: &str) -> Result<Vec<Entry>, ListError> {
        match loc {
            "/" => Ok(vec![e("a", true)]),
            "/a" => Ok(vec![
                e("c.txt", false),
                e("b", true),
                e(".h", false),
                e("z.zip", false),
            ]),
            "/a/b" => Ok(vec![e("x", false)]),
            other => Err(ListError::NotFound(other.into())),
        }
    }

    fn names(p: &Panel) -> Vec<&str> {
        p.entries.iter().map(|e| e.entry.name.as_str()).collect()
    }

    fn panel_at(loc: &str) -> Panel {
        let mut p = Panel::new(PanelSort::default(), false);
        assert_eq!(p.go(loc, None, &fs, None, true), NavOutcome::Done);
        p
    }

    #[test]
    fn rows_sorted_folders_first_with_up_row_and_no_hidden() {
        let p = panel_at("/a");
        assert_eq!(names(&p), ["..", "b", "c.txt", "z.zip"]);
        assert_eq!(p.cursor, 0);
        // "/" has no "[..]".
        assert_eq!(names(&panel_at("/")), ["a"]);
        let mut p = panel_at("/a");
        p.set_show_hidden(true);
        assert_eq!(names(&p), ["..", "b", ".h", "c.txt", "z.zip"]);
    }

    #[test]
    fn going_up_puts_the_cursor_on_the_folder_we_left_and_records_history() {
        let mut p = panel_at("/a/b");
        p.go("/a", None, &fs, None, true);
        assert_eq!(p.cursor_name(), Some("b"));
        assert_eq!(p.back.last().map(|h| h.location.as_str()), Some("/a/b"));
        assert!(p.forward.is_empty());
        // Back, then Forward.
        let here = HistoryItem {
            location: p.location.clone(),
            cursor_name: p.cursor_name().map(str::to_string),
        };
        let to = p.history_target(-1).unwrap();
        p.go(&to.location, to.cursor_name.as_deref(), &fs, None, false);
        p.history_moved(-1, here);
        assert_eq!(p.location, "/a/b");
        assert!(p.back.is_empty());
        assert_eq!(p.forward.last().unwrap().cursor_name.as_deref(), Some("b"));
        assert_eq!(p.history_target(1).unwrap().location, "/a");
    }

    #[test]
    fn a_move_clears_marks_filter_and_sizes_a_refresh_keeps_them() {
        let mut p = panel_at("/a");
        p.set_cursor(2);
        p.toggle_mark();
        p.set_dir_size("/a", "b", 7);
        assert_eq!(p.marked.len(), 1);
        // Refresh: same place, marks and cursor stay.
        let t = p.start_nav("/a", true).unwrap();
        let r = navigate("/a", "/a", &fs, &NavigateOpts::default());
        p.finish_nav(t, r, true);
        assert_eq!(p.marked.len(), 1);
        assert_eq!(p.cursor, 3);
        p.go("/a/b", None, &fs, None, true);
        assert!(p.marked.is_empty() && p.dir_sizes.is_empty() && p.filter.is_empty());
    }

    #[test]
    fn a_newer_navigation_wins_and_a_refresh_never_replaces_one() {
        let mut p = panel_at("/a");
        let first = p.start_nav("/a/b", false).unwrap();
        assert_eq!(p.start_nav("/a", true), None, "refresh while navigating");
        let second = p.start_nav("/", false).unwrap();
        let r = navigate("/a", "/a/b", &fs, &NavigateOpts::default());
        assert_eq!(p.finish_nav(first, r, true), NavOutcome::Superseded);
        assert_eq!(p.location, "/a");
        let r = navigate("/a", "/", &fs, &NavigateOpts::default());
        assert_eq!(p.finish_nav(second, r, true), NavOutcome::Done);
        assert_eq!(p.location, "/");
    }

    #[test]
    fn a_failed_listing_changes_nothing_and_nearest_falls_back() {
        let mut p = panel_at("/a");
        assert!(matches!(
            p.go("/gone", None, &fs, None, true),
            NavOutcome::Failed(ListError::NotFound(_))
        ));
        assert_eq!(p.location, "/a");
        let nearest: &NearestFn = &|_| Ok("/a".to_string());
        assert_eq!(
            p.go("/a/zz", None, &fs, Some(nearest), true),
            NavOutcome::Done
        );
        assert_eq!(p.location, "/a");
    }

    #[test]
    fn marking_skips_the_up_row_and_reports_folders_to_size() {
        let mut p = panel_at("/a");
        assert_eq!(p.toggle_mark(), None, "[..] is not marked");
        assert_eq!(p.cursor, 1);
        assert_eq!(p.toggle_mark().map(|e| e.entry.name), Some("b".into()));
        assert_eq!(p.toggle_mark(), None, "a file needs no size");
        assert_eq!(p.marked.len(), 2);
        p.invert_marks();
        assert_eq!(p.marked, HashSet::from(["z.zip".to_string()]));
        p.mark_range(3, 0);
        assert_eq!(p.marked.len(), 3);
        p.clear_marks();
        let sized = p.mark_mask("*.txt b/", true);
        assert_eq!(p.marked.len(), 2);
        assert_eq!(sized.len(), 1);
        p.mark_mask("*.txt", false);
        assert_eq!(p.marked, HashSet::from(["b".to_string()]));
        assert!(p.summary().contains("dir(s)"));
    }

    #[test]
    fn filter_hides_rows_and_their_marks() {
        let mut p = panel_at("/a");
        p.mark_all();
        p.set_filter("*.txt");
        assert_eq!(names(&p), ["..", "c.txt"]);
        assert_eq!(p.marked, HashSet::from(["c.txt".to_string()]));
        assert_eq!(p.filter_count(), Some((1, 3)));
        p.set_filter("");
        assert_eq!(p.filter_count(), None);
        assert_eq!(names(&p).len(), 4);
    }

    #[test]
    fn sorting_keeps_the_cursor_on_its_row() {
        let mut p = panel_at("/a");
        p.set_cursor(3);
        assert_eq!(p.cursor_name(), Some("z.zip"));
        p.sort_by(SortBy::Name);
        assert!(p.sort.desc);
        assert_eq!(p.cursor_name(), Some("z.zip"));
        assert_eq!(names(&p), ["..", "b", "z.zip", "c.txt"]);
    }

    #[test]
    fn cursor_keys_clamp_and_side_jump() {
        let mut p = panel_at("/a");
        let view = FullRows { first: 0, last: 1 };
        p.key(PanelKey::End, 2, view);
        assert_eq!(p.cursor, 3);
        p.key(PanelKey::PageDown, 2, view);
        assert_eq!(p.cursor, 3);
        p.key(PanelKey::Home, 2, view);
        p.key(PanelKey::Up, 2, view);
        assert_eq!(p.cursor, 0);
        p.key(PanelKey::Right, 2, view);
        assert_eq!(p.cursor, 1, "to the last fully visible row");
        p.key(PanelKey::Right, 2, view);
        assert_eq!(p.cursor, 3, "then a page further");
    }

    #[test]
    fn enter_decides_by_row_kind() {
        let none = RemoteArchives::new();
        let mut p = panel_at("/a");
        let go = |l: &str, c: Option<&str>| EnterAction::Go {
            location: l.into(),
            cursor_name: c.map(str::to_string),
        };
        assert_eq!(p.enter_action(&none, None), go("/", None));
        p.set_cursor(1);
        assert_eq!(p.enter_action(&none, None), go("/a/b", None));
        p.set_cursor(2);
        assert_eq!(
            p.enter_action(&none, None),
            EnterAction::OpenDefault("/a/c.txt".into())
        );
        p.set_cursor(3);
        assert_eq!(p.enter_action(&none, None), go("/a/z.zip", None));
        // On a server an archive is downloaded first; a link is opened (or entered).
        let mut s = Panel::new(PanelSort::default(), false);
        let mut link = e("l", false);
        link.is_symlink = true;
        s.show(
            "sftp://m/w".into(),
            vec![PanelEntry::new(e("p.zip", false)), PanelEntry::new(link)],
            None,
            true,
        );
        s.set_cursor(1);
        assert_eq!(s.cursor_name(), Some("l"));
        assert_eq!(
            s.enter_action(&none, None),
            EnterAction::OpenLink("sftp://m/w/l".into())
        );
        s.set_cursor(2);
        assert_eq!(
            s.enter_action(&none, None),
            EnterAction::RemoteArchive("sftp://m/w/p.zip".into())
        );
        // The root of a server archive's copy goes back to the server folder.
        let arcs = RemoteArchives::from([("/tmp/1/p.zip".to_string(), "sftp://m/w".to_string())]);
        let mut c = Panel::new(PanelSort::default(), false);
        c.show("/tmp/1/p.zip".into(), vec![], None, true);
        assert_eq!(c.enter_action(&arcs, None), go("sftp://m/w", Some("p.zip")));
    }

    #[test]
    fn search_results_go_to_their_folder_and_back() {
        let mut p = panel_at("/a");
        let mut r = PanelEntry::new(e("~/d/f.txt", false));
        r.path = Some("/Users/x/d/f.txt".into());
        p.show(crate::location::SEARCH_LOCATION.into(), vec![r], None, true);
        assert_eq!(names(&p), ["..", "~/d/f.txt"]);
        let back = HistoryItem {
            location: "/a".into(),
            cursor_name: Some("b".into()),
        };
        let none = RemoteArchives::new();
        assert_eq!(
            p.enter_action(&none, Some(&back)),
            EnterAction::Go {
                location: "/a".into(),
                cursor_name: Some("b".into())
            }
        );
        p.set_cursor(1);
        assert_eq!(
            p.enter_action(&none, Some(&back)),
            EnterAction::Go {
                location: "/Users/x/d".into(),
                cursor_name: Some("f.txt".into())
            }
        );
        // Leaving the results list adds no history entry for it.
        let before = p.back.len();
        p.go("/a/b", None, &fs, None, true);
        assert_eq!(p.back.len(), before);
    }

    #[test]
    fn quick_search_types_steps_and_keeps_misses_out() {
        let mut p = panel_at("/a");
        assert_eq!(p.quick_search_type("c"), None);
        assert_eq!(p.cursor_name(), Some("c.txt"));
        assert_eq!(p.quick_search_type("q"), Some("cq".into()));
        assert_eq!(p.quick_search_text(), Some("c"));
        p.quick_search_back();
        assert_eq!(p.quick_search_text(), Some(""));
        p.quick_search_end();
        assert_eq!(p.quick_search_text(), None);
        // A navigation closes the box.
        p.quick_search_type("b");
        p.go("/a/b", None, &fs, None, true);
        assert_eq!(p.quick_search_text(), None);
    }

    #[test]
    fn jumping_back_several_places_moves_them_to_forward() {
        let mut p = panel_at("/");
        p.go("/a", None, &fs, None, true);
        p.go("/a/b", None, &fs, None, true);
        assert_eq!(p.back.len(), 2);
        let here = HistoryItem {
            location: "/a/b".into(),
            cursor_name: None,
        };
        p.go("/", None, &fs, None, false);
        p.history_jumped(0, here);
        assert!(p.back.is_empty());
        let fwd: Vec<&str> = p.forward.iter().map(|h| h.location.as_str()).collect();
        assert_eq!(fwd, ["/a/b", "/a"]);
    }
}
