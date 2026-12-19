//! Ported from `ui/lib.mjs`: Synchronize dirs (modes, per-row actions, the job plan,
//! the list sort, the Show filter) and the branch view (Ctrl+B) lists. Rows come from the
//! backend as `fxfm_core::sync::Row`.

use std::cmp::Ordering;
use std::collections::HashMap;

use fxfm_core::sync::{join, Row, State};
use serde::Deserialize;

use crate::format::group_thousands;
use crate::text::strip_marks;

/// Synchronize dirs modes. Each proposes a direction per row (`sync_mode_action`); the user
/// can still change every row before Synchronize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    TwoWay,
    MirrorRight,
    MirrorLeft,
    UpdateRight,
    UpdateLeft,
    DeleteRight,
    DeleteLeft,
}

impl SyncMode {
    /// The id kept in the layout ("twoWay", "mirrorRight" …).
    pub fn id(self) -> &'static str {
        match self {
            SyncMode::TwoWay => "twoWay",
            SyncMode::MirrorRight => "mirrorRight",
            SyncMode::MirrorLeft => "mirrorLeft",
            SyncMode::UpdateRight => "updateRight",
            SyncMode::UpdateLeft => "updateLeft",
            SyncMode::DeleteRight => "deleteRight",
            SyncMode::DeleteLeft => "deleteLeft",
        }
    }

    /// The mode with this id; unknown ids give two-way (as the JS `default` branch does).
    pub fn from_id(id: &str) -> SyncMode {
        SYNC_MODES
            .iter()
            .find(|(m, _)| m.id() == id)
            .map_or(SyncMode::TwoWay, |(m, _)| *m)
    }
}

/// Synchronize dirs modes as (mode, label).
pub const SYNC_MODES: [(SyncMode, &str); 7] = [
    (SyncMode::TwoWay, "Two-way (newer and missing go both ways)"),
    (
        SyncMode::MirrorRight,
        "Mirror → (make the right side like the left)",
    ),
    (
        SyncMode::MirrorLeft,
        "Mirror ← (make the left side like the right)",
    ),
    (
        SyncMode::UpdateRight,
        "Update → (new and newer files to the right)",
    ),
    (
        SyncMode::UpdateLeft,
        "Update ← (new and newer files to the left)",
    ),
    (
        SyncMode::DeleteRight,
        "Delete on the right what the left lacks",
    ),
    (
        SyncMode::DeleteLeft,
        "Delete on the left what the right lacks",
    ),
];

/// What Synchronize does with a row: copy a way, delete the item on a side (to the Trash), or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    Right,
    Left,
    DelRight,
    DelLeft,
    None,
}

/// Default direction of a compared row (`state` from `sync_compare`): newer / one-sided goes over.
pub fn sync_default_action(state: State) -> SyncAction {
    match state {
        State::LeftOnly | State::LeftNewer => SyncAction::Right,
        State::RightOnly | State::RightNewer => SyncAction::Left,
        _ => SyncAction::None,
    }
}

/// Direction `mode` proposes for `row`: copy that way, move the item on that side to the Trash,
/// or none. Mirror copies every difference one way and deletes what the source lacks; Update
/// only copies new and newer items one way.
pub fn sync_mode_action(mode: SyncMode, row: &Row) -> SyncAction {
    use State::*;
    use SyncAction::{DelLeft, DelRight, Left, Right};
    let s = row.state;
    let pick = |a| {
        if sync_action_allowed(row, a) {
            a
        } else {
            SyncAction::None
        }
    };
    match mode {
        SyncMode::MirrorRight => match s {
            RightOnly => pick(DelRight),
            LeftOnly | LeftNewer | RightNewer | Differs => pick(Right),
            _ => SyncAction::None,
        },
        SyncMode::MirrorLeft => match s {
            LeftOnly => pick(DelLeft),
            RightOnly | RightNewer | LeftNewer | Differs => pick(Left),
            _ => SyncAction::None,
        },
        SyncMode::UpdateRight => match s {
            LeftOnly | LeftNewer => pick(Right),
            _ => SyncAction::None,
        },
        SyncMode::UpdateLeft => match s {
            RightOnly | RightNewer => pick(Left),
            _ => SyncAction::None,
        },
        SyncMode::DeleteRight => {
            if s == RightOnly {
                pick(DelRight)
            } else {
                SyncAction::None
            }
        }
        SyncMode::DeleteLeft => {
            if s == LeftOnly {
                pick(DelLeft)
            } else {
                SyncAction::None
            }
        }
        SyncMode::TwoWay => sync_default_action(s),
    }
}

