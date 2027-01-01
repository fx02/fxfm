//! Folder tabs per panel, as in TC: Ctrl+T opens a tab on the current folder, Ctrl+W closes
//! it, Ctrl+Tab / Ctrl+Shift+Tab go to the next / previous one; a click on a tab opens it and a
//! double click closes it. The strip shows only while a panel has more than one tab.

use crate::app::App;
use crate::Tab;
use fxfm_core::config::SavedTab;
use fxfm_ui_model::location::{is_search_location, last_component};

/// One panel's tabs. The active tab lives in the panel itself; its entry here is refreshed
/// from the panel (`live`) before every change. Empty: a single tab, the panel.
#[derive(Default, Debug, Clone, PartialEq)]
pub(crate) struct FolderTabs {
    pub list: Vec<SavedTab>,
    pub cur: usize,
}

impl FolderTabs {
    /// Tabs from the session: fewer than two is one tab; a bad index points at the last.
    pub fn restored(list: Vec<SavedTab>, cur: usize) -> FolderTabs {
        if list.len() < 2 {
            return FolderTabs::default();
        }
        let cur = cur.min(list.len() - 1);
        FolderTabs { list, cur }
    }

    fn sync(&mut self, live: SavedTab) {
        if self.list.is_empty() {
            self.list.push(live);
            self.cur = 0;
        } else {
            self.cur = self.cur.min(self.list.len() - 1);
            self.list[self.cur] = live;
        }
    }

    /// A new tab on the same folder, right after the active one, which it becomes.
    pub fn open(&mut self, live: SavedTab) {
        self.sync(live.clone());
        self.cur += 1;
        self.list.insert(self.cur, live);
    }

    /// Goes to tab `to`; the tab to show, or None when it is already the active one.
    pub fn switch(&mut self, live: SavedTab, to: usize) -> Option<SavedTab> {
        self.sync(live);
        if to == self.cur || to >= self.list.len() {
            return None;
        }
        self.cur = to;
        Some(self.list[to].clone())
    }

    /// The tab `step` places on (wrapping), or None with a single tab.
    pub fn step(&mut self, live: SavedTab, step: isize) -> Option<SavedTab> {
        self.sync(live);
        let n = self.list.len() as isize;
        if n < 2 {
            return None;
        }
        let to = (self.cur as isize + step).rem_euclid(n) as usize;
        self.switch_synced(to)
    }

    fn switch_synced(&mut self, to: usize) -> Option<SavedTab> {
        if to == self.cur {
            return None;
        }
        self.cur = to;
        Some(self.list[to].clone())
    }

    /// Closes tab `at` (never the last one). Closing the active tab returns the tab to show.
    pub fn close(&mut self, live: SavedTab, at: usize) -> Option<SavedTab> {
        self.sync(live);
        if self.list.len() < 2 || at >= self.list.len() {
            return None;
        }
        self.list.remove(at);
        let was_active = at == self.cur;
        if at < self.cur || self.cur >= self.list.len() {
            self.cur -= 1;
        }
        if self.list.len() == 1 {
            let only = self.list.pop();
            self.cur = 0;
            return if was_active { only } else { None };
        }
        was_active.then(|| self.list[self.cur].clone())
    }

    /// What the session keeps: nothing for a single tab.
    pub fn saved(&self, live: SavedTab) -> (Vec<SavedTab>, usize) {
        let mut t = self.clone();
        t.sync(live);
        if t.list.len() < 2 {
            return (Vec::new(), 0);
        }
        (t.list, t.cur)
    }
}

/// A tab's caption: the folder's name.
fn tab_label(location: &str) -> String {
    if is_search_location(location) {
        return "Search results".into();
    }
    let name = last_component(location.trim_end_matches('/'));
    if name.is_empty() {
        "/".into()
    } else {
        name
    }
}

