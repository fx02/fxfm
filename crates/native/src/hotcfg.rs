//! Ctrl+D > Configure… (phase 6): the TC "Change directory menu" dialog, as `configureHotlist`
//! in `ui/hotlist.js`. Edits a copy of the hotlist; OK saves it, Cancel drops it.
//!
//! Keys: Up/Down/Home/End move in the list, Alt+Up/Down (Ctrl+Up/Down) move the item, Delete
//! removes it, Enter is OK, Escape Cancel. A double click hides or shows an item (adds or
//! removes the hide character).
//!
//! Rows are reordered by Alt+Up/Down, the buttons, or by dragging a row with the mouse.

use crate::app::App;
use crate::keys::{self, SlintMods};
use crate::{HotCfgInfo, HotRow};
use fxfm_backend::api;
use fxfm_core::hotlist::{HotNode, Hotlist};
use fxfm_ui_model::dialogs::{picker_start, selected_position};
use fxfm_ui_model::hotlist::{
    add_current, flatten_nodes, menu_label, move_node, parent_list, parent_list_mut, toggle_hidden,
};
use fxfm_ui_model::keys::combo_from_event;
use slint::{ModelRc, VecModel};

const HELP: &str = "Command: what happens when the item is chosen. Use \"cd <path>\" to change \
the active panel's folder; ~ stands for your home folder.\n\
Target path: optional folder for the other panel. Leave empty to leave the other panel where \
it is.\n\
Put & before a letter in the title to make it the item's accelerator key (&& for a literal &).";

/// The dialog's state: the edited copy and the selected node's path.
pub struct HotEdit {
    work: Hotlist,
    sel: Option<Vec<usize>>,
    /// The selection changed: the Command and Target fields show the new node.
    fields_stale: bool,
}

fn node_at<'a>(nodes: &'a [HotNode], p: &[usize]) -> &'a HotNode {
    &parent_list(nodes, p)[p[p.len() - 1]]
}

fn node_at_mut<'a>(nodes: &'a mut Vec<HotNode>, p: &[usize]) -> &'a mut HotNode {
    let i = p[p.len() - 1];
    &mut parent_list_mut(nodes, p)[i]
}

fn title_mut(n: &mut HotNode) -> &mut String {
    match n {
        HotNode::Item(i) => &mut i.title,
        HotNode::Submenu { title, .. } => title,
    }
}

impl HotEdit {
    /// Where a new node goes: inside the selected submenu, else right after the selection,
    /// else at the end.
    fn insert(&mut self, node: HotNode) {
        let nodes = &mut self.work.nodes;
        self.sel = Some(match self.sel.clone() {
            Some(s) => {
                if let HotNode::Submenu { children, .. } = node_at_mut(nodes, &s) {
                    children.push(node);
                    let mut p = s.clone();
                    p.push(children.len() - 1);
                    p
                } else {
                    let i = s[s.len() - 1] + 1;
                    parent_list_mut(nodes, &s).insert(i, node);
                    let mut p = s[..s.len() - 1].to_vec();
                    p.push(i);
                    p
                }
            }
            None => {
                nodes.push(node);
                vec![nodes.len() - 1]
            }
        });
        self.fields_stale = true;
    }

    fn delete(&mut self) {
        let Some(s) = self.sel.clone() else {
            return;
        };
        let i = s[s.len() - 1];
        let l = parent_list_mut(&mut self.work.nodes, &s);
        l.remove(i);
        self.sel = if !l.is_empty() {
            let mut p = s[..s.len() - 1].to_vec();
            p.push(i.min(l.len() - 1));
            Some(p)
        } else if s.len() > 1 {
            Some(s[..s.len() - 1].to_vec())
        } else {
            None
        };
        self.fields_stale = true;
    }