/// May `row` get `action`? Copying needs the source item, deleting the item on that side.
pub fn sync_action_allowed(row: &Row, action: SyncAction) -> bool {
    if action == SyncAction::None {
        return true;
    }
    if matches!(row.state, State::TypeMismatch | State::NameClash) {
        return false;
    }
    // A folder on both sides is compared inside; copying or deleting it whole would hit every file in it.
    if matches!((&row.left, &row.right), (Some(l), Some(r)) if l.is_dir && r.is_dir) {
        return false;
    }
    match action {
        SyncAction::Right | SyncAction::DelLeft => row.left.is_some(),
        SyncAction::Left | SyncAction::DelRight => row.right.is_some(),
        SyncAction::None => true,
    }
}

/// The symbol of an action in the list.
pub fn sync_symbol(action: SyncAction, state: State) -> &'static str {
    match action {
        SyncAction::Right => "→",
        SyncAction::Left => "←",
        SyncAction::DelRight => "→✕",
        SyncAction::DelLeft => "✕←",
        SyncAction::None if state == State::Equal => "=",
        SyncAction::None => "≠",
    }
}

/// A job Synchronize hands to the file operations.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncJob {
    /// Copy `sources` (all from folder `cwd`) to `dest`; a dest ending with "/" is a folder.
    Copy {
        sources: Vec<String>,
        dest: String,
        cwd: String,
    },
    /// Delete `paths`, to the Trash when `to_trash`.
    Delete { paths: Vec<String>, to_trash: bool },
}

/// Jobs for the rows with an action (`actions[i]` for `rows[i]`), copies first, then deletes:
/// sources from one folder into the same folder on the other side are one copy job (dest ends
/// with "/": into that folder); a file spelled differently on the target (NFC/NFD) is copied
/// onto that exact path instead, so no second file appears. Deletes go to the Trash (servers,
/// network shares and archives: permanently, the delete job asks).
pub fn sync_plan(rows: &[Row], actions: &[SyncAction]) -> Vec<SyncJob> {
    let mut groups: HashMap<String, usize> = HashMap::new();
    let mut jobs: Vec<SyncJob> = Vec::new();
    let (mut del_left, mut del_right) = (Vec::new(), Vec::new());
    for (row, &a) in rows.iter().zip(actions) {
        if a == SyncAction::None || !sync_action_allowed(row, a) {
            continue;
        }
        let (src, src_dir, dst, dst_dir) = match a {
            SyncAction::DelLeft => {
                del_left.push(join(&row.left_dir, &row.left.as_ref().unwrap().name));
                continue;
            }
            SyncAction::DelRight => {
                del_right.push(join(&row.right_dir, &row.right.as_ref().unwrap().name));
                continue;
            }
            SyncAction::Right => (&row.left, &row.left_dir, &row.right, &row.right_dir),
            _ => (&row.right, &row.right_dir, &row.left, &row.left_dir),
        };
        let src = src.as_ref().unwrap();
        let from = join(src_dir, &src.name);
        if let Some(d) = dst.as_ref().filter(|d| d.name != src.name) {
            jobs.push(SyncJob::Copy {
                sources: vec![from],
                dest: join(dst_dir, &d.name),
                cwd: src_dir.clone(),
            });
            continue;
        }
        let key = format!("{a:?}\n{src_dir}\n{dst_dir}");
        let at = *groups.entry(key).or_insert_with(|| {
            jobs.push(SyncJob::Copy {
                sources: Vec::new(),
                dest: format!("{}/", dst_dir.trim_end_matches('/')),
                cwd: src_dir.clone(),
            });
            jobs.len() - 1
        });
        if let SyncJob::Copy { sources, .. } = &mut jobs[at] {
            sources.push(from);
        }
    }
    for paths in [del_right, del_left] {
        if !paths.is_empty() {
            jobs.push(SyncJob::Delete {
                paths,
                to_trash: true,
            });
        }
    }
    jobs
}

