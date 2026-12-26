//! Ctrl+F Connect to server (phase 7), as `showConnect` in the webview's `ui/servers.js`: the
//! saved servers in groups, saved on every change.
//!
//! Keys: Up/Down/Home/End move, Left/Right close/open a group (or go to its parent / first
//! child), Alt+Up/Down move the entry, Alt+Left/Right take it out of its group / put it into the
//! group above, Delete deletes it, Enter connects (or opens a group), Escape closes.
//! A row dragged with the mouse onto another takes its place, or goes into it when it is a group.

use crate::app::App;
use crate::connect::ConnectOpts;
use crate::dialog::{ok_cancel, Btn, Spec};
use crate::keys::{self, SlintMods};
use crate::{SrvCfgInfo, SrvRow};
use fxfm_backend::remote::{self, ConnectRequest};
use fxfm_core::servers::{Protocol, ServerEntry, ServerList, ServerNode};
use fxfm_ui_model::hotlist::{
    groups_too_deep, indent_node, move_node, outdent_node, parent_list_mut, relocate_node,
    GROUP_LEVELS,
};
use fxfm_ui_model::keys::{combo_from_event, combo_label};
use fxfm_ui_model::serverlist::{duplicate_name, folder_key, server_names, tree_rows};
use fxfm_ui_model::servers::new_server_entry;
use slint::{ModelRc, VecModel};
use std::collections::HashSet;

/// Where an edited entry goes in the list.
#[derive(Clone)]
pub enum Place {
    /// Into the selected group, else after the selection, else at the end.
    Insert(Option<Vec<usize>>),
    /// Right after this node.
    After(Vec<usize>),
    /// Instead of this node.
    Replace(Vec<usize>),
}

pub struct SrvEdit {
    pub(crate) work: ServerList,
    pub(crate) sel: Option<Vec<usize>>,
    /// Saved SMB shares that are mounted now.
    mounted: HashSet<String>,
    pub(crate) dirty: bool,
}

fn node_at<'a>(nodes: &'a [ServerNode], p: &[usize]) -> Option<&'a ServerNode> {
    let mut l = nodes;
    for &i in &p[..p.len().saturating_sub(1)] {
        l = match l.get(i)? {
            ServerNode::Folder { children, .. } => children,
            ServerNode::Server(_) => return None,
        };
    }
    l.get(*p.last()?)
}

#[cfg(test)]
fn node_name(n: &ServerNode) -> &str {
    match n {
        ServerNode::Folder { name, .. } => name,
        ServerNode::Server(e) => &e.name,
    }
}

/// Puts `node` at `place`; returns its path.
pub(crate) fn place_node(
    nodes: &mut Vec<ServerNode>,
    node: ServerNode,
    place: &Place,
) -> Vec<usize> {
    match place {
        Place::Replace(at) => {
            let i = at[at.len() - 1];
            parent_list_mut(nodes, at)[i] = node;
            at.clone()
        }
        Place::After(at) => {
            let i = at[at.len() - 1] + 1;
            parent_list_mut(nodes, at).insert(i, node);
            let mut p = at[..at.len() - 1].to_vec();
            p.push(i);
            p
        }
        Place::Insert(after) => {
            if let Some(at) = after.as_ref().filter(|a| node_at(nodes, a).is_some()) {
                let i = at[at.len() - 1];
                if let ServerNode::Folder { children, .. } = &mut parent_list_mut(nodes, at)[i] {
                    children.push(node);
                    let mut p = at.clone();
                    p.push(children.len() - 1);
                    return p;
                }
                return place_node(nodes, node, &Place::After(at.clone()));
            }
            nodes.push(node);
            vec![nodes.len() - 1]
        }
    }
}

pub(crate) fn new_id() -> String {
    // 16 hex chars, as the webview's ids are random; time and a counter are enough to be unique.
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    format!("{:016x}", t ^ (N.fetch_add(1, Ordering::Relaxed) << 48))
}

fn read_mounts(state: &fxfm_backend::state::AppState) -> HashSet<String> {
    remote::smb_shares(state)
        .into_iter()
        .filter(|s| s.mount.is_some())
        .map(|s| s.name)
        .collect()
}

