//! Ctrl+D directory hotlist (phase 6), as `ui/hotlist.js`: the cascading menu at the active
//! panel's top-left corner, its items' `cd` commands (and a target path for the other panel),
//! Add current dir and Configure. A server location connects first (`resolve_location`).

use crate::app::App;
use crate::popup::Line;
use fxfm_backend::api;
use fxfm_core::hotlist::{HotItem, HotNode};
use fxfm_ui_model::cmdline::parse_cd;
use fxfm_ui_model::hotlist::{add_current, menu_label, visible_nodes};
use fxfm_ui_model::location::{is_remote, parse_remote};

/// What a hotlist menu line does.
enum Act {
    Go(HotItem),
    Add,
    Configure,
}

/// The menu lines of `nodes` (submenus nested) and what each leaf does, by its index path.
fn build(nodes: &[HotNode], path: &mut Vec<usize>, acts: &mut Vec<(Vec<usize>, Act)>) -> Vec<Line> {
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            path.push(i);
            let line = match n {
                HotNode::Item(item) => {
                    let m = menu_label(&item.title);
                    acts.push((path.clone(), Act::Go(item.clone())));
                    Line {
                        label: m.label,
                        accel: m.accel_index,
                        ..Line::default()
                    }
                }
                HotNode::Submenu { title, children } => {
                    let m = menu_label(title);
                    Line {
                        label: m.label,
                        accel: m.accel_index,
                        sub: Some(build(children, path, acts)),
                        ..Line::default()
                    }
                }
            };
            path.pop();
            line
        })
        .collect()
}

impl App {
    /// Ctrl+D: the hotlist menu.
    pub(crate) fn hotlist_menu(&mut self) {
        if self.dialogs.is_open() {
            return;
        }
        let h = self
            .state
            .hotlist
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        let nodes = visible_nodes(&h.nodes, h.hide_char);
        let mut acts = Vec::new();
        let mut lines = build(&nodes, &mut vec![], &mut acts);
        // As the menu bar's hotlist: an empty list says so (picking it does nothing).
        if lines.is_empty() {
            lines.push(Line::item("(empty)"));
        }
        let n = lines.len();
        lines.push(Line::sep());
        lines.push(Line {
            label: "Add current dir".into(),
            accel: Some(4),
            ..Line::default()
        });
        lines.push(Line {
            label: "Configure…".into(),
            accel: Some(0),
            ..Line::default()
        });
        acts.push((vec![n + 1], Act::Add));
        acts.push((vec![n + 2], Act::Configure));
        let at = self.panel_corner(self.active);
        self.popup((at.0 + 4.0, at.1 + 4.0), lines, 0, move |app, picked| {
            let Some((_, act)) = acts.into_iter().find(|(p, _)| p == picked) else {
                return;
            };
            match act {
                Act::Go(item) => app.hotlist_go(&item),
                Act::Add => app.hotlist_add(),
                Act::Configure => app.configure_hotlist(),
            }
        });
    }

    /// Goes to the item's location in the active panel and its target path in the other one.
    fn hotlist_go(&mut self, item: &HotItem) {
        let Some(loc) = parse_cd(&item.command, &self.home) else {
            self.show_error(format!("Not a cd command: {}", item.command));
            return;
        };
        let target = if item.target.trim().is_empty() {
            None
        } else {
            parse_cd(&format!("cd {}", item.target), &self.home)
        };
        if let Some(bad) = [Some(&loc), target.as_ref()]
            .into_iter()
            .flatten()
            .find(|l| is_remote(l) && parse_remote(l).is_none())
        {
            self.show_error(format!("Unsupported location: {bad}"));
            return;
        }
        // The panels as they were when the item was chosen (connecting may take a while).
        let a = self.active;
        self.resolve_location(loc, move |app, to| {
            let Some(to) = to else {
                return;
            };
            let Some(target) = target else {
                return app.go(a, &to, None);
            };
            app.resolve_location(target, move |app, t| {
                app.go(a, &to, None);
                if let Some(t) = t {
                    app.go(1 - a, &t, None);
                }
            });
        });
    }

    fn hotlist_add(&mut self) {
        let mut h = self
            .state
            .hotlist
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        let here = self.hotlist_folder(self.active);
        add_current(&mut h.nodes, &here, &self.home);
        let title = match h.nodes.last() {
            Some(HotNode::Item(i)) => i.title.clone(),
            _ => String::new(),
        };
        match api::save_hotlist(&self.state, h) {
            Ok(()) => self.show_message(format!("Added to hotlist: {title}")),
            Err(e) => self.show_error(format!("Hotlist: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_nests_submenus_and_records_leaf_paths() {
        let item = |t: &str| {
            HotNode::Item(HotItem {
                title: t.into(),
                command: format!("cd /{t}"),
                target: String::new(),
            })
        };
        let nodes = vec![
            item("&Docs"),
            HotNode::Submenu {
                title: "Work".into(),
                children: vec![item("a"), item("b")],
            },
        ];
        let mut acts = Vec::new();
        let lines = build(&nodes, &mut vec![], &mut acts);
        assert_eq!(lines[0].label, "Docs");
        assert_eq!(lines[0].accel, Some(0));
        assert_eq!(lines[1].sub.as_ref().map(Vec::len), Some(2));
        let paths: Vec<Vec<usize>> = acts.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(paths, vec![vec![0], vec![1, 0], vec![1, 1]]);
    }
}