/// Counts for the summary line: items and bytes copied each way, items deleted on each side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncCounts {
    pub right: u64,
    pub left: u64,
    pub right_bytes: u64,
    pub left_bytes: u64,
    pub del_right: u64,
    pub del_left: u64,
}

/// Counts for the summary line of the rows with an action.
pub fn sync_counts(rows: &[Row], actions: &[SyncAction]) -> SyncCounts {
    let mut c = SyncCounts::default();
    for (row, &a) in rows.iter().zip(actions) {
        if a == SyncAction::None || !sync_action_allowed(row, a) {
            continue;
        }
        let src = match a {
            SyncAction::Right => &row.left,
            SyncAction::Left => &row.right,
            _ => &None,
        };
        let bytes = src
            .as_ref()
            .map_or(0, |s| if s.is_dir { 0 } else { s.size });
        match a {
            SyncAction::Right => {
                c.right += 1;
                c.right_bytes += bytes;
            }
            SyncAction::Left => {
                c.left += 1;
                c.left_bytes += bytes;
            }
            SyncAction::DelRight => c.del_right += 1,
            SyncAction::DelLeft => c.del_left += 1,
            SyncAction::None => {}
        }
    }
    c
}

/// Columns of the Synchronize dirs list, left to right (the header's sort keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncColumn {
    LeftName,
    LeftSize,
    LeftDate,
    Action,
    RightDate,
    RightSize,
    RightName,
}

/// Columns of the Synchronize dirs list, left to right.
pub const SYNC_COLUMNS: [SyncColumn; 7] = [
    SyncColumn::LeftName,
    SyncColumn::LeftSize,
    SyncColumn::LeftDate,
    SyncColumn::Action,
    SyncColumn::RightDate,
    SyncColumn::RightSize,
    SyncColumn::RightName,
];

/// Sort order of the direction column: → first (with deletes on the right), then ←, unchanged, ignored.
fn action_rank(a: SyncAction, state: State) -> i64 {
    match a {
        SyncAction::Right => 0,
        SyncAction::DelRight => 1,
        SyncAction::Left => 2,
        SyncAction::DelLeft => 3,
        SyncAction::None if state == State::Equal => 4,
        SyncAction::None => 5,
    }
}

enum Key {
    /// The row has no item on that side: always last.
    Missing,
    Num(i64),
    Text(String),
}

/// `indexes` (into `rows`) sorted by `column` (None keeps the compare order), descending when
/// `desc`. Rows missing the item of that side sort after the others; ties go by path. By
/// direction: copies → (and deletes on the right), copies ← (and deletes on the left), equal,
/// then the not copied differences. Text compares like `Intl.Collator({numeric: true})`, see
/// `collate`.
pub fn sync_sort(
    rows: &[Row],
    actions: &[SyncAction],
    indexes: &[usize],
    column: Option<SyncColumn>,
    desc: bool,
) -> Vec<usize> {
    let Some(column) = column else {
        return indexes.to_vec();
    };
    let left = matches!(
        column,
        SyncColumn::LeftName | SyncColumn::LeftSize | SyncColumn::LeftDate
    );
    let key = |i: usize| {
        let row = &rows[i];
        if column == SyncColumn::Action {
            return Key::Num(action_rank(actions[i], row.state));
        }
        let Some(item) = (if left { &row.left } else { &row.right }) else {
            return Key::Missing;
        };
        match column {
            SyncColumn::LeftSize | SyncColumn::RightSize => {
                Key::Num(if item.is_dir { -1 } else { item.size as i64 })
            }
            SyncColumn::LeftDate | SyncColumn::RightDate => Key::Num(item.mtime),
            _ => Key::Text(row.rel.to_lowercase()),
        }
    };
    // Keys once per row: big lists sort in one pass of cheap comparisons.
    let keys: HashMap<usize, Key> = indexes.iter().map(|&i| (i, key(i))).collect();
    let by_path = |a: usize, b: usize| collate(&rows[a].rel, &rows[b].rel);
    let mut out = indexes.to_vec();
    out.sort_by(|&a, &b| match (&keys[&a], &keys[&b]) {
        (Key::Missing, Key::Missing) => by_path(a, b),
        (Key::Missing, _) => Ordering::Greater,
        (_, Key::Missing) => Ordering::Less,
        (ka, kb) => {
            let c = match (ka, kb) {
                (Key::Text(x), Key::Text(y)) => collate(x, y),
                (Key::Num(x), Key::Num(y)) => x.cmp(y),
                _ => Ordering::Equal,
            };
            (if desc { c.reverse() } else { c }).then_with(|| by_path(a, b))
        }
    });
    out
}

