//! Ported from `ui/lib.mjs`: the directory hotlist tree and the shared tree edits
//! of the hotlist and Connect to server dialogs (paths are arrays of indices).

use crate::location::is_remote;
use fxfm_core::hotlist::{HotItem, HotNode};
use fxfm_core::servers::ServerNode;

/// A node of a tree edited by index paths: hotlist submenus and server folders hold other nodes.
pub trait TreeNode: Sized {
    /// The nodes inside, for submenus and server folders; None for leaves.
    fn children(&self) -> Option<&Vec<Self>>;
    /// Mutable [`TreeNode::children`].
    fn children_mut(&mut self) -> Option<&mut Vec<Self>>;
}

impl TreeNode for HotNode {
    fn children(&self) -> Option<&Vec<Self>> {
        match self {
            HotNode::Submenu { children, .. } => Some(children),
            HotNode::Item(_) => None,
        }
    }
    fn children_mut(&mut self) -> Option<&mut Vec<Self>> {
        match self {
            HotNode::Submenu { children, .. } => Some(children),
            HotNode::Item(_) => None,
        }
    }
}

impl TreeNode for ServerNode {
    fn children(&self) -> Option<&Vec<Self>> {
        match self {
            ServerNode::Folder { children, .. } => Some(children),
            ServerNode::Server(_) => None,
        }
    }
    fn children_mut(&mut self) -> Option<&mut Vec<Self>> {
        match self {
            ServerNode::Folder { children, .. } => Some(children),
            ServerNode::Server(_) => None,
        }
    }
}

/// A hotlist title split into its label and accelerator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLabel {
    pub label: String,
    /// The lowercase accelerator letter.
    pub accel: Option<char>,
    /// Its char index in `label`.
    pub accel_index: Option<usize>,
}

/// Title -> label, accelerator (lowercase) and its index in the label; `&&` is a literal `&`.
pub fn menu_label(title: &str) -> MenuLabel {
    let mut label = String::new();
    let mut accel = None;
    let mut accel_index = None;
    let chars: Vec<char> = title.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '&' {
            label.push(chars[i]);
        } else if chars.get(i + 1) == Some(&'&') {
            label.push('&');
            i += 1;
        } else if i + 1 < chars.len() && accel.is_none() {
            accel = chars[i + 1].to_lowercase().next();
            accel_index = Some(label.chars().count());
        }
        i += 1;
    }
    MenuLabel {
        label,
        accel,
        accel_index,
    }
}

/// Appends the current location: title = last component, command = `cd <loc>` with `~` for home.
pub fn add_current(nodes: &mut Vec<HotNode>, location: &str, home: &str) {
    let trimmed = location.trim_end_matches('/');
    let title = match trimmed.rsplit('/').next() {
        Some(t) if !t.is_empty() => t,
        _ => location,
    };
    let mut shown = location.to_string();
    if !is_remote(location) {
        let h = home.trim_end_matches('/');
        if trimmed == h {
            shown = "~".into();
        } else if let Some(rest) = trimmed.strip_prefix(&format!("{h}/")) {
            shown = format!("~/{rest}");
        }
    }
    nodes.push(HotNode::Item(HotItem {
        title: title.to_string(),
        command: format!("cd {shown}"),
        target: String::new(),
    }));
}

fn node_title(n: &HotNode) -> &str {
    match n {
        HotNode::Item(i) => &i.title,
        HotNode::Submenu { title, .. } => title,
    }
}

/// Nodes whose title does not start with `hide_char` (recursive); returns copies.
pub fn visible_nodes(nodes: &[HotNode], hide_char: Option<char>) -> Vec<HotNode> {
    nodes
        .iter()
        .filter(|n| !hide_char.is_some_and(|c| node_title(n).starts_with(c)))
        .map(|n| match n {
            HotNode::Submenu { title, children } => HotNode::Submenu {
                title: title.clone(),
                children: visible_nodes(children, hide_char),
            },
            item => item.clone(),
        })
        .collect()
}

/// The node list that holds the node at `path` (array of indices).
pub fn parent_list<'a, N: TreeNode>(nodes: &'a [N], path: &[usize]) -> &'a [N] {
    let mut list = nodes;
    for &i in &path[..path.len().saturating_sub(1)] {
        list = list[i].children().expect("path through a leaf");
    }
    list
}

/// Mutable [`parent_list`].
pub fn parent_list_mut<'a, N: TreeNode>(nodes: &'a mut Vec<N>, path: &[usize]) -> &'a mut Vec<N> {
    let mut list = nodes;
    for &i in &path[..path.len().saturating_sub(1)] {
        list = list[i].children_mut().expect("path through a leaf");
    }
    list
}