impl App {
    /// The strip for panel `i` (empty with one tab).
    pub(crate) fn tab_strip(&self, i: usize) -> Vec<Tab> {
        let t = &self.tabs[i];
        if t.list.len() < 2 {
            return Vec::new();
        }
        let live = self.panel_ref(i).location.clone();
        t.list
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let loc = if k == t.cur { &live } else { &s.location };
                Tab {
                    label: tab_label(loc).into(),
                    on: k == t.cur,
                    tip: loc.clone().into(),
                }
            })
            .collect()
    }

    pub(crate) fn tab_new(&mut self) {
        let a = self.active;
        let live = self.live_tab(a);
        self.tabs[a].open(live);
        self.tabs_changed();
    }

    pub(crate) fn tab_close(&mut self, i: usize, at: Option<usize>) {
        let live = self.live_tab(i);
        let at = at.unwrap_or(self.tabs[i].cur);
        let show = self.tabs[i].close(live, at);
        self.show_tab(i, show);
    }

    pub(crate) fn tab_switch(&mut self, i: usize, to: usize) {
        let live = self.live_tab(i);
        let show = self.tabs[i].switch(live, to);
        self.show_tab(i, show);
    }

    pub(crate) fn tab_step(&mut self, step: isize) {
        let a = self.active;
        let live = self.live_tab(a);
        let show = self.tabs[a].step(live, step);
        self.show_tab(a, show);
    }

    fn show_tab(&mut self, i: usize, show: Option<SavedTab>) {
        if let Some(t) = show {
            self.load_tab(i, t);
        }
        self.tabs_changed();
    }

    fn tabs_changed(&mut self) {
        self.schedule_save();
        self.render();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(l: &str) -> SavedTab {
        SavedTab {
            location: l.into(),
            ..SavedTab::default()
        }
    }

    fn locs(f: &FolderTabs) -> Vec<&str> {
        f.list.iter().map(|s| s.location.as_str()).collect()
    }

    #[test]
    fn open_switch_step_close() {
        let mut f = FolderTabs::default();
        assert_eq!(f.step(t("/a"), 1), None);
        f.open(t("/a"));
        assert_eq!((locs(&f), f.cur), (vec!["/a", "/a"], 1));
        // The panel moved on in the new tab; going back shows /a.
        assert_eq!(f.switch(t("/b"), 0), Some(t("/a")));
        assert_eq!((locs(&f), f.cur), (vec!["/a", "/b"], 0));
        assert_eq!(f.switch(t("/a"), 0), None);
        assert_eq!(f.step(t("/a"), 1), Some(t("/b")));
        assert_eq!(f.step(t("/b"), 1), Some(t("/a")));
        assert_eq!(f.step(t("/a"), -1), Some(t("/b")));
        f.open(t("/b"));
        assert_eq!((locs(&f), f.cur), (vec!["/a", "/b", "/b"], 2));
        // Closing another tab before the active one keeps the active one.
        assert_eq!(f.close(t("/c"), 0), None);
        assert_eq!((locs(&f), f.cur), (vec!["/b", "/c"], 1));
        // Closing the active (last) tab shows the one before it; one tab left = no strip.
        assert_eq!(f.close(t("/c"), 1), Some(t("/b")));
        assert!(f.list.is_empty());
        assert_eq!(f.close(t("/b"), 0), None);
    }

    #[test]
    fn saved_only_with_two_tabs() {
        let mut f = FolderTabs::default();
        assert_eq!(f.saved(t("/a")), (vec![], 0));
        f.open(t("/a"));
        assert_eq!(f.saved(t("/x")), (vec![t("/a"), t("/x")], 1));
    }

    #[test]
    fn restored_from_session() {
        assert_eq!(
            FolderTabs::restored(vec![t("/a")], 0),
            FolderTabs::default()
        );
        let f = FolderTabs::restored(vec![t("/a"), t("/b")], 7);
        assert_eq!((locs(&f), f.cur), (vec!["/a", "/b"], 1));
    }

    #[test]
    fn labels() {
        assert_eq!(tab_label("/Users/me/docs"), "docs");
        assert_eq!(tab_label("/"), "/");
        assert_eq!(tab_label("search:results"), "Search results");
    }
}