/// Text order like `Intl.Collator(undefined, { numeric: true })` as far as it can be told
/// without the ICU tables: digit runs compare by value; letters compare ignoring case and
/// accents first (space < punctuation < digits < letters; letters of other scripts by code
/// point), then accents, then case (lower before upper).
fn collate(a: &str, b: &str) -> Ordering {
    /// Punctuation and symbols in ICU root order.
    const PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    enum P {
        Space,
        Punct(usize),
        Num(String),
        Letter(char),
    }
    // (primary, accent, upper)
    fn units(s: &str) -> Vec<(P, char, bool)> {
        let cs: Vec<char> = s.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if c.is_ascii_digit() {
                let s0 = i;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
                let digits: String = cs[s0..i].iter().collect();
                out.push((
                    P::Num(digits.trim_start_matches('0').to_string()),
                    ' ',
                    false,
                ));
                continue;
            }
            i += 1;
            if c.is_whitespace() {
                out.push((P::Space, ' ', false));
            } else if let Some(p) = PUNCT.find(c) {
                out.push((P::Punct(p), ' ', false));
            } else {
                let base = strip_marks(c);
                let upper = base.is_uppercase();
                let low = base.to_lowercase().next().unwrap_or(base);
                out.push((P::Letter(low), if base == c { ' ' } else { c }, upper));
            }
        }
        out
    }
    fn class(p: &P) -> u8 {
        match p {
            P::Space => 0,
            P::Punct(_) => 1,
            P::Num(_) => 2,
            P::Letter(_) => 3,
        }
    }
    let (ua, ub) = (units(a), units(b));
    for (x, y) in ua.iter().zip(&ub) {
        let c = class(&x.0)
            .cmp(&class(&y.0))
            .then_with(|| match (&x.0, &y.0) {
                (P::Punct(p), P::Punct(q)) => p.cmp(q),
                (P::Num(p), P::Num(q)) => p.len().cmp(&q.len()).then_with(|| p.cmp(q)),
                (P::Letter(p), P::Letter(q)) => p.cmp(q),
                _ => Ordering::Equal,
            });
        if c != Ordering::Equal {
            return c;
        }
    }
    ua.len().cmp(&ub.len()).then_with(|| {
        ua.iter()
            .zip(&ub)
            .map(|(x, y)| x.1.cmp(&y.1))
            .find(|c| *c != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                ua.iter()
                    .zip(&ub)
                    .map(|(x, y)| x.2.cmp(&y.2))
                    .find(|c| *c != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            })
    })
}

// ---------------------------------------------------------------- branch view (Ctrl+B)

/// One file of a `branch_list` answer (as the backend's `BranchItem`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchItem {
    pub path: String,
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    pub in_archive: bool,
}

/// A `branch_list` answer (as the backend's `BranchList`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub items: Vec<BranchItem>,
    pub truncated: bool,
    pub unreadable: usize,
}

/// A results-list entry made of a branch item.
#[derive(Debug, Clone, PartialEq)]
pub struct BranchEntry {
    /// The path below the folder.
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub hidden: bool,
    pub in_archive: bool,
    pub mounted: bool,
    pub mode: u32,
    pub is_symlink: bool,
}