impl App {
    fn srv_visible(&self, work: &ServerList) -> Vec<Vec<usize>> {
        let closed = &self.server_closed;
        tree_rows(&work.nodes, &|_, p| {
            !closed.contains(&folder_key(&work.nodes, p))
        })
        .into_iter()
        .map(|r| r.path)
        .collect()
    }

    /// Ctrl+F.
    pub(crate) fn show_connect(&mut self) {
        let work = remote::servers_load(&self.state);
        let mounted = read_mounts(&self.state);
        self.srvcfg = Some(SrvEdit {
            work,
            sel: None,
            mounted,
            dirty: true,
        });
        // The size and maximized state it was left at (the place is centred again).
        if let Some(ui) = self.ui.upgrade() {
            let l = self.layouts.get("connect");
            let n = |k: &str| l.and_then(|l| l.get(k)).and_then(serde_json::Value::as_f64);
            ui.set_srv_win_w(n("w").unwrap_or(760.0) as f32);
            ui.set_srv_win_h(n("h").unwrap_or(560.0) as f32);
            ui.set_srv_maxed(
                l.and_then(|l| l.get("max"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            );
        }
        self.focus_changed = true;
    }

    /// The Connect dialog was resized or maximized: kept for the next Ctrl+F.
    pub(crate) fn srv_keep_layout(&mut self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.layouts.insert(
            "connect".into(),
            serde_json::json!({
                "w": f64::from(ui.get_srv_win_w()).round(),
                "h": f64::from(ui.get_srv_win_h()).round(),
                "max": ui.get_srv_maxed(),
            }),
        );
        self.schedule_save();
    }

    fn srv_close(&mut self) {
        self.srvcfg = None;
        self.focus_changed = true;
    }

    /// Saves a changed copy of the list; `change(next)` returns the new selection (None:
    /// unchanged). False when it was refused (the reason was shown).
    pub(crate) fn srv_commit(
        &mut self,
        change: impl FnOnce(&mut ServerList) -> Option<Option<Vec<usize>>>,
    ) -> bool {
        let Some(s) = &self.srvcfg else {
            return false;
        };
        let mut next = s.work.clone();
        let new_sel = change(&mut next);
        if groups_too_deep(&s.work.nodes, &next.nodes) {
            self.message(
                "Connect to server",
                &format!("Groups can be at most {GROUP_LEVELS} levels deep."),
            );
            return false;
        }
        if let Err(e) = remote::servers_save(&self.state, next.clone()) {
            self.message("Connect to server", &e);
            return false;
        }
        if let Some(s) = &mut self.srvcfg {
            s.work = next;
            if let Some(sel) = new_sel {
                s.sel = sel;
            }
            s.dirty = true;
        }
        // Saved SMB shares are drives: the drive list follows the server list.
        self.refresh_volumes();
        true
    }

    fn srv_reload(&mut self) {
        let work = remote::servers_load(&self.state);
        let mounted = read_mounts(&self.state);
        if let Some(s) = &mut self.srvcfg {
            s.work = work;
            s.mounted = mounted;
            s.dirty = true;
        }
    }

    fn srv_sel_node(&self) -> Option<(Vec<usize>, ServerNode)> {
        let s = self.srvcfg.as_ref()?;
        let p = s.sel.clone()?;
        let n = node_at(&s.work.nodes, &p)?.clone();
        Some((p, n))
    }

    fn srv_toggle(&mut self, path: &[usize]) {
        let Some(s) = &mut self.srvcfg else {
            return;
        };
        if !matches!(
            node_at(&s.work.nodes, path),
            Some(ServerNode::Folder { .. })
        ) {
            return;
        }
        let key = folder_key(&s.work.nodes, path);
        if !self.server_closed.remove(&key) {
            self.server_closed.insert(key);
        }
        s.sel = Some(path.to_vec());
        s.dirty = true;
    }

    fn srv_move_sel(&mut self, delta: isize) {
        let Some(s) = &self.srvcfg else {
            return;
        };
        let rows = self.srv_visible(&s.work);
        if rows.is_empty() {
            return;
        }
        let i = s
            .sel
            .as_ref()
            .and_then(|p| rows.iter().position(|r| r == p))
            .map_or(-1, |i| i as isize);
        let j = (i.saturating_add(delta)).clamp(0, rows.len() as isize - 1) as usize;
        if let Some(s) = &mut self.srvcfg {
            s.sel = Some(rows[j].clone());
            s.dirty = true;
        }
    }

    /// Left: close an open group, else go to the parent group. Right: open a closed group,
    /// else go into it.
    fn srv_left_right(&mut self, right: bool) {
        let Some((p, n)) = self.srv_sel_node() else {
            return;
        };
        let nodes = &self
            .srvcfg
            .as_ref()
            .map(|s| s.work.nodes.clone())
            .unwrap_or_default();
        let folder = matches!(n, ServerNode::Folder { .. });
        let open = folder && !self.server_closed.contains(&folder_key(nodes, &p));
        if right {
            if folder && !open {
                self.srv_toggle(&p);
            } else if let ServerNode::Folder { children, .. } = &n {
                if !children.is_empty() {
                    let mut q = p.clone();
                    q.push(0);
                    self.srv_select(q);
                }
            }
        } else if open {
            self.srv_toggle(&p);
        } else if p.len() > 1 {
            self.srv_select(p[..p.len() - 1].to_vec());
        }
    }

    fn srv_select(&mut self, p: Vec<usize>) {
        if let Some(s) = &mut self.srvcfg {
            s.sel = Some(p);
            s.dirty = true;
        }
    }

    pub fn srv_row(&mut self, i: i32, double: bool) {
        let Some(s) = &self.srvcfg else {
            return;
        };
        let rows = self.srv_visible(&s.work);
        let Some(p) = rows.get(i.max(0) as usize).cloned() else {
            return;
        };
        self.srv_select(p.clone());
        if double {
            self.srv_connect();
        }
    }

    fn srv_connect(&mut self) {
        let Some((p, n)) = self.srv_sel_node() else {
            return;
        };
        let ServerNode::Server(e) = n else {
            return self.srv_toggle(&p);
        };
        let req = ConnectRequest {
            server: Some(e.name),
            ..Default::default()
        };
        self.connect_flow(req, ConnectOpts::default(), |app, loc| {
            // Success closes the dialog (the next Ctrl+F reads the list again, with any "Save
            // password" the connection turned on); otherwise the user is back here.
            if loc.is_some() {
                app.srv_close();
            } else {
                app.srv_reload();
            }
        });
    }

    fn srv_disconnect(&mut self) {
        let Some((_, ServerNode::Server(e))) = self.srv_sel_node() else {
            return;
        };
        if e.protocol != Protocol::Smb {
            return;
        }
        self.disconnect_share(&e.name);
        self.srv_reload();
    }

    fn srv_new_url(&mut self) {
        let mut spec = Spec::new(
            "New URL",
            vec!["URL (sftp://user@host:port/path):".into()],
            ok_cancel(),
        );
        spec.input = Some("sftp://".into());
        spec.select = Some((7, 7));
        self.ask(spec, |app, a| {
            let url = a.text.trim().to_string();
            if a.value.is_none() || url.is_empty() {
                return;
            }
            let req = ConnectRequest {
                url: Some(url),
                ..Default::default()
            };
            app.connect_flow(req, ConnectOpts::default(), |app, loc| {
                if loc.is_some() {
                    app.srv_close();
                }
            });
        });
    }

    fn srv_group_name(
        &mut self,
        title: &str,
        initial: &str,
        then: impl FnOnce(&mut App, String) + 'static,
    ) {
        let mut spec = Spec::new(title, vec!["Group name:".into()], ok_cancel());
        spec.input = Some(initial.into());
        self.ask(spec, move |app, a| {
            let name = a.text.trim().to_string();
            if a.value.is_some() && !name.is_empty() {
                then(app, name);
            }
        });
    }

    fn srv_new_group(&mut self) {
        self.srv_group_name("New group", "", |app, name| {
            let sel = app.srvcfg.as_ref().and_then(|s| s.sel.clone());
            app.srv_commit(move |next| {
                let node = ServerNode::Folder {
                    name,
                    children: Vec::new(),
                };
                Some(Some(place_node(&mut next.nodes, node, &Place::Insert(sel))))
            });
        });
    }

    fn srv_edit(&mut self) {
        let Some((p, n)) = self.srv_sel_node() else {
            return;
        };
        match n {
            ServerNode::Folder { name, .. } => {
                let old = name.clone();
                self.srv_group_name("Rename group", &name, move |app, new| {
                    if new == old {
                        return;
                    }
                    let nodes = app
                        .srvcfg
                        .as_ref()
                        .map(|s| s.work.nodes.clone())
                        .unwrap_or_default();
                    let was_closed = app.server_closed.remove(&folder_key(&nodes, &p));
                    let at = p.clone();
                    app.srv_commit(move |next| {
                        let i = at[at.len() - 1];
                        if let ServerNode::Folder { name, .. } =
                            &mut parent_list_mut(&mut next.nodes, &at)[i]
                        {
                            *name = new;
                        }
                        Some(Some(at))
                    });
                    if was_closed {
                        let nodes = app
                            .srvcfg
                            .as_ref()
                            .map(|s| s.work.nodes.clone())
                            .unwrap_or_default();
                        app.server_closed.insert(folder_key(&nodes, &p));
                    }
                });
            }
            ServerNode::Server(e) => {
                let before = e.clone();
                self.edit_server(e, Some(before), Place::Replace(p));
            }
        }
    }

    fn srv_new(&mut self) {
        let sel = self.srvcfg.as_ref().and_then(|s| s.sel.clone());
        self.edit_server(new_server_entry(&new_id()), None, Place::Insert(sel));
    }

    fn srv_duplicate(&mut self) {
        let Some((p, ServerNode::Server(e))) = self.srv_sel_node() else {
            return;
        };
        let names = self
            .srvcfg
            .as_ref()
            .map(|s| server_names(&s.work.nodes))
            .unwrap_or_default();
        let copy = ServerEntry {
            id: new_id(),
            name: duplicate_name(&e.name, &names),
            save_password: false,
            ..e
        };
        self.edit_server(copy, None, Place::After(p));
    }

    fn srv_delete(&mut self) {
        let Some((p, n)) = self.srv_sel_node() else {
            return;
        };
        let text = match &n {
            ServerNode::Server(e) => format!("Delete '{}' and its saved password?", e.name),
            ServerNode::Folder { name, children } => {
                let count = server_names(children).len();
                if count > 0 {
                    format!(
                        "Delete group '{name}' and the {count} server(s) in it, with their saved passwords?"
                    )
                } else {
                    format!("Delete group '{name}'?")
                }
            }
        };
        let spec = Spec::new(
            "Delete",
            vec![text],
            vec![Btn::new("Delete", Some("yes")), Btn::new("Cancel", None)],
        );
        self.ask(spec, move |app, a| {
            if a.value.is_none() {
                return;
            }
            app.srv_commit(move |next| {
                let l = parent_list_mut(&mut next.nodes, &p);
                let i = p[p.len() - 1];
                l.remove(i);
                Some(if !l.is_empty() {
                    let mut q = p[..p.len() - 1].to_vec();
                    q.push(i.min(l.len() - 1));
                    Some(q)
                } else if p.len() > 1 {
                    Some(p[..p.len() - 1].to_vec())
                } else {
                    None
                })
            });
        });
    }

    fn srv_help(&mut self) {
        let m = self.mods;
        let linux = cfg!(target_os = "linux");
        let l = |c: &str| combo_label(c, m, linux);
        let text = [
            "Enter or double click: connect to the selected server. Esc: close.".to_string(),
            format!(
                "↑/↓: move the selection. ←/→: close or open a group. {}/{}: change the order. {}: take the entry out of its group. {}: put it into the group right above it. Delete: delete the entry.",
                l("Alt+Up"),
                l("Alt+Down"),
                l("Alt+Left"),
                l("Alt+Right")
            ),
            format!("Groups (New group…) keep many servers in order, up to {GROUP_LEVELS} levels: a new group or connection goes into the selected group. Edit… renames a group."),
            "New URL…: connect once without saving it, e.g. sftp://user@host:2222/var/www (also scp://, ftp:// and ftps://). Without a user name FTP logs in as anonymous.".into(),
            if linux {
                "SMB (network share): the share is mounted and fxfm opens it like a disk; every saved share is also in the drive list (Alt+F1/Alt+F2) and the drive bar. Disconnect unmounts it.".into()
            } else {
                "SMB (network share): macOS mounts the share into /Volumes and fxfm opens it like a disk; every saved share is also in the drive list (Alt+F1/Alt+F2) and the drive bar. Disconnect unmounts it.".into()
            },
            if linux {
                "Saved passwords are kept in the system keyring (system mode) or, in portable mode, encrypted with a master password (Encrypt…).".into()
            } else {
                "Saved passwords are kept in the macOS Keychain (system mode) or, in portable mode, encrypted with a master password (Encrypt…).".into()
            },
        ];
        self.ask(
            Spec::new("Help", text.to_vec(), vec![Btn::new("OK", Some("ok"))]),
            |_, _| {},
        );
    }

    /// Row `from` dragged onto row `to` (the webview's `relocateNode`).
    pub fn srv_drop(&mut self, from: usize, to: usize) {
        let Some(s) = &self.srvcfg else {
            return;
        };
        let rows = self.srv_visible(&s.work);
        let (Some(a), Some(b)) = (rows.get(from).cloned(), rows.get(to).cloned()) else {
            return;
        };
        self.srv_commit(move |next| relocate_node(&mut next.nodes, &a, &b).map(Some));
    }

    fn srv_shift(&mut self, delta: isize) {
        let Some(sel) = self.srvcfg.as_ref().and_then(|s| s.sel.clone()) else {
            return;
        };
        self.srv_commit(move |next| Some(Some(move_node(&mut next.nodes, &sel, delta))));
    }

    fn srv_indent(&mut self, out: bool) {
        let Some(s) = &self.srvcfg else {
            return;
        };
        let Some(sel) = s.sel.clone() else {
            return;
        };
        let mut probe = s.work.nodes.clone();
        let f = if out { outdent_node } else { indent_node };
        // Nothing to save when the entry cannot go that way.
        if f(&mut probe, &sel).is_none() {
            return;
        }
        self.srv_commit(move |next| Some(f(&mut next.nodes, &sel)));
    }

    /// A side button.
    pub fn srv_button(&mut self, id: &str) {
        if self.connecting.is_some() {
            return;
        }
        match id {
            "connect" => self.srv_connect(),
            "disconnect" => self.srv_disconnect(),
            "new" => self.srv_new(),
            "url" => self.srv_new_url(),
            "duplicate" => self.srv_duplicate(),
            "group" => self.srv_new_group(),
            "edit" => self.srv_edit(),
            "delete" => self.srv_delete(),
            "encrypt" => self.encrypt_dialog(),
            "cancel" => self.srv_close(),
            "help" => self.srv_help(),
            "toggle" => {
                if let Some(p) = self.srvcfg.as_ref().and_then(|s| s.sel.clone()) {
                    self.srv_toggle(&p);
                }
            }
            _ => {}
        }
    }

    pub fn srv_key(&mut self, text: &str, m: SlintMods, on_list: bool) -> bool {
        if self.dialogs.is_open() || self.secret.is_some() || self.srvedit.is_some() {
            return false;
        }
        let ev = keys::key_event(text, m, crate::physical::take_code());
        let code = ev.as_ref().map(|e| e.code.clone());
        let combo = ev.and_then(|e| combo_from_event(&e, self.mods, false));
        if self.connecting.is_some() {
            // The dialog ignores input while connecting.
            return true;
        }
        match (code.as_deref(), combo.as_deref()) {
            (Some("Escape"), _) => self.srv_close(),
            (_, Some("Alt+Up" | "Ctrl+Up")) => self.srv_shift(-1),
            (_, Some("Alt+Down" | "Ctrl+Down")) => self.srv_shift(1),
            (_, Some("Alt+Left")) => self.srv_indent(true),
            (_, Some("Alt+Right")) => self.srv_indent(false),
            (_, Some("Up")) if on_list => self.srv_move_sel(-1),
            (_, Some("Down")) if on_list => self.srv_move_sel(1),
            (_, Some("Left")) if on_list => self.srv_left_right(false),
            (_, Some("Right")) if on_list => self.srv_left_right(true),
            (_, Some("Home")) if on_list => self.srv_move_sel(isize::MIN / 2),
            (_, Some("End")) if on_list => self.srv_move_sel(isize::MAX / 2),
            (_, Some("Delete")) if on_list => self.srv_delete(),
            // Enter runs the default button (Connect) wherever the focus is; Space presses
            // a focused button.
            (Some("Enter"), Some("Enter")) => self.srv_connect(),
            _ => return false,
        }
        true
    }

    /// Puts the dialog on screen; true while it is open.
    pub(crate) fn render_srvcfg(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let Some(s) = &self.srvcfg else {
            if ui.get_srvcfg().open {
                ui.set_srvcfg(SrvCfgInfo::default());
            }
            return false;
        };
        if !s.dirty {
            return true;
        }
        // The selection is always visible: open the groups above it.
        if let Some(sel) = s.sel.clone() {
            for k in 1..sel.len() {
                let key = folder_key(&s.work.nodes, &sel[..k]);
                self.server_closed.remove(&key);
            }
        }
        let rows = self.srv_visible(&s.work);
        let Some(s) = &mut self.srvcfg else {
            return false;
        };
        if s.sel
            .as_ref()
            .is_some_and(|p| node_at(&s.work.nodes, p).is_none())
        {
            s.sel = None;
        }
        if s.sel.is_none() {
            s.sel = rows.first().cloned();
        }
        s.dirty = false;
        let closed = &self.server_closed;
        let model: Vec<SrvRow> = rows
            .iter()
            .filter_map(|p| {
                let n = node_at(&s.work.nodes, p)?;
                let (icon, text, folder) = match n {
                    ServerNode::Folder { name, .. } => {
                        let open = !closed.contains(&folder_key(&s.work.nodes, p));
                        (if open { "▾" } else { "▸" }, format!("📁 {name}"), true)
                    }
                    ServerNode::Server(e) if e.protocol == Protocol::Smb => {
                        let on = if s.mounted.contains(&e.name) {
                            " (mounted)"
                        } else {
                            ""
                        };
                        ("", format!("🌐 {}{on}", e.name), false)
                    }
                    ServerNode::Server(e) => ("", format!("☁️ {}", e.name), false),
                };
                Some(SrvRow {
                    twisty: icon.into(),
                    text: text.into(),
                    depth: (p.len() - 1) as i32,
                    folder,
                })
            })
            .collect();
        let sel = s
            .sel
            .as_ref()
            .and_then(|p| rows.iter().position(|r| r == p))
            .map_or(-1, |i| i as i32);
        let node = s.sel.as_ref().and_then(|p| node_at(&s.work.nodes, p));
        let server = matches!(node, Some(ServerNode::Server(_)));
        let mounted = matches!(node, Some(ServerNode::Server(e)) if e.protocol == Protocol::Smb && s.mounted.contains(&e.name));
        ui.set_srvcfg(SrvCfgInfo {
            open: true,
            rows: ModelRc::new(VecModel::from(model)),
            sel,
            can_connect: server,
            can_disconnect: mounted,
            can_duplicate: server,
            can_edit: node.is_some(),
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str) -> ServerNode {
        let mut e = new_server_entry(name);
        e.name = name.into();
        ServerNode::Server(e)
    }

    #[test]
    fn place_goes_into_a_selected_group_or_after_the_selection() {
        let mut nodes = vec![
            server("a"),
            ServerNode::Folder {
                name: "g".into(),
                children: vec![server("b")],
            },
        ];
        assert_eq!(
            place_node(&mut nodes, server("c"), &Place::Insert(Some(vec![1]))),
            vec![1, 1]
        );
        assert_eq!(
            place_node(&mut nodes, server("d"), &Place::Insert(Some(vec![0]))),
            vec![1]
        );
        assert_eq!(
            place_node(&mut nodes, server("e"), &Place::Insert(None)),
            vec![3]
        );
        assert_eq!(
            place_node(&mut nodes, server("f"), &Place::Replace(vec![0])),
            vec![0]
        );
        let names: Vec<&str> = nodes.iter().map(node_name).collect();
        assert_eq!(names, ["f", "d", "g", "e"]);
    }

    #[test]
    fn node_at_stops_at_missing_paths() {
        let nodes = vec![server("a")];
        assert!(node_at(&nodes, &[0]).is_some());
        assert!(node_at(&nodes, &[1]).is_none());
        assert!(node_at(&nodes, &[0, 0]).is_none());
    }
}