/// Moves the node at `path` by `delta` inside its parent; no-op out of bounds. Returns the new path.
pub fn move_node<N: TreeNode>(nodes: &mut Vec<N>, path: &[usize], delta: isize) -> Vec<usize> {
    let list = parent_list_mut(nodes, path);
    let i = path[path.len() - 1];
    let j = i as isize + delta;
    if j < 0 || j as usize >= list.len() {
        return path.to_vec();
    }
    list.swap(i, j as usize);
    let mut p = path.to_vec();
    *p.last_mut().expect("non-empty path") = j as usize;
    p
}

/// Drag & drop: moves the node at `from` onto the row at `to`. Dropping on a submenu (or server
/// folder) puts the node at the end of it; otherwise it takes the target's slot (after it when
/// moving down within one list). Returns the new path, or None when impossible (onto itself or
/// its own subtree).
pub fn relocate_node<N: TreeNode>(
    nodes: &mut Vec<N>,
    from: &[usize],
    to: &[usize],
) -> Option<Vec<usize>> {
    if from.len() <= to.len() && from.iter().zip(to).all(|(a, b)| a == b) {
        return None;
    }
    let k = from.len() - 1;
    let from_last = from[k];
    let same_list = from[..k] == to[..to.len() - 1];
    let node = parent_list_mut(nodes, from).remove(from_last);
    // The removal shifts later siblings of the source (and what is inside them) up by one.
    let mut to = to.to_vec();
    if to.len() > k && to[..k] == from[..k] && to[k] > from_last {
        to[k] -= 1;
    }
    let idx = to[to.len() - 1];
    let list = parent_list_mut(nodes, &to);
    if let Some(children) = list[idx].children_mut() {
        children.push(node);
        to.push(children.len() - 1);
        return Some(to);
    }
    let at = if same_list && from_last <= idx {
        idx + 1
    } else {
        idx
    };
    list.insert(at, node);
    let last = to.len() - 1;
    to[last] = at;
    Some(to)
}

/// Connect to server: groups hold servers and groups, at most this many levels deep.
pub const GROUP_LEVELS: usize = 3;

/// How many levels of groups `nodes` has (0: no group).
pub fn group_levels<N: TreeNode>(nodes: &[N]) -> usize {
    nodes
        .iter()
        .filter_map(|n| n.children())
        .map(|c| 1 + group_levels(c))
        .max()
        .unwrap_or(0)
}

/// A change from `before` to `after` that makes the groups deeper than GROUP_LEVELS (a list
/// that was already deeper may still be edited, as long as it does not get deeper).
pub fn groups_too_deep<N: TreeNode>(before: &[N], after: &[N]) -> bool {
    let n = group_levels(after);
    n > GROUP_LEVELS && n > group_levels(before)
}

/// Alt+Left (Connect to server): the node at `path` leaves its group and follows it. New path,
/// or None at the top.
pub fn outdent_node<N: TreeNode>(nodes: &mut Vec<N>, path: &[usize]) -> Option<Vec<usize>> {
    if path.len() < 2 {
        return None;
    }
    let node = parent_list_mut(nodes, path).remove(path[path.len() - 1]);
    let group_path = &path[..path.len() - 1];
    let at = group_path[group_path.len() - 1] + 1;
    parent_list_mut(nodes, group_path).insert(at, node);
    let mut p = group_path[..group_path.len() - 1].to_vec();
    p.push(at);
    Some(p)
}

/// Alt+Right (Connect to server): the node at `path` goes to the end of the group right above
/// it. New path, or None.
pub fn indent_node<N: TreeNode>(nodes: &mut Vec<N>, path: &[usize]) -> Option<Vec<usize>> {
    let i = path[path.len() - 1];
    let list = parent_list_mut(nodes, path);
    let above = i.checked_sub(1)?;
    list[above].children()?;
    let node = list.remove(i);
    let group = list[above].children_mut()?;
    group.push(node);
    let mut p = path[..path.len() - 1].to_vec();
    p.push(above);
    p.push(group.len() - 1);
    Some(p)
}

/// Path of the node object `node` (by identity) in the tree, or None.
pub fn path_of<N: TreeNode>(nodes: &[N], node: &N) -> Option<Vec<usize>> {
    for (i, n) in nodes.iter().enumerate() {
        if std::ptr::eq(n, node) {
            return Some(vec![i]);
        }
        if let Some(mut p) = n.children().and_then(|c| path_of(c, node)) {
            p.insert(0, i);
            return Some(p);
        }
    }
    None
}