/// Results-list entries of a `branch_list` answer: named by their path below the folder.
pub fn branch_entries(items: &[BranchItem]) -> Vec<BranchEntry> {
    items
        .iter()
        .map(|it| BranchEntry {
            name: it.rel.clone(),
            path: it.path.clone(),
            is_dir: false,
            size: it.size,
            mtime: it.mtime,
            hidden: false,
            in_archive: it.in_archive,
            mounted: true,
            mode: 0,
            is_symlink: false,
        })
        .collect()
}

/// Status line after Ctrl+B: how many files, and what was left out.
pub fn branch_status(list: &BranchList) -> String {
    let n = group_thousands(list.items.len() as i64);
    let mut parts = vec![format!("Branch view: {n} file(s)")];
    if list.truncated {
        parts.push(format!("only the first {n}"));
    }
    if list.unreadable > 0 {
        parts.push(format!("{} folder(s) could not be read", list.unreadable));
    }
    parts.join(" · ")
}

/// The Show filter group of a Synchronize dirs row: copied or deleted on the right / on the
/// left, equal, or a difference that is not copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncShowKind {
    Right,
    Left,
    Equal,
    Diff,
}

/// The Show filter group of a Synchronize dirs row for its `action`.
pub fn sync_show_kind(row: &Row, action: SyncAction) -> SyncShowKind {
    match action {
        SyncAction::Right | SyncAction::DelRight => SyncShowKind::Right,
        SyncAction::Left | SyncAction::DelLeft => SyncShowKind::Left,
        SyncAction::None if row.state == State::Equal => SyncShowKind::Equal,
        SyncAction::None => SyncShowKind::Diff,
    }
}

/// The Show filter buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncShowFilter {
    pub right: bool,
    pub left: bool,
    pub diff: bool,
    pub equal: bool,
}