    /// Moves the selection through the flat rows by `delta` (or to the first / last row).
    fn move_sel(&mut self, delta: isize) {
        let rows = flatten_nodes(&self.work.nodes);
        if rows.is_empty() {
            return;
        }
        let i = self
            .sel
            .as_ref()
            .and_then(|s| rows.iter().position(|r| &r.path == s))
            .map_or(-1, |i| i as isize);
        let k = (i + delta).clamp(0, rows.len() as isize - 1) as usize;
        self.sel = Some(rows[k].path.clone());
        self.fields_stale = true;
    }
}

impl App {
    pub(crate) fn configure_hotlist(&mut self) {
        let work = self
            .state
            .hotlist
            .lock()
            .map(|h| h.clone())
            .unwrap_or_default();
        let sel = (!work.nodes.is_empty()).then(|| vec![0]);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_hot_hide_on(work.hide_char.is_some());
            ui.set_hot_hide_char(work.hide_char.unwrap_or('?').to_string().into());
        }
        self.hotcfg = Some(HotEdit {
            work,
            sel,
            fields_stale: true,
        });
        self.focus_changed = true;
    }

    fn hot_close(&mut self) {
        self.hotcfg = None;
        self.focus_changed = true;
    }

    /// The hide box or character changed.
    pub fn hot_hide_changed(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(h) = &mut self.hotcfg else {
            return;
        };
        let ch = ui.get_hot_hide_char().chars().next();
        h.work.hide_char = if ui.get_hot_hide_on() { ch } else { None };
    }

    pub fn hot_select(&mut self, i: usize) {
        if let Some(h) = &mut self.hotcfg {
            if let Some(r) = flatten_nodes(&h.work.nodes).get(i) {
                h.sel = Some(r.path.clone());
                h.fields_stale = true;
            }
        }
    }

    /// Row `from` dragged onto row `to`: onto a submenu it goes inside, else into the row's slot.
    pub fn hot_drop(&mut self, from: usize, to: usize) {
        let Some(h) = &mut self.hotcfg else {
            return;
        };
        let rows = flatten_nodes(&h.work.nodes);
        let (Some(a), Some(b)) = (rows.get(from), rows.get(to)) else {
            return;
        };
        let (a, b) = (a.path.clone(), b.path.clone());
        if let Some(p) = fxfm_ui_model::hotlist::relocate_node(&mut h.work.nodes, &a, &b) {
            h.sel = Some(p);
            h.fields_stale = true;
        }
    }

    /// A double click: hides or shows the row (adds or removes the hide character).
    pub fn hot_double(&mut self, i: usize) {
        self.hot_select(i);
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        if !ui.get_hot_hide_on() {
            ui.set_hot_hide_on(true);
            if ui.get_hot_hide_char().is_empty() {
                ui.set_hot_hide_char("?".into());
            }
        }
        self.hot_hide_changed();
        let ch = ui.get_hot_hide_char().chars().next().unwrap_or('?');
        let Some(h) = &mut self.hotcfg else {
            return;
        };
        if let Some(s) = h.sel.clone() {
            let t = title_mut(node_at_mut(&mut h.work.nodes, &s));
            *t = toggle_hidden(t, ch);
        }
    }

    pub fn hot_field_edited(&mut self, target: bool, text: &str) {
        let Some(h) = &mut self.hotcfg else {
            return;
        };
        if let Some(s) = h.sel.clone() {
            if let HotNode::Item(it) = node_at_mut(&mut h.work.nodes, &s) {
                if target {
                    it.target = text.to_string();
                } else {
                    it.command = text.to_string();
                }
            }
        }
    }

    pub fn hot_button(&mut self, id: &str) {
        let Some(h) = &mut self.hotcfg else {
            return;
        };
        match id {
            "up" | "down" => {
                if let Some(s) = h.sel.clone() {
                    let d = if id == "up" { -1 } else { 1 };
                    h.sel = Some(move_node(&mut h.work.nodes, &s, d));
                }
            }
            "delete" => h.delete(),
            "ok" => {
                self.hot_hide_changed();
                let work = self
                    .hotcfg
                    .as_ref()
                    .map(|h| h.work.clone())
                    .unwrap_or_default();
                match api::save_hotlist(&self.state, work) {
                    Ok(()) => self.hot_close(),
                    Err(e) => self.show_error(format!("Cannot save hotlist: {e}")),
                }
            }
            "cancel" => self.hot_close(),
            "help" => self.message("Help", HELP),
            "add" => {
                let mut tmp = Vec::new();
                let here = self.hotlist_folder(self.active);
                add_current(&mut tmp, &here, &self.home);
                let Some(HotNode::Item(item)) = tmp.pop() else {
                    return;
                };
                let title = item.title.clone();
                self.ask_title("Add Item", &title, move |app, t| {
                    if let Some(h) = &mut app.hotcfg {
                        let mut item = item;
                        item.title = t;
                        h.insert(HotNode::Item(item));
                    }
                });
            }
            "submenu" => self.ask_title("Add submenu", "", |app, t| {
                if let Some(h) = &mut app.hotcfg {
                    h.insert(HotNode::Submenu {
                        title: t,
                        children: vec![],
                    });
                }
            }),
            "title" => {
                let Some(s) = h.sel.clone() else {
                    return;
                };
                let old = match node_at(&h.work.nodes, &s) {
                    HotNode::Item(i) => i.title.clone(),
                    HotNode::Submenu { title, .. } => title.clone(),
                };
                self.ask_title("Change Title", &old, move |app, t| {
                    if let Some(h) = &mut app.hotcfg {
                        *title_mut(node_at_mut(&mut h.work.nodes, &s)) = t;
                    }
                });
            }
            "browse" => self.hot_browse(),
            _ => {}
        }
    }

    fn ask_title(
        &mut self,
        title: &str,
        initial: &str,
        then: impl FnOnce(&mut App, String) + 'static,
    ) {
        self.prompt(
            title,
            Some("Menu title (put & before the accelerator letter):".into()),
            initial,
            None,
            move |app, t| {
                if let Some(t) = t {
                    then(app, t);
                }
            },
        );
    }

    /// The folder picker for the Command field (a local `cd` target).
    fn hot_browse(&mut self) {
        let Some(h) = &self.hotcfg else {
            return;
        };
        let Some(s) = h.sel.clone() else {
            return;
        };
        let HotNode::Item(it) = node_at(&h.work.nodes, &s) else {
            return;
        };
        let here = self.hotlist_folder(self.active);
        let start = picker_start(&it.command, &self.home, &here);
        crate::pickers::folder(&start, move |app, dir| {
            if let Some(h) = &mut app.hotcfg {
                if let HotNode::Item(it) = node_at_mut(&mut h.work.nodes, &s) {
                    it.command = format!("cd {dir}");
                    h.fields_stale = true;
                }
            }
        });
    }

    /// A key in the dialog before the focused control sees it; true when used.
    pub fn hot_key(&mut self, text: &str, m: SlintMods, on_list: bool) -> bool {
        if self.dialogs.is_open() {
            return false;
        }
        let ev = keys::key_event(text, m, crate::physical::take_code());
        let code = ev.as_ref().map(|e| e.code.clone());
        let combo = ev.and_then(|e| combo_from_event(&e, self.mods, false));
        let Some(h) = &mut self.hotcfg else {
            return false;
        };
        match (code.as_deref(), combo.as_deref()) {
            (Some("Escape"), _) => self.hot_close(),
            (Some("Enter"), Some("Enter")) => self.hot_button("ok"),
            (_, Some("Alt+Up" | "Ctrl+Up")) => self.hot_button("up"),
            (_, Some("Alt+Down" | "Ctrl+Down")) => self.hot_button("down"),
            (_, Some("Up")) if on_list => h.move_sel(-1),
            (_, Some("Down")) if on_list => h.move_sel(1),
            (_, Some("Home")) if on_list => h.move_sel(isize::MIN / 2),
            (_, Some("End")) if on_list => h.move_sel(isize::MAX / 2),
            (_, Some("Delete")) if on_list => h.delete(),
            _ => return false,
        }
        true
    }

    /// Puts the dialog on screen; true while it is open.
    pub(crate) fn render_hotcfg(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(h) = &mut self.hotcfg else {
            if ui.get_hotcfg().open {
                ui.set_hotcfg(HotCfgInfo::default());
            }
            return false;
        };
        let flat = flatten_nodes(&h.work.nodes);
        let rows: Vec<HotRow> = flat
            .iter()
            .map(|r| {
                let title = match r.node {
                    HotNode::Item(i) => &i.title,
                    HotNode::Submenu { title, .. } => title,
                };
                HotRow {
                    text: menu_label(title).label.into(),
                    depth: r.depth as i32,
                    submenu: matches!(r.node, HotNode::Submenu { .. }),
                }
            })
            .collect();
        let sel = h
            .sel
            .as_ref()
            .and_then(|s| flat.iter().position(|r| &r.path == s))
            .map_or(-1, |i| i as i32);
        let node = h.sel.as_ref().map(|s| node_at(&h.work.nodes, s));
        let item = matches!(node, Some(HotNode::Item(_)));
        if std::mem::take(&mut h.fields_stale) {
            let (c, t) = match node {
                Some(HotNode::Item(i)) => (i.command.clone(), i.target.clone()),
                _ => (String::new(), String::new()),
            };
            ui.set_hot_cmd(c.into());
            ui.set_hot_target(t.into());
        }
        let count = selected_position(&h.work.nodes, h.sel.as_deref())
            .map(|n| n.to_string())
            .unwrap_or_default();
        ui.set_hotcfg(HotCfgInfo {
            open: true,
            rows: ModelRc::new(VecModel::from(rows)),
            sel,
            count: count.into(),
            item,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::hotlist::HotItem;

    fn item(t: &str) -> HotNode {
        HotNode::Item(HotItem {
            title: t.into(),
            command: format!("cd /{t}"),
            target: String::new(),
        })
    }

    fn edit(nodes: Vec<HotNode>, sel: Option<Vec<usize>>) -> HotEdit {
        HotEdit {
            work: Hotlist {
                nodes,
                hide_char: None,
            },
            sel,
            fields_stale: false,
        }
    }

    #[test]
    fn insert_goes_into_a_submenu_or_after_the_selection() {
        let sub = HotNode::Submenu {
            title: "S".into(),
            children: vec![],
        };
        let mut e = edit(vec![item("a"), sub], Some(vec![0]));
        e.insert(item("b"));
        assert_eq!(e.sel, Some(vec![1]));
        e.sel = Some(vec![2]);
        e.insert(item("c"));
        assert_eq!(e.sel, Some(vec![2, 0]));
        let mut empty = edit(vec![], None);
        empty.insert(item("x"));
        assert_eq!(empty.sel, Some(vec![0]));
    }

    #[test]
    fn delete_keeps_a_neighbour_selected() {
        let mut e = edit(vec![item("a"), item("b")], Some(vec![1]));
        e.delete();
        assert_eq!(e.sel, Some(vec![0]));
        e.delete();
        assert_eq!(e.sel, None);
        let sub = HotNode::Submenu {
            title: "S".into(),
            children: vec![item("a")],
        };
        let mut e = edit(vec![sub], Some(vec![0, 0]));
        e.delete();
        assert_eq!(e.sel, Some(vec![0]));
    }

    #[test]
    fn move_sel_walks_the_flat_rows() {
        let sub = HotNode::Submenu {
            title: "S".into(),
            children: vec![item("a")],
        };
        let mut e = edit(vec![sub, item("b")], Some(vec![0]));
        e.move_sel(1);
        assert_eq!(e.sel, Some(vec![0, 0]));
        e.move_sel(isize::MAX / 2);
        assert_eq!(e.sel, Some(vec![1]));
        e.move_sel(isize::MIN / 2);
        assert_eq!(e.sel, Some(vec![0]));
    }
}