/// Double click on a menu item: adds `ch` at the start of the title, or removes it.
pub fn toggle_hidden(title: &str, ch: char) -> String {
    match title.strip_prefix(ch) {
        Some(rest) => rest.to_string(),
        None => format!("{ch}{title}"),
    }
}

/// A row of the configure list.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatRow<'a, N> {
    pub path: Vec<usize>,
    pub node: &'a N,
    pub depth: usize,
}

/// The rows of the configure list, with submenu children following their parent.
pub fn flatten_nodes<N: TreeNode>(nodes: &[N]) -> Vec<FlatRow<'_, N>> {
    fn walk<'a, N: TreeNode>(
        nodes: &'a [N],
        depth: usize,
        prefix: &[usize],
        out: &mut Vec<FlatRow<'a, N>>,
    ) {
        for (i, node) in nodes.iter().enumerate() {
            let mut path = prefix.to_vec();
            path.push(i);
            out.push(FlatRow {
                path: path.clone(),
                node,
                depth,
            });
            if let Some(c) = node.children() {
                walk(c, depth + 1, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(nodes, 0, &[], &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::servers::ServerEntry;

    fn item(t: &str) -> HotNode {
        HotNode::Item(HotItem {
            title: t.into(),
            command: String::new(),
            target: String::new(),
        })
    }
    fn sub(t: &str, children: Vec<HotNode>) -> HotNode {
        HotNode::Submenu {
            title: t.into(),
            children,
        }
    }
    fn titles(n: &[HotNode]) -> Vec<&str> {
        n.iter().map(node_title).collect()
    }
    fn mk() -> Vec<HotNode> {
        vec![item("a"), sub("S", vec![item("b")]), item("d")]
    }

    #[test]
    fn menu_label_accelerator() {
        assert_eq!(
            menu_label("&Downloads"),
            MenuLabel {
                label: "Downloads".into(),
                accel: Some('d'),
                accel_index: Some(0)
            }
        );
        assert_eq!(
            menu_label("A&&B"),
            MenuLabel {
                label: "A&B".into(),
                accel: None,
                accel_index: None
            }
        );
        assert_eq!(
            menu_label("Pro&jekti &x"),
            MenuLabel {
                label: "Projekti x".into(),
                accel: Some('j'),
                accel_index: Some(3)
            }
        );
        assert_eq!(menu_label("Plain").accel, None);
    }

    #[test]
    fn add_current_titles_and_home() {
        let home = "/Users/x";
        let mut n = Vec::new();
        add_current(&mut n, "/Users/x/Documents/PVT", home);
        add_current(&mut n, "/Users/x", home);
        add_current(&mut n, "/", home);
        add_current(&mut n, "sftp://h/var/www", home);
        assert_eq!(
            n[0],
            HotNode::Item(HotItem {
                title: "PVT".into(),
                command: "cd ~/Documents/PVT".into(),
                target: String::new()
            })
        );
        let HotNode::Item(i1) = &n[1] else { panic!() };
        assert_eq!(i1.command, "cd ~");
        assert_eq!(node_title(&n[2]), "/");
        let HotNode::Item(i3) = &n[3] else { panic!() };
        assert_eq!(i3.command, "cd sftp://h/var/www");
    }

    #[test]
    fn visible_nodes_drops_hidden_recursively() {
        let nodes = vec![item("?old"), sub("S", vec![item("?x"), item("y")])];
        let v = visible_nodes(&nodes, Some('?'));
        assert_eq!(v.len(), 1);
        assert_eq!(titles(v[0].children().unwrap()), ["y"]);
        assert_eq!(visible_nodes(&nodes, None).len(), 2);
    }

    #[test]
    fn move_node_swaps_and_stops_at_bounds() {
        let mut n = mk();
        assert_eq!(move_node(&mut n, &[0], 1), [1]);
        assert_eq!(titles(&n), ["S", "a", "d"]);
        let mut n = vec![item("a"), sub("S", vec![item("b"), item("c")]), item("d")];
        assert_eq!(move_node(&mut n, &[0], -1), [0]);
        assert_eq!(move_node(&mut n, &[2], 1), [2]);
        assert_eq!(titles(&n), ["a", "S", "d"]);
        assert_eq!(move_node(&mut n, &[1, 1], -1), [1, 0]);
        assert_eq!(titles(n[1].children().unwrap()), ["c", "b"]);
        assert_eq!(move_node(&mut n, &[1, 0], -1), [1, 0]);
    }

    #[test]
    fn relocate_node_cases() {
        let mut n = mk();
        assert_eq!(relocate_node(&mut n, &[0], &[1]), Some(vec![0, 1]));
        assert_eq!(titles(&n), ["S", "d"]);
        assert_eq!(titles(n[0].children().unwrap()), ["b", "a"]);
        let mut n = mk();
        assert_eq!(relocate_node(&mut n, &[0], &[2]), Some(vec![2]));
        assert_eq!(titles(&n), ["S", "d", "a"]);
        let mut n = mk();
        assert_eq!(relocate_node(&mut n, &[2], &[0]), Some(vec![0]));
        assert_eq!(titles(&n), ["d", "a", "S"]);
        let mut n = mk();
        assert_eq!(relocate_node(&mut n, &[1, 0], &[0]), Some(vec![0]));
        assert_eq!(titles(&n), ["b", "a", "S", "d"]);
        let mut n = mk();
        assert_eq!(relocate_node(&mut n, &[1], &[1, 0]), None);
        assert_eq!(relocate_node(&mut n, &[1], &[1]), None);
    }

    #[test]
    fn toggle_hidden_adds_or_removes() {
        assert_eq!(toggle_hidden("Downloads", '?'), "?Downloads");
        assert_eq!(toggle_hidden("?Downloads", '?'), "Downloads");
    }

    #[test]
    fn flatten_nodes_depth() {
        let nodes = vec![sub("S", vec![item("b")]), item("d")];
        let rows = flatten_nodes(&nodes);
        let got: Vec<(Vec<usize>, usize)> =
            rows.iter().map(|r| (r.path.clone(), r.depth)).collect();
        assert_eq!(got, [(vec![0], 0), (vec![0, 0], 1), (vec![1], 0)]);
    }

    #[test]
    fn path_of_finds_by_identity() {
        let nodes = mk();
        let b = &nodes[1].children().unwrap()[0];
        assert_eq!(path_of(&nodes, b), Some(vec![1, 0]));
        assert_eq!(path_of(&nodes, &item("a")), None);
    }

    fn srv(name: &str) -> ServerNode {
        ServerNode::Server(ServerEntry {
            name: name.into(),
            ..Default::default()
        })
    }
    fn grp(name: &str, children: Vec<ServerNode>) -> ServerNode {
        ServerNode::Folder {
            name: name.into(),
            children,
        }
    }
    fn names(n: &[ServerNode]) -> Vec<String> {
        n.iter()
            .map(|x| match x {
                ServerNode::Folder { name, .. } => name.clone(),
                ServerNode::Server(s) => s.name.clone(),
            })
            .collect()
    }

    #[test]
    fn group_levels_and_too_deep() {
        assert_eq!(group_levels(&[srv("a")]), 0);
        let three = vec![
            grp("A", vec![grp("B", vec![grp("C", vec![srv("x")])])]),
            srv("y"),
        ];
        assert_eq!(group_levels(&three), 3);
        assert!(!groups_too_deep(&[], &three));
        let four = vec![grp(
            "A",
            vec![grp("B", vec![grp("C", vec![grp("D", vec![])])])],
        )];
        assert!(groups_too_deep(&three, &four));
        // An old list that is already deeper can still be edited without getting deeper.
        let mut more = four.clone();
        more.push(srv("z"));
        assert!(!groups_too_deep(&four, &more));
    }

    #[test]
    fn outdent_and_indent() {
        let mut nodes = vec![
            grp("A", vec![srv("a1"), grp("B", vec![srv("b1")])]),
            srv("x"),
        ];
        assert_eq!(outdent_node(&mut nodes, &[1]), None);
        assert_eq!(outdent_node(&mut nodes, &[0, 1, 0]), Some(vec![0, 2]));
        assert_eq!(names(nodes[0].children().unwrap()), ["a1", "B", "b1"]);
        assert!(nodes[0].children().unwrap()[1]
            .children()
            .unwrap()
            .is_empty());
        assert_eq!(outdent_node(&mut nodes, &[0, 0]), Some(vec![1]));
        assert_eq!(names(&nodes), ["A", "a1", "x"]);
        // x has a server above it: nothing; a1 has group A above it: it goes to A's end.
        assert_eq!(indent_node(&mut nodes, &[2]), None);
        assert_eq!(indent_node(&mut nodes, &[1]), Some(vec![0, 2]));
        assert_eq!(names(nodes[0].children().unwrap()), ["B", "b1", "a1"]);
        assert_eq!(indent_node(&mut nodes, &[0]), None);
    }
}