/// The Show filter from a kept layout (JSON `{show: {right, left, diff, equal}}`); older
/// layouts had `showEqual` only.
pub fn sync_show_filter(saved: Option<&serde_json::Value>) -> SyncShowFilter {
    let on = |k: &str, dflt: bool| {
        saved
            .and_then(|s| s.get("show"))
            .and_then(|s| s.get(k))
            .and_then(|v| v.as_bool())
            .unwrap_or(dflt)
    };
    let show_equal = saved
        .and_then(|s| s.get("showEqual"))
        .and_then(|v| v.as_bool())
        == Some(true);
    SyncShowFilter {
        right: on("right", true),
        left: on("left", true),
        diff: on("diff", true),
        equal: on("equal", show_equal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxfm_core::sync::Item;
    use serde_json::json;

    /// `l` / `r`: None = missing, Some(None) = same name as `rel`, Some(Some(n)) = name n.
    fn srow(
        rel: &str,
        state: State,
        l: Option<Option<&str>>,
        r: Option<Option<&str>>,
        ld: &str,
        rd: &str,
    ) -> Row {
        let item = |o: Option<Option<&str>>, size| {
            o.map(|n| Item {
                name: n.unwrap_or(rel).into(),
                is_dir: false,
                size,
                mtime: 0,
            })
        };
        Row {
            rel: rel.into(),
            left_dir: ld.into(),
            right_dir: rd.into(),
            left: item(l, 10),
            right: item(r, 20),
            state,
        }
    }

    /// The JS default: both sides present with the rel as name, in /L and /R.
    fn both(rel: &str, state: State) -> Row {
        srow(rel, state, Some(None), Some(None), "/L", "/R")
    }
    fn lonly(rel: &str, state: State) -> Row {
        srow(rel, state, Some(None), None, "/L", "/R")
    }
    fn ronly(rel: &str, state: State) -> Row {
        srow(rel, state, None, Some(None), "/L", "/R")
    }
    fn dirs(mut r: Row) -> Row {
        r.left.as_mut().unwrap().is_dir = true;
        r.right.as_mut().unwrap().is_dir = true;
        r
    }
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    use SyncAction::{DelLeft, DelRight, Left, Right};
    const NO: SyncAction = SyncAction::None;

    #[test]
    fn sync_default_action_allowed_symbol() {
        assert_eq!(sync_default_action(State::LeftOnly), Right);
        assert_eq!(sync_default_action(State::LeftNewer), Right);
        assert_eq!(sync_default_action(State::RightOnly), Left);
        assert_eq!(sync_default_action(State::RightNewer), Left);
        for st in [State::Equal, State::Differs, State::TypeMismatch] {
            assert_eq!(sync_default_action(st), NO);
        }
        assert!(!sync_action_allowed(&lonly("a", State::LeftOnly), Left));
        assert!(sync_action_allowed(&lonly("a", State::LeftOnly), Right));
        let tm = srow("a", State::TypeMismatch, None, None, "/L", "/R");
        assert!(!sync_action_allowed(&tm, Right));
        assert!(sync_action_allowed(&tm, NO));
        assert!(!sync_action_allowed(&lonly("a", State::NameClash), Right));
        assert_eq!(
            sync_mode_action(SyncMode::MirrorRight, &lonly("a", State::NameClash)),
            NO
        );
        let b = dirs(both("d", State::Equal));
        assert!(!sync_action_allowed(&b, Right));
        assert_eq!(sync_plan(&[b], &[Right]), []);
        assert_eq!(sync_symbol(Right, State::Differs), "→");
        assert_eq!(sync_symbol(NO, State::Equal), "=");
        assert_eq!(sync_symbol(NO, State::Differs), "≠");
        assert_eq!(sync_symbol(DelRight, State::RightOnly), "→✕");
        assert_eq!(sync_symbol(DelLeft, State::LeftOnly), "✕←");
    }

    #[test]
    fn sync_plan_one_job_per_folder_pair_and_direction_into_the_folder() {
        let rows = vec![
            both("a", State::LeftNewer),
            lonly("b", State::LeftOnly),
            both("c", State::RightNewer),
            srow(
                "d/x",
                State::LeftOnly,
                Some(Some("x")),
                None,
                "/L/d",
                "/R/d",
            ),
            both("e", State::Equal),
            srow("f", State::TypeMismatch, None, None, "/L", "/R"),
        ];
        let acts = [Right, Right, Left, Right, NO, Right];
        let copy = |src: &[&str], dest: &str, cwd: &str| SyncJob::Copy {
            sources: s(src),
            dest: dest.into(),
            cwd: cwd.into(),
        };
        assert_eq!(
            sync_plan(&rows, &acts),
            [
                copy(&["/L/a", "/L/b"], "/R/", "/L"),
                copy(&["/R/c"], "/L/", "/R"),
                copy(&["/L/d/x"], "/R/d/", "/L/d")
            ]
        );
        assert_eq!(
            sync_counts(&rows, &acts),
            SyncCounts {
                right: 3,
                left: 1,
                right_bytes: 30,
                left_bytes: 20,
                del_right: 0,
                del_left: 0
            }
        );
    }

    #[test]
    fn sync_plan_a_target_spelled_differently_is_overwritten_at_its_exact_path() {
        let rows = vec![srow(
            "č.txt",
            State::LeftNewer,
            Some(None),
            Some(None),
            "sftp://s/a",
            "/R/",
        )];
        let copy = |src: &str, dest: &str, cwd: &str| SyncJob::Copy {
            sources: s(&[src]),
            dest: dest.into(),
            cwd: cwd.into(),
        };
        // (the names differ in the JS test by NFC/NFD spelling; here the right name is NFD)
        let mut r = rows[0].clone();
        r.right.as_mut().unwrap().name = "c\u{30c}.txt".into();
        assert_eq!(
            sync_plan(&[r.clone()], &[Right]),
            [copy("sftp://s/a/č.txt", "/R/c\u{30c}.txt", "sftp://s/a")]
        );
        assert_eq!(
            sync_plan(&[r], &[Left]),
            [copy("/R/c\u{30c}.txt", "sftp://s/a/č.txt", "/R/")]
        );
        // Same spelling: copied into the folder.
        assert_eq!(
            sync_plan(&rows, &[Right]),
            [copy("sftp://s/a/č.txt", "/R/", "sftp://s/a")]
        );
    }

    #[test]
    fn sync_mode_action_mirror_copies_every_difference_one_way_and_deletes_what_the_source_lacks() {
        let rows = [
            lonly("lo", State::LeftOnly),
            ronly("ro", State::RightOnly),
            both("ln", State::LeftNewer),
            both("rn", State::RightNewer),
            both("df", State::Differs),
            both("eq", State::Equal),
            srow("tm", State::TypeMismatch, None, None, "/L", "/R"),
        ];
        let run = |m| {
            rows.iter()
                .map(|r| sync_mode_action(m, r))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            run(SyncMode::MirrorRight),
            [Right, DelRight, Right, Right, Right, NO, NO]
        );
        assert_eq!(
            run(SyncMode::MirrorLeft),
            [DelLeft, Left, Left, Left, Left, NO, NO]
        );
        assert_eq!(
            run(SyncMode::UpdateRight),
            [Right, NO, Right, NO, NO, NO, NO]
        );
        assert_eq!(run(SyncMode::UpdateLeft), [NO, Left, NO, Left, NO, NO, NO]);
        assert_eq!(
            run(SyncMode::DeleteRight),
            [NO, DelRight, NO, NO, NO, NO, NO]
        );
        assert_eq!(run(SyncMode::DeleteLeft), [DelLeft, NO, NO, NO, NO, NO, NO]);
        assert_eq!(
            run(SyncMode::TwoWay),
            [Right, Left, Right, Left, NO, NO, NO]
        );
        assert_eq!(SyncMode::from_id("bogus"), SyncMode::TwoWay);
        assert_eq!(SyncMode::from_id("mirrorLeft"), SyncMode::MirrorLeft);
    }

    #[test]
    fn sync_action_allowed_and_plan_deletes_need_that_sides_item_never_a_shared_folder_copies_first(
    ) {
        assert!(!sync_action_allowed(
            &lonly("lo", State::LeftOnly),
            DelRight
        ));
        assert!(sync_action_allowed(&lonly("lo", State::LeftOnly), DelLeft));
        assert!(!sync_action_allowed(
            &dirs(both("d", State::Equal)),
            DelRight
        ));
        let rows = vec![
            ronly("ro", State::RightOnly),
            lonly("lo", State::LeftOnly),
            srow("x", State::LeftOnly, Some(None), None, "/L/d", "/R/d"),
        ];
        let acts = [DelRight, Right, DelLeft];
        assert_eq!(
            sync_plan(&rows, &acts),
            [
                SyncJob::Copy {
                    sources: s(&["/L/lo"]),
                    dest: "/R/".into(),
                    cwd: "/L".into()
                },
                SyncJob::Delete {
                    paths: s(&["/R/ro"]),
                    to_trash: true
                },
                SyncJob::Delete {
                    paths: s(&["/L/d/x"]),
                    to_trash: true
                },
            ]
        );
        assert_eq!(
            sync_counts(&rows, &acts),
            SyncCounts {
                right: 1,
                left: 0,
                right_bytes: 10,
                left_bytes: 0,
                del_right: 1,
                del_left: 1
            }
        );
    }

    #[test]
    fn sync_sort_by_direction_size_date_name_missing_side_last_desc() {
        let mut rows = vec![
            both("e", State::Equal),
            both("d", State::Differs),
            both("l", State::RightNewer),
            lonly("r2", State::LeftOnly),
            both("r1", State::LeftNewer),
            ronly("x", State::RightOnly),
        ];
        let actions = [NO, NO, Left, Right, Right, DelRight];
        let all = [0, 1, 2, 3, 4, 5];
        let rels = |rows: &[Row], idx: Vec<usize>| {
            idx.iter().map(|&i| rows[i].rel.clone()).collect::<Vec<_>>()
        };
        let sort =
            |rows: &[Row], idx: &[usize], c, d| rels(rows, sync_sort(rows, &actions, idx, c, d));
        use SyncColumn::*;
        assert_eq!(
            sort(&rows, &all, Some(Action), false),
            ["r1", "r2", "x", "l", "e", "d"]
        );
        assert_eq!(
            sort(&rows, &all, Some(Action), true),
            ["d", "e", "l", "x", "r1", "r2"]
        );
        assert_eq!(
            sort(&rows, &all, Some(LeftName), false),
            ["d", "e", "l", "r1", "r2", "x"]
        );
        assert_eq!(
            sort(&rows, &all, Some(LeftName), true),
            ["r2", "r1", "l", "e", "d", "x"]
        );
        rows[0].right.as_mut().unwrap().size = 5;
        assert_eq!(
            sort(&rows, &all, Some(RightSize), false),
            ["e", "d", "l", "r1", "x", "r2"]
        );
        assert_eq!(sort(&rows, &[2, 0], None, false), ["l", "e"]);
    }

    #[test]
    fn collate_numeric_and_case_rules() {
        assert_eq!(collate("file2", "file10"), Ordering::Less);
        assert_eq!(collate("a", "B"), Ordering::Less);
        assert_eq!(collate("a", "A"), Ordering::Less);
        assert_eq!(collate("resume", "résumé"), Ordering::Less);
        assert_eq!(collate("résumé", "resumf"), Ordering::Less);
        assert_eq!(collate("a b", "a_b"), Ordering::Less);
        assert_eq!(collate("a_b", "a1"), Ordering::Less);
        assert_eq!(collate("a1", "ab"), Ordering::Less);
        assert_eq!(collate("x", "x"), Ordering::Equal);
    }

    #[test]
    fn branch_entries_status() {
        let item = BranchItem {
            path: "/d/sub/a.txt".into(),
            rel: "sub/a.txt".into(),
            size: 3,
            mtime: 9,
            in_archive: false,
        };
        let e = branch_entries(std::slice::from_ref(&item));
        assert_eq!(
            e[0],
            BranchEntry {
                name: "sub/a.txt".into(),
                path: "/d/sub/a.txt".into(),
                is_dir: false,
                size: 3,
                mtime: 9,
                hidden: false,
                in_archive: false,
                mounted: true,
                mode: 0,
                is_symlink: false
            }
        );
        let list = |n: usize, truncated, unreadable| BranchList {
            items: vec![item.clone(); n],
            truncated,
            unreadable,
        };
        assert_eq!(branch_status(&list(2, false, 0)), "Branch view: 2 file(s)");
        assert_eq!(
            branch_status(&list(1, true, 2)),
            "Branch view: 1 file(s) · only the first 1 · 2 folder(s) could not be read"
        );
        // The backend's JSON.
        let j: BranchList = serde_json::from_value(json!({"items": [{"path": "/p", "rel": "r", "size": 1, "mtime": 2, "inArchive": true}], "truncated": false, "unreadable": 0})).unwrap();
        assert!(j.items[0].in_archive);
    }

    #[test]
    fn sync_show_kind_and_filter() {
        assert_eq!(
            sync_show_kind(&both("a", State::LeftNewer), Right),
            SyncShowKind::Right
        );
        assert_eq!(
            sync_show_kind(&ronly("a", State::RightOnly), DelRight),
            SyncShowKind::Right
        );
        assert_eq!(
            sync_show_kind(&both("a", State::RightNewer), Left),
            SyncShowKind::Left
        );
        assert_eq!(
            sync_show_kind(&lonly("a", State::LeftOnly), DelLeft),
            SyncShowKind::Left
        );
        assert_eq!(
            sync_show_kind(&both("a", State::Equal), NO),
            SyncShowKind::Equal
        );
        assert_eq!(
            sync_show_kind(&both("a", State::Differs), NO),
            SyncShowKind::Diff
        );
        assert_eq!(
            sync_show_kind(&both("a", State::LeftNewer), NO),
            SyncShowKind::Diff
        );
        let f = |right, left, diff, equal| SyncShowFilter {
            right,
            left,
            diff,
            equal,
        };
        assert_eq!(sync_show_filter(None), f(true, true, true, false));
        assert_eq!(
            sync_show_filter(Some(&json!({"showEqual": true}))),
            f(true, true, true, true)
        );
        assert_eq!(
            sync_show_filter(Some(&json!({"show": {"right": false, "equal": true}}))),
            f(false, true, true, true)
        );
    }
}
