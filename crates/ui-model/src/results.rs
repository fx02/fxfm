//! Search results: the "Feed to listbox" panel, the Find files window's rows, columns, sorting,
//! state and status text, and the `search_start` request (`ui/lib.mjs`: resultEntries,
//! resultOps, resultClick, searchWindowState, statusText, searchRequest, goTarget, …).
//!
//! Skipped: `resultGridTemplate` (a CSS grid string, webview only).

use std::cmp::Ordering;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::format::group_thousands;
use crate::location::{
    archive_of, home_display, is_search_location, last_component, parent_location, parse_remote,
};
use crate::volumes::{format_date, StaleVolume, VolStatus};

// ---------------------------------------------------------------- backend shapes

/// A search hit as the backend sends it (`search://batch` items; same fields as its `Item`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Item {
    pub path: String,
    /// Inside an archive: "pack.tar ▸ docs/a.txt".
    pub name: String,
    pub folder: String,
    pub mtime: i64,
    pub size: Option<u64>,
    pub is_dir: bool,
    pub in_archive: bool,
    /// On a mounted volume; missing counts as mounted (as in the JS).
    pub mounted: bool,
}

impl Default for Item {
    fn default() -> Self {
        Item {
            path: String::new(),
            name: String::new(),
            folder: String::new(),
            mtime: 0,
            size: None,
            is_dir: false,
            in_archive: false,
            mounted: true,
        }
    }
}

/// One `search://batch` payload.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Batch {
    pub id: u64,
    pub items: Vec<Item>,
    pub total: u64,
    pub done: bool,
}

/// State of the search index.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum IndexState {
    Off,
    #[default]
    NotAsked,
    Building,
    Ready,
}

/// The `search_status` answer (same fields and names as the backend's `Status`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchStatus {
    pub state: IndexState,
    pub entries: u64,
    pub volumes: Vec<VolStatus>,
    /// Folders macOS privacy protection blocked.
    pub denied: Vec<String>,
    /// Folders that cannot be read for other reasons.
    pub unreadable: Vec<String>,
    pub fda_needed: bool,
    pub exclude_defaults: Vec<String>,
}

/// The `search_start` request as the backend's `SearchReq` reads it. The text fields are only
/// present for a search by content.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchStart {
    pub query: String,
    pub under: Option<String>,
    pub archives: bool,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case_sensitive: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whole_words: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utf16: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regex: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_containing: Option<bool>,
}

// ---------------------------------------------------------------- results panel

/// A row of the results panel ("Feed to listbox"): a panel entry with its full path.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ResultEntry {
    /// The home-shortened full path: unique per path, so marks stay separate.
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub mtime: i64,
    pub hidden: bool,
    pub in_archive: bool,
    pub mounted: bool,
    pub mode: u32,
    pub is_symlink: bool,
}

/// Search `Item`s -> panel entries. `name` is the home-shortened full path.
pub fn result_entries(items: &[Item], home: &str) -> Vec<ResultEntry> {
    items
        .iter()
        .map(|it| ResultEntry {
            name: home_display(&it.path, home),
            path: it.path.clone(),
            is_dir: it.is_dir,
            size: it.size,
            mtime: it.mtime,
            hidden: false,
            in_archive: it.in_archive,
            mounted: it.mounted,
            mode: 0,
            is_symlink: false,
        })
        .collect()
}

/// An operation on result entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultOp {
    View,
    Edit,
    Copy,
    Move,
    Del,
    Drag,
}

/// Which operations the selected result entries allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResultOps {
    pub view: bool,
    pub edit: bool,
    pub copy: bool,
    pub mv: bool,
    pub del: bool,
    pub drag: bool,
}

impl ResultOps {
    /// Whether `op` is allowed.
    pub fn allows(&self, op: ResultOp) -> bool {
        match op {
            ResultOp::View => self.view,
            ResultOp::Edit => self.edit,
            ResultOp::Copy => self.copy,
            ResultOp::Move => self.mv,
            ResultOp::Del => self.del,
            ResultOp::Drag => self.drag,
        }
    }
}

/// Operations allowed on the selected result entries:
/// - any entry not mounted -> everything false;
/// - else any entry in an archive -> only `copy` (true), `view` (true only when exactly one entry)
///   and `drag` (true when every entry is in an archive: they go out as file promises);
/// - otherwise everything true.
pub fn result_ops(entries: &[ResultEntry]) -> ResultOps {
    if entries.iter().any(|e| !e.mounted) {
        return ResultOps {
            view: false,
            edit: false,
            copy: false,
            mv: false,
            del: false,
            drag: false,
        };
    }
    if entries.iter().any(|e| e.in_archive) {
        return ResultOps {
            view: entries.len() == 1,
            edit: false,
            copy: true,
            mv: false,
            del: false,
            drag: entries.iter().all(|e| e.in_archive),
        };
    }
    ResultOps {
        view: true,
        edit: true,
        copy: true,
        mv: true,
        del: true,
        drag: true,
    }
}

/// Keeps the entries whose path is in `exists` (after F6/F8).
pub fn drop_missing(entries: &[ResultEntry], exists: &HashSet<String>) -> Vec<ResultEntry> {
    entries
        .iter()
        .filter(|e| exists.contains(&e.path))
        .cloned()
        .collect()
}

/// Refused in a results panel ("Feed to listbox"): items inside archives.
pub const NOT_IN_ARCHIVES: &str = "Not available for items inside archives";
/// Refused: items on a volume that is not mounted.
pub const NOT_MOUNTED: &str = "Not available for items on a volume that is not mounted";
/// Refused: the operation does not apply to search results.
pub const NOT_IN_RESULTS: &str = "Not available in search results";
/// F5/F6 into a results panel.
pub const CHOOSE_FOLDER: &str = "Choose a folder in the other panel.";

/// Why `op` is refused for the selected result `entries`, or None when it is allowed (also for
/// no entries).
pub fn result_op_refusal(entries: &[ResultEntry], op: ResultOp) -> Option<&'static str> {
    if entries.is_empty() || result_ops(entries).allows(op) {
        return None;
    }
    Some(if entries.iter().any(|e| !e.mounted) {
        NOT_MOUNTED
    } else {
        NOT_IN_ARCHIVES
    })
}

/// Where Enter on a result goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultFolder {
    pub folder: Option<String>,
    pub name: String,
}

/// Enter / Ctrl+PgUp on a result: its folder (inside an archive: the inner folder) and its name.
pub fn result_folder(entry: &ResultEntry) -> ResultFolder {
    ResultFolder {
        folder: parent_location(&entry.path),
        name: last_component(&entry.path),
    }
}

/// Result paths a recheck asks `paths_exist` about: not those on an unmounted volume.
pub fn paths_to_check(entries: &[ResultEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.mounted)
        .map(|e| e.path.clone())
        .collect()
}

/// The entries left after a recheck: `existing` paths, plus those on an unmounted volume (never dropped).
pub fn keep_existing(entries: &[ResultEntry], existing: &[String]) -> Vec<ResultEntry> {
    let mut keep: HashSet<String> = existing.iter().cloned().collect();
    keep.extend(
        entries
            .iter()
            .filter(|e| !e.mounted)
            .map(|e| e.path.clone()),
    );
    drop_missing(entries, &keep)
}

/// The folder a results panel came from (`results.back`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ResultsBack {
    pub location: Option<String>,
    pub cursor_name: Option<String>,
}

/// What the session saves for a panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLocation {
    pub location: String,
    pub cursor_name: Option<String>,
}

/// What the session saves for a panel (None for an empty panel):
/// - a results panel saves the folder it came from (`back`);
/// - a server archive's temp copy saves the server folder, cursor on the archive.
///
/// `archives` maps a server archive's temp copy to its folder on the server.
pub fn session_location(
    location: &str,
    cursor_name: Option<&str>,
    back: Option<&ResultsBack>,
    archives: &crate::archives::RemoteArchives,
) -> Option<SessionLocation> {
    if is_search_location(location) {
        let back = back?;
        let loc = back.location.as_deref().filter(|l| !l.is_empty())?;
        return session_location(loc, back.cursor_name.as_deref(), None, archives);
    }
    if let Some(crate::archives::RemoteArchive { archive, parent }) =
        crate::archives::remote_archive_of(location, archives)
    {
        return Some(SessionLocation {
            location: parent.clone(),
            cursor_name: Some(last_component(&archive)),
        });
    }
    if location.is_empty() {
        return None;
    }
    Some(SessionLocation {
        location: location.to_string(),
        cursor_name: cursor_name.map(String::from),
    })
}

/// The folder panel `location` stands for: a results list stands for the folder it came from
/// (`back`, else `home`). Hotlist entries and the command line use it.
pub fn panel_folder(location: &str, back: Option<&ResultsBack>, home: &str) -> String {
    if !is_search_location(location) {
        return location.to_string();
    }
    match back
        .and_then(|b| b.location.as_deref())
        .filter(|l| !l.is_empty())
    {
        Some(l) => l.to_string(),
        None => home.to_string(),
    }
}

/// Sources of one copy/move job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceGroup {
    pub paths: Vec<String>,
    pub cwd: String,
}

/// F5/F6 sources split into the groups one copy/move job can take (the backend wants all items
/// from one archive, or none from an archive): the local items as one group, then one group per
/// archive, in order of first appearance. By name, like `archive_of`; an archive file itself is a
/// local item. Every group keeps `cwd`, so a relative target means the same folder for all.
pub fn group_sources(paths: &[String], cwd: &str) -> Vec<SourceGroup> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for p in paths {
        let plain = if p.len() > 1 {
            p.trim_end_matches('/')
        } else {
            p.as_str()
        };
        let key = match archive_of(plain) {
            Some(a) if a != plain => a,
            _ => String::new(),
        };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(p.clone()),
            None => groups.push((key, vec![p.clone()])),
        }
    }
    groups
        .into_iter()
        .map(|(_, paths)| SourceGroup {
            paths,
            cwd: cwd.to_string(),
        })
        .collect()
}

// ---------------------------------------------------------------- Find files rows and columns

/// `format_size` for a result row (a result may come without a size).
fn format_size(item: &Item) -> String {
    if item.is_dir {
        "<DIR>".to_string()
    } else {
        group_thousands(item.size.unwrap_or(0) as i64)
    }
}

/// Row of the search window: name, folder (home-shortened) and date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultRow {
    pub name: String,
    pub folder: String,
    pub size: String,
    pub date: String,
}

/// Row of the search window for `item`. `utc`: show the date in UTC instead of the system zone.
pub fn result_row(item: &Item, home: &str, utc: bool) -> ResultRow {
    ResultRow {
        name: item.name.clone(),
        folder: home_display(&item.folder, home),
        size: if item.size.is_none() && !item.is_dir {
            String::new()
        } else {
            format_size(item)
        },
        date: format_date(item.mtime, utc),
    }
}

/// A column of the Find files result list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultColumn {
    Name,
    Folder,
    Size,
    Date,
}

impl ResultColumn {
    /// The id the layout is saved under.
    pub fn id(self) -> &'static str {
        match self {
            ResultColumn::Name => "name",
            ResultColumn::Folder => "folder",
            ResultColumn::Size => "size",
            ResultColumn::Date => "date",
        }
    }

    /// The column header.
    pub fn label(self) -> &'static str {
        match self {
            ResultColumn::Name => "Name",
            ResultColumn::Folder => "Folder",
            ResultColumn::Size => "Size",
            ResultColumn::Date => "Date",
        }
    }

    /// Default width (px).
    pub fn default_width(self) -> u32 {
        match self {
            ResultColumn::Name => 250,
            ResultColumn::Folder => 280,
            ResultColumn::Size => 90,
            ResultColumn::Date => 140,
        }
    }
}

/// Columns of the Find files result list, in order.
pub const RESULT_COLUMNS: [ResultColumn; 4] = [
    ResultColumn::Name,
    ResultColumn::Folder,
    ResultColumn::Size,
    ResultColumn::Date,
];

/// Find files sorting: by a column, ascending or descending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResultSort {
    pub by: ResultColumn,
    pub desc: bool,
}

/// Find files sorting: a click on a column header sorts by it (A→Z, small→large, old→new), a
/// second click turns it round, a third goes back to the search's own order (best match first,
/// None).
pub fn next_result_sort(sort: Option<ResultSort>, by: ResultColumn) -> Option<ResultSort> {
    match sort {
        Some(s) if s.by == by => (!s.desc).then_some(ResultSort { by, desc: true }),
        _ => Some(ResultSort { by, desc: false }),
    }
}

/// Sort class of a character in `natural_cmp`: punctuation and spaces, digits, letters.
fn char_class(c: char) -> u8 {
    if c.is_ascii_digit() {
        1
    } else if c.is_alphanumeric() {
        2
    } else {
        0
    }
}

/// Approximates `Intl.Collator(undefined, {numeric: true, sensitivity: "base"})`: digit runs
/// compare by value, other characters case-insensitively (punctuation < digits < letters).
/// Accents are not folded.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_string()
                };
                let (ra, rb) = (run(&mut a), run(&mut b));
                let c = ra.len().cmp(&rb.len()).then_with(|| ra.cmp(&rb));
                if c != Ordering::Equal {
                    return c;
                }
            }
            (Some(x), Some(y)) => {
                a.next();
                b.next();
                let c = char_class(x)
                    .cmp(&char_class(y))
                    .then_with(|| x.to_lowercase().cmp(y.to_lowercase()));
                if c != Ordering::Equal {
                    return c;
                }
            }
        }
    }
}

/// `rows` sorted by `sort` (folders first, as in the panels); None keeps the given order.
pub fn sort_results(rows: &[Item], sort: Option<ResultSort>) -> Vec<Item> {
    let mut out = rows.to_vec();
    let Some(sort) = sort else { return out };
    let key = |a: &Item, b: &Item| match sort.by {
        ResultColumn::Name => natural_cmp(&a.name, &b.name),
        ResultColumn::Folder => natural_cmp(&a.folder, &b.folder),
        ResultColumn::Size => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
        ResultColumn::Date => a.mtime.cmp(&b.mtime),
    };
    let dir = |c: Ordering| if sort.desc { c.reverse() } else { c };
    // `sort_by` is stable: equal rows keep the search's order.
    out.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        dir(key(a, b)).then_with(|| dir(natural_cmp(&a.name, &b.name)))
    });
    out
}

/// Narrowest a result column can be dragged (px).
pub const RESULT_COLUMN_MIN: u32 = 40;

/// One column of a saved layout (as the settings store it; every field optional).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct SavedColumn {
    pub id: String,
    pub width: Option<f64>,
    pub hidden: bool,
}

/// A column of the result list's layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnLayout {
    pub column: ResultColumn,
    pub width: u32,
    pub hidden: bool,
}

/// The result list's column layout from a saved one (junk tolerated), in RESULT_COLUMNS order.
/// Name is never hidden. A column saved twice takes the last entry.
pub fn result_columns(saved: &[SavedColumn]) -> Vec<ColumnLayout> {
    RESULT_COLUMNS
        .iter()
        .map(|&column| {
            let c = saved.iter().rev().find(|c| c.id == column.id());
            let width = match c.and_then(|c| c.width).filter(|w| w.is_finite()) {
                // Math.round: halves go up.
                Some(w) => (w + 0.5)
                    .floor()
                    .max(RESULT_COLUMN_MIN as f64)
                    .min(u32::MAX as f64) as u32,
                None => column.default_width().max(RESULT_COLUMN_MIN),
            };
            ColumnLayout {
                column,
                width,
                hidden: column != ResultColumn::Name && c.is_some_and(|c| c.hidden),
            }
        })
        .collect()
}

/// `result_columns` for a saved layout as raw JSON: anything but an array of objects with a
/// string `id` is ignored; `width` must be a number and `hidden` exactly `true`.
pub fn result_columns_json(saved: &serde_json::Value) -> Vec<ColumnLayout> {
    let cols: Vec<SavedColumn> = saved
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(SavedColumn {
                id: c.get("id")?.as_str()?.to_string(),
                width: c.get("width").and_then(|w| w.as_f64()),
                hidden: c.get("hidden") == Some(&serde_json::Value::Bool(true)),
            })
        })
        .collect();
    result_columns(&cols)
}

/// Modifiers of a click on a result row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ClickMods {
    /// Cmd/Ctrl.
    pub toggle: bool,
    /// Shift.
    pub range: bool,
}

/// Marked paths and the range anchor after a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClickResult {
    pub marked: HashSet<String>,
    pub anchor: Option<usize>,
}

/// A click on result row `i` (Finder/TC listbox rules): plain selects only it; `toggle`
/// (Cmd/Ctrl) adds or removes it; `range` (Shift) selects from the anchor to it. `marked` holds
/// paths.
pub fn result_click(
    rows: &[Item],
    marked: &HashSet<String>,
    anchor: Option<usize>,
    i: usize,
    mods: ClickMods,
) -> ClickResult {
    let Some(path) = rows.get(i).map(|r| r.path.clone()) else {
        return ClickResult {
            marked: marked.clone(),
            anchor,
        };
    };
    if mods.range {
        let a = anchor.filter(|&a| a < rows.len()).unwrap_or(i);
        let (lo, hi) = if a <= i { (a, i) } else { (i, a) };
        let mut next = if mods.toggle {
            marked.clone()
        } else {
            HashSet::new()
        };
        next.extend(rows[lo..=hi].iter().map(|r| r.path.clone()));
        return ClickResult {
            marked: next,
            anchor: Some(a),
        };
    }
    if mods.toggle {
        let mut next = marked.clone();
        if !next.remove(&path) {
            next.insert(path);
        }
        return ClickResult {
            marked: next,
            anchor: Some(i),
        };
    }
    ClickResult {
        marked: HashSet::from([path]),
        anchor: Some(i),
    }
}

/// Feed to listbox: the selected rows (in list order) when more than one is selected, else all.
pub fn feed_items(rows: &[Item], marked: &HashSet<String>) -> Vec<Item> {
    if marked.len() < 2 {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|r| marked.contains(&r.path))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------- Find files window

/// Results shown by the Find files window (the backend's `limit`).
pub const SEARCH_LIMIT: usize = 1000;

/// Results of the Find files window: {rows, total, done, id, pending, fresh, early, floor}.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchWindow {
    pub rows: Vec<Item>,
    pub total: u64,
    pub done: bool,
    pub id: Option<u64>,
    pub pending: bool,
    pub fresh: bool,
    pub early: Vec<Batch>,
    pub floor: u64,
}

impl Default for SearchWindow {
    fn default() -> Self {
        SearchWindow {
            rows: Vec::new(),
            total: 0,
            done: true,
            id: None,
            pending: false,
            fresh: false,
            early: Vec::new(),
            floor: 0,
        }
    }
}

/// An event of the Find files window's results.
#[derive(Clone, Debug, PartialEq)]
pub enum SearchEvent {
    /// `search_start` was called; its id is not known yet. Batches with an id above `floor` are
    /// kept in `early` (the search thread may emit before the call returns).
    Start,
    /// The id came back; the kept batches of that id are applied.
    Started { id: u64 },
    /// The call failed; the rows go and nothing is awaited any more.
    Failed,
    /// Empty query; rows go and late batches of the old search are ignored.
    Clear,
    /// Drops one row (a result that no longer exists).
    Remove { path: String },
    /// A `search://batch` payload: ignored unless `id` is current. The first batch of a search
    /// replaces the rows; later ones (a walk) append.
    Batch(Batch),
}

/// Reducer of the Find files window's results (see [`SearchEvent`]). `prev` None: a new window.
pub fn search_window_state(prev: Option<SearchWindow>, event: SearchEvent) -> SearchWindow {
    let s = prev.unwrap_or_default();
    match event {
        SearchEvent::Start => SearchWindow {
            pending: true,
            early: Vec::new(),
            ..s
        },
        SearchEvent::Started { id } => {
            let early = s.early.clone();
            let mut next = SearchWindow {
                id: Some(id),
                floor: s.floor.max(id),
                pending: false,
                fresh: true,
                done: false,
                early: Vec::new(),
                ..s
            };
            for b in early {
                if b.id == id {
                    next = search_window_state(Some(next), SearchEvent::Batch(b));
                }
            }
            next
        }
        SearchEvent::Failed | SearchEvent::Clear => SearchWindow {
            rows: Vec::new(),
            total: 0,
            id: None,
            pending: false,
            fresh: false,
            done: true,
            early: Vec::new(),
            ..s
        },
        SearchEvent::Remove { path } => {
            let rows: Vec<Item> = s.rows.iter().filter(|r| r.path != path).cloned().collect();
            if rows.len() == s.rows.len() {
                s
            } else {
                SearchWindow {
                    rows,
                    total: s.total.saturating_sub(1),
                    ..s
                }
            }
        }
        SearchEvent::Batch(b) => {
            if s.pending {
                return if b.id > s.floor {
                    let mut early = s.early.clone();
                    early.push(b);
                    SearchWindow { early, ..s }
                } else {
                    s
                };
            }
            if s.id != Some(b.id) {
                return s;
            }
            let mut rows = if s.fresh { Vec::new() } else { s.rows.clone() };
            rows.extend(b.items);
            rows.truncate(SEARCH_LIMIT);
            SearchWindow {
                rows,
                total: b.total,
                done: b.done,
                fresh: false,
                ..s
            }
        }
    }
}

/// Input of [`status_text`].
#[derive(Clone, Debug, Default)]
pub struct StatusInput {
    /// None: no search, no count.
    pub total: Option<u64>,
    pub shown: Option<u64>,
    pub state: Option<IndexState>,
    pub walking: bool,
    pub entries: Option<u64>,
    pub stale: Option<StaleVolume>,
}

/// The Find files status line: "N found" (plus "· showing first 1,000" when `total` > `shown`),
/// then the index state: "searching folder…" while `walking`, "building index…", "volume <name>
/// last refreshed <date>" (`stale`, see `stale_volume`), "index: N files, up to date"
/// (`entries`) or "index not built"; nothing when the index is off (the window shows that note).
pub fn status_text(i: &StatusInput) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(total) = i.total {
        let mut found = format!("{} found", group_thousands(total as i64));
        if let Some(shown) = i.shown.filter(|&s| total > s) {
            found += &format!(" · showing first {}", group_thousands(shown as i64));
        }
        parts.push(found);
    }
    if i.walking {
        parts.push("searching folder…".to_string());
    } else {
        match (i.state, &i.stale) {
            (Some(IndexState::Building), _) => parts.push("building index…".to_string()),
            (Some(IndexState::Ready), Some(st)) => {
                parts.push(format!("volume {} last refreshed {}", st.name, st.date))
            }
            (Some(IndexState::Ready), None) => parts.push(format!(
                "index: {} files, up to date",
                group_thousands(i.entries.unwrap_or(0) as i64)
            )),
            (Some(IndexState::NotAsked), _) => parts.push("index not built".to_string()),
            _ => {}
        }
    }
    parts.join(" · ")
}

const SEARCH_OFF_NOTE: &str = "Index is off (Options → Search)";

/// Which "In" choices the window offers, and its note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchScopes {
    pub everywhere: bool,
    pub note: Option<&'static str>,
}

/// Which "In" choices the window offers for the index state, and the note it shows. Everywhere
/// needs a complete startup-disk index ("ready"); while it builds, Current folder walks.
pub fn search_scopes(state: IndexState) -> SearchScopes {
    SearchScopes {
        everywhere: state == IndexState::Ready,
        note: (state == IndexState::Off).then_some(SEARCH_OFF_NOTE),
    }
}

/// What the index button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexAction {
    Build,
    Rebuild,
}

/// The index button at the bottom of the Find files window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexButton {
    pub label: &'static str,
    pub action: Option<IndexAction>,
    pub disabled: bool,
}

/// The index button for an index state: "Build index" before the index exists or while it is
/// off, "Rebuild index" when it is ready, disabled while it is being built.
pub fn index_button(state: IndexState) -> IndexButton {
    match state {
        IndexState::Ready => IndexButton {
            label: "Rebuild index",
            action: Some(IndexAction::Rebuild),
            disabled: false,
        },
        IndexState::Building => IndexButton {
            label: "Building index…",
            action: None,
            disabled: true,
        },
        _ => IndexButton {
            label: "Build index",
            action: Some(IndexAction::Build),
            disabled: false,
        },
    }
}

/// The folder "Current folder" searches for a panel location, or None (servers, the results list).
pub fn search_under(location: &str) -> Option<String> {
    if location.is_empty() || is_search_location(location) || parse_remote(location).is_some() {
        return None;
    }
    Some(location.to_string())
}

/// The "In" choice of the Find files window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    Everywhere,
    Folder,
}

/// Input of [`search_request`].
#[derive(Clone, Debug)]
pub struct SearchRequestInput {
    pub query: String,
    pub scope: SearchScope,
    pub location: Option<String>,
    pub archives: bool,
    pub text: String,
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub utf16: bool,
    pub regex: bool,
    pub not_containing: bool,
}

impl Default for SearchRequestInput {
    fn default() -> Self {
        SearchRequestInput {
            query: String::new(),
            scope: SearchScope::Everywhere,
            location: None,
            archives: false,
            text: String::new(),
            case_sensitive: false,
            whole_words: false,
            utf16: false,
            regex: false,
            not_containing: false,
        }
    }
}

/// The `search_start` request, or None for an empty query (the window clears its rows then).
pub fn search_request(i: &SearchRequestInput) -> Option<SearchStart> {
    let q = i.query.trim().to_string();
    // Containing text always searches the current folder (None when there is none: the backend
    // says so); an empty name then means every file. TC's Find text options go with it.
    if !i.text.is_empty() {
        return Some(SearchStart {
            query: q,
            under: i.location.clone(),
            archives: false,
            limit: SEARCH_LIMIT as u32,
            text: Some(i.text.clone()),
            case_sensitive: Some(i.case_sensitive),
            whole_words: Some(i.whole_words),
            utf16: Some(i.utf16),
            regex: Some(i.regex),
            not_containing: Some(i.not_containing),
        });
    }
    if q.is_empty() {
        return None;
    }
    Some(SearchStart {
        query: q,
        under: if i.scope == SearchScope::Folder {
            i.location.clone()
        } else {
            None
        },
        archives: i.archives,
        limit: SEARCH_LIMIT as u32,
        ..Default::default()
    })
}

/// The name of a search's results list: the name query, or the text it looked for.
pub fn search_label(query: &str, text: &str, not_containing: bool) -> String {
    let q = query.trim();
    if text.is_empty() {
        return q.to_string();
    }
    let what = format!(
        "{} \"{}\"",
        if not_containing {
            "not containing"
        } else {
            "containing"
        },
        text
    );
    if q.is_empty() {
        what
    } else {
        format!("{q} {what}")
    }
}

/// Where Enter on a result goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoTarget {
    pub folder: String,
    pub name: String,
}

/// Where Enter on a result goes: its folder (inside an archive: the inner parent) and the cursor name.
pub fn go_target(item: &Item) -> GoTarget {
    let start = item.path.rfind('/').map_or(0, |i| i + 1);
    GoTarget {
        folder: item.folder.clone(),
        name: item.path[start..].to_string(),
    }
}

/// Keys that move the selection in the results list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveKey {
    Up,
    Down,
    PageUp,
    PageDown,
}

/// The selected row after Up/Down/PgUp/PgDn (`page` rows per page); -1 when there are no rows.
pub fn move_index(sel: i64, key: MoveKey, count: usize, page: usize) -> i64 {
    if count == 0 {
        return -1;
    }
    let page = page.max(1) as i64;
    let step = match key {
        MoveKey::Up => -1,
        MoveKey::Down => 1,
        MoveKey::PageUp => -page,
        MoveKey::PageDown => page,
    };
    (sel + step).max(0).min(count as i64 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::SEARCH_LOCATION;

    fn item(path: &str) -> Item {
        let i = path.rfind('/').unwrap();
        Item {
            path: path.into(),
            name: path[i + 1..].into(),
            folder: if i == 0 { "/".into() } else { path[..i].into() },
            mtime: 0,
            size: Some(1),
            is_dir: false,
            in_archive: false,
            mounted: true,
        }
    }

    fn entry(path: &str, in_archive: bool, mounted: bool) -> ResultEntry {
        ResultEntry {
            path: path.into(),
            in_archive,
            mounted,
            ..Default::default()
        }
    }

    fn paths(rows: &[Item]) -> Vec<&str> {
        rows.iter().map(|r| r.path.as_str()).collect()
    }

    fn batch(id: u64, items: Vec<Item>, total: u64, done: bool) -> SearchEvent {
        SearchEvent::Batch(Batch {
            id,
            items,
            total,
            done,
        })
    }

    fn started(id: u64, prev: Option<SearchWindow>) -> SearchWindow {
        let prev = prev.unwrap_or_else(|| search_window_state(None, SearchEvent::Clear));
        search_window_state(
            Some(search_window_state(Some(prev), SearchEvent::Start)),
            SearchEvent::Started { id },
        )
    }

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn sorted(s: &HashSet<String>) -> Vec<&str> {
        let mut v: Vec<&str> = s.iter().map(String::as_str).collect();
        v.sort();
        v
    }

    #[test]
    fn equal_names_stay_separate_rows() {
        let e = result_entries(
            &[item("/Users/x/a/notes.txt"), item("/Users/x/b/notes.txt")],
            "/Users/x",
        );
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["~/a/notes.txt", "~/b/notes.txt"]);
    }

    #[test]
    fn result_entries_maps_item_fields() {
        let it = Item {
            path: "/p/a.tar/i.txt".into(),
            size: Some(5),
            mtime: 7,
            in_archive: true,
            mounted: true,
            ..Default::default()
        };
        assert_eq!(
            result_entries(&[it], "/h"),
            [ResultEntry {
                name: "/p/a.tar/i.txt".into(),
                path: "/p/a.tar/i.txt".into(),
                is_dir: false,
                size: Some(5),
                mtime: 7,
                hidden: false,
                in_archive: true,
                mounted: true,
                mode: 0,
                is_symlink: false,
            }]
        );
    }

    #[test]
    fn archive_entries_allow_view_copy_and_drag_only() {
        let arc = || entry("/p.zip/a", true, true);
        let plain = || entry("/a", false, true);
        let o = result_ops(&[arc()]);
        assert_eq!(
            o,
            ResultOps {
                view: true,
                edit: false,
                copy: true,
                mv: false,
                del: false,
                drag: true
            }
        );
        assert!(!result_ops(&[arc(), plain()]).view);
        assert!(!result_ops(&[arc(), plain()]).drag);
    }

    #[test]
    fn unmounted_entries_allow_nothing() {
        assert!(!result_ops(&[entry("/a", false, false)]).copy);
        assert!(!result_ops(&[entry("/a", true, false)]).view);
    }

    #[test]
    fn normal_entries_allow_everything() {
        let all = ResultOps {
            view: true,
            edit: true,
            copy: true,
            mv: true,
            del: true,
            drag: true,
        };
        assert_eq!(
            result_ops(&[entry("/a", false, true), entry("/b", false, true)]),
            all
        );
    }

    #[test]
    fn drop_missing_keeps_existing_paths() {
        let e = [entry("/a", false, true), entry("/b", false, true)];
        let kept = drop_missing(&e, &set(&["/b"]));
        assert_eq!(
            kept.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            ["/b"]
        );
    }

    #[test]
    fn result_row_formats_name_folder_size_date() {
        let it = Item {
            name: "a.txt".into(),
            folder: "/Users/x/D".into(),
            mtime: 0,
            size: Some(1234),
            ..Default::default()
        };
        assert_eq!(
            result_row(&it, "/Users/x", true),
            ResultRow {
                name: "a.txt".into(),
                folder: "~/D".into(),
                size: "1,234".into(),
                date: "01.01.1970 00:00".into()
            }
        );
        let d = Item {
            name: "D".into(),
            folder: "/".into(),
            is_dir: true,
            ..Default::default()
        };
        assert_eq!(result_row(&d, "/Users/x", true).size, "<DIR>");
        let x = Item {
            name: "x".into(),
            folder: "/".into(),
            size: None,
            ..Default::default()
        };
        assert_eq!(result_row(&x, "/Users/x", true).size, "");
        assert_eq!(
            result_row(&it, "/Users/x", false).date,
            format_date(0, false)
        );
    }

    #[test]
    fn result_columns_defaults_saved_widths_and_hidden_columns() {
        let d = result_columns(&[]);
        assert_eq!(
            d.iter().map(|c| c.column.id()).collect::<Vec<_>>(),
            ["name", "folder", "size", "date"]
        );
        assert!(d.iter().all(|c| !c.hidden));
        let saved = |id: &str, width: Option<f64>, hidden: bool| SavedColumn {
            id: id.into(),
            width,
            hidden,
        };
        let s = result_columns(&[
            saved("name", Some(5.0), true),
            saved("size", None, true),
            saved("date", Some(99.6), false),
            saved("x", None, false),
        ]);
        assert_eq!(s[0].width, RESULT_COLUMN_MIN);
        assert!(!s[0].hidden);
        assert!(s[2].hidden);
        assert_eq!(s[3].width, 100);
        // The grid the webview built: visible columns' widths.
        let widths: Vec<u32> = s.iter().filter(|c| !c.hidden).map(|c| c.width).collect();
        assert_eq!(widths, [RESULT_COLUMN_MIN, 280, 100]);
        // Junk in the saved JSON is tolerated.
        let j = serde_json::json!([{"id":"name","width":5,"hidden":true},{"id":"size","hidden":true},{"id":"date","width":99.6},null,{"id":"x"}]);
        assert_eq!(result_columns_json(&j), s);
        assert_eq!(result_columns_json(&serde_json::Value::Null), d);
    }

    #[test]
    fn result_clicks_plain_toggle_range() {
        let rows: Vec<Item> = ["a", "b", "c", "d"]
            .iter()
            .map(|p| Item {
                path: p.to_string(),
                ..Default::default()
            })
            .collect();
        let tog = ClickMods {
            toggle: true,
            range: false,
        };
        let rng = ClickMods {
            toggle: false,
            range: true,
        };
        let mut r = result_click(&rows, &HashSet::new(), None, 1, ClickMods::default());
        assert_eq!(sorted(&r.marked), ["b"]);
        r = result_click(&rows, &r.marked, r.anchor, 3, tog);
        assert_eq!(sorted(&r.marked), ["b", "d"]);
        r = result_click(&rows, &r.marked, r.anchor, 1, tog);
        assert_eq!(sorted(&r.marked), ["d"]);
        // The last toggled row (b) is the anchor of a Shift range.
        r = result_click(&rows, &r.marked, r.anchor, 3, rng);
        assert_eq!(sorted(&r.marked), ["b", "c", "d"]);
        assert_eq!(r.anchor, Some(1));
        r = result_click(
            &rows,
            &set(&["a"]),
            Some(0),
            2,
            ClickMods {
                range: true,
                toggle: true,
            },
        );
        assert_eq!(sorted(&r.marked), ["a", "b", "c"]);
        assert_eq!(paths(&feed_items(&rows, &set(&["d", "b"]))), ["b", "d"]);
        assert_eq!(feed_items(&rows, &set(&["b"])).len(), 4);
        assert_eq!(feed_items(&rows, &HashSet::new()).len(), 4);
    }

    #[test]
    fn next_result_sort_cycles() {
        let n = next_result_sort(None, ResultColumn::Size);
        assert_eq!(
            n,
            Some(ResultSort {
                by: ResultColumn::Size,
                desc: false
            })
        );
        let n = next_result_sort(n, ResultColumn::Size);
        assert_eq!(
            n,
            Some(ResultSort {
                by: ResultColumn::Size,
                desc: true
            })
        );
        assert_eq!(next_result_sort(n, ResultColumn::Size), None);
        assert_eq!(
            next_result_sort(n, ResultColumn::Name),
            Some(ResultSort {
                by: ResultColumn::Name,
                desc: false
            })
        );
    }

    #[test]
    fn sort_results_folders_first_numeric_names() {
        let mk = |name: &str, size: u64, is_dir: bool| Item {
            path: format!("/{name}"),
            name: name.into(),
            size: Some(size),
            is_dir,
            ..Default::default()
        };
        let rows = [
            mk("f10", 5, false),
            mk("F2", 9, false),
            mk("d", 0, true),
            mk("a", 5, false),
        ];
        let by = |by, desc| sort_results(&rows, Some(ResultSort { by, desc }));
        assert_eq!(
            paths(&by(ResultColumn::Name, false)),
            ["/d", "/a", "/F2", "/f10"]
        );
        assert_eq!(
            paths(&by(ResultColumn::Name, true)),
            ["/d", "/f10", "/F2", "/a"]
        );
        assert_eq!(
            paths(&by(ResultColumn::Size, false)),
            ["/d", "/a", "/f10", "/F2"]
        );
        assert_eq!(
            paths(&sort_results(&rows, None)),
            ["/f10", "/F2", "/d", "/a"]
        );
    }

    // ------------------------------------------------------------ Find files window

    #[test]
    fn batch_of_old_id_ignored() {
        let s = SearchWindow {
            rows: vec![item("/a")],
            total: 1,
            done: false,
            id: Some(2),
            ..Default::default()
        };
        assert_eq!(
            search_window_state(Some(s.clone()), batch(1, vec![item("/b")], 1, true)),
            s
        );
    }

    #[test]
    fn walk_batches_append() {
        let mut s = started(2, None);
        s = search_window_state(Some(s), batch(2, vec![item("/a")], 1, false));
        s = search_window_state(Some(s), batch(2, vec![item("/b")], 2, false));
        s = search_window_state(Some(s), batch(2, vec![], 2, true));
        assert_eq!(paths(&s.rows), ["/a", "/b"]);
        assert_eq!(s.total, 2);
        assert!(s.done);
    }

    #[test]
    fn index_batch_replaces() {
        let mut s = started(1, None);
        s = search_window_state(Some(s), batch(1, vec![item("/old")], 1, true));
        s = started(2, Some(s));
        assert_eq!(
            paths(&s.rows),
            ["/old"],
            "old rows stay until the first batch"
        );
        s = search_window_state(Some(s), batch(2, vec![item("/new")], 1, true));
        assert_eq!(paths(&s.rows), ["/new"]);
        assert!(s.done);
    }

    #[test]
    fn batches_that_arrive_before_search_start_returns_are_kept() {
        let mut s = search_window_state(
            Some(search_window_state(None, SearchEvent::Clear)),
            SearchEvent::Start,
        );
        s = search_window_state(Some(s), batch(5, vec![item("/early")], 1, true));
        assert!(s.rows.is_empty());
        s = search_window_state(Some(s), SearchEvent::Started { id: 5 });
        assert_eq!(paths(&s.rows), ["/early"]);
        assert!(s.done);
    }

    #[test]
    fn early_batches_of_a_superseded_start_are_dropped() {
        let mut s = search_window_state(
            Some(search_window_state(None, SearchEvent::Clear)),
            SearchEvent::Start,
        );
        s = search_window_state(Some(s), batch(5, vec![item("/stale")], 1, true));
        s = search_window_state(Some(s), SearchEvent::Started { id: 6 });
        s = search_window_state(Some(s), batch(6, vec![item("/x")], 1, true));
        assert_eq!(paths(&s.rows), ["/x"]);
    }

    #[test]
    fn clear_empties_rows_and_ignores_the_old_searchs_batches() {
        let mut s =
            search_window_state(Some(started(3, None)), batch(3, vec![item("/a")], 1, false));
        s = search_window_state(Some(s), SearchEvent::Clear);
        assert!(s.rows.is_empty());
        assert_eq!(
            search_window_state(Some(s.clone()), batch(3, vec![item("/b")], 2, false)),
            s
        );
    }

    #[test]
    fn failed_start_stops_waiting() {
        let mut s = search_window_state(
            Some(started(1, None)),
            batch(1, vec![item("/old")], 1, true),
        );
        s = search_window_state(Some(s), SearchEvent::Start);
        s = search_window_state(Some(s), SearchEvent::Failed);
        assert!(!s.pending);
        assert!(s.rows.is_empty());
        assert!(s.done);
        assert_eq!(
            search_window_state(Some(s.clone()), batch(9, vec![item("/b")], 1, true)),
            s
        );
    }

    #[test]
    fn remove_drops_one_row_and_lowers_the_total() {
        let mut s = search_window_state(
            Some(started(1, None)),
            batch(1, vec![item("/a"), item("/b")], 2, true),
        );
        s = search_window_state(Some(s), SearchEvent::Remove { path: "/a".into() });
        assert_eq!(paths(&s.rows), ["/b"]);
        assert_eq!(s.total, 1);
    }

    #[test]
    fn rows_are_capped_at_the_display_limit() {
        let many: Vec<Item> = (0..1200).map(|i| item(&format!("/f{i}"))).collect();
        let s = search_window_state(Some(started(1, None)), batch(1, many, 1200, true));
        assert_eq!(s.rows.len(), SEARCH_LIMIT);
        assert_eq!(SEARCH_LIMIT, 1000);
    }

    #[test]
    fn cap_note() {
        let i = StatusInput {
            total: Some(1500),
            shown: Some(1000),
            ..Default::default()
        };
        assert_eq!(status_text(&i), "1,500 found · showing first 1,000");
    }

    #[test]
    fn status_text_index_states() {
        use IndexState::*;
        let st = |total, shown, state, walking, entries, stale| {
            status_text(&StatusInput {
                total,
                shown,
                state,
                walking,
                entries,
                stale,
            })
        };
        assert_eq!(
            st(Some(3), Some(3), Some(Ready), false, Some(1842310), None),
            "3 found · index: 1,842,310 files, up to date"
        );
        assert_eq!(
            st(Some(0), Some(0), Some(Building), false, None, None),
            "0 found · building index…"
        );
        assert_eq!(
            st(Some(2), Some(2), Some(Ready), true, None, None),
            "2 found · searching folder…"
        );
        let stale = StaleVolume {
            name: "Data".into(),
            date: "01.11.2026 10:00".into(),
        };
        assert_eq!(
            st(Some(1), Some(1), Some(Ready), false, Some(5), Some(stale)),
            "1 found · volume Data last refreshed 01.11.2026 10:00"
        );
        assert_eq!(
            st(None, None, Some(Ready), false, Some(10), None),
            "index: 10 files, up to date"
        );
        assert_eq!(
            st(None, None, Some(Off), false, None, None),
            "",
            "the window shows the off note itself"
        );
        assert_eq!(
            st(None, None, Some(NotAsked), false, None, None),
            "index not built"
        );
        assert_eq!(st(None, None, None, false, None, None), "");
    }

    #[test]
    fn search_scopes_follow_the_index_state() {
        let s = |everywhere, note| SearchScopes { everywhere, note };
        assert_eq!(search_scopes(IndexState::Ready), s(true, None));
        assert_eq!(search_scopes(IndexState::Building), s(false, None));
        assert_eq!(
            search_scopes(IndexState::Off),
            s(false, Some("Index is off (Options → Search)"))
        );
        assert_eq!(search_scopes(IndexState::NotAsked), s(false, None));
    }

    #[test]
    fn index_button_per_state() {
        assert_eq!(index_button(IndexState::Ready).label, "Rebuild index");
        assert_eq!(
            index_button(IndexState::Building),
            IndexButton {
                label: "Building index…",
                action: None,
                disabled: true
            }
        );
        assert_eq!(
            index_button(IndexState::Off).action,
            Some(IndexAction::Build)
        );
    }

    #[test]
    fn search_request_shapes() {
        let req =
            |query: &str, scope, location: Option<&str>, archives, text: &str| SearchRequestInput {
                query: query.into(),
                scope,
                location: location.map(String::from),
                archives,
                text: text.into(),
                ..Default::default()
            };
        use SearchScope::*;
        assert_eq!(
            search_request(&req("   ", Everywhere, Some("/x"), false, "")),
            None
        );
        assert_eq!(
            search_request(&req(" scope work ", Everywhere, Some("/x"), true, "")),
            Some(SearchStart {
                query: "scope work".into(),
                under: None,
                archives: true,
                limit: 1000,
                ..Default::default()
            })
        );
        assert_eq!(
            search_request(&req("a", Folder, Some("/x/y"), false, "")),
            Some(SearchStart {
                query: "a".into(),
                under: Some("/x/y".into()),
                archives: false,
                limit: 1000,
                ..Default::default()
            })
        );
        // Containing text: the current folder even with Everywhere, a name is optional, no archives.
        let mut c = req(" ", Everywhere, Some("/x"), true, "TODO");
        c.case_sensitive = true;
        assert_eq!(
            search_request(&c),
            Some(SearchStart {
                query: "".into(),
                under: Some("/x".into()),
                archives: false,
                limit: 1000,
                text: Some("TODO".into()),
                case_sensitive: Some(true),
                whole_words: Some(false),
                utf16: Some(false),
                regex: Some(false),
                not_containing: Some(false),
            })
        );
        let mut o = req("", Folder, Some("/x"), false, "a");
        (o.whole_words, o.utf16, o.regex, o.not_containing) = (true, true, true, true);
        let o = search_request(&o).unwrap();
        assert_eq!(
            (o.whole_words, o.utf16, o.regex, o.not_containing),
            (Some(true), Some(true), Some(true), Some(true))
        );
        assert_eq!(
            search_request(&req("*.md", Folder, None, false, "x"))
                .unwrap()
                .under,
            None
        );
        // The wire shape: text fields only for a search by content.
        let plain =
            serde_json::to_value(search_request(&req("a", Folder, Some("/x"), false, "")).unwrap())
                .unwrap();
        assert_eq!(
            plain,
            serde_json::json!({"query":"a","under":"/x","archives":false,"limit":1000})
        );
    }

    #[test]
    fn search_label_names_the_results() {
        assert_eq!(
            search_label("*.md", "TODO", true),
            "*.md not containing \"TODO\""
        );
        assert_eq!(search_label(" notes ", "", false), "notes");
        assert_eq!(search_label("", "TODO", false), "containing \"TODO\"");
        assert_eq!(
            search_label("*.md", "TODO", false),
            "*.md containing \"TODO\""
        );
    }

    #[test]
    fn search_under_servers_and_the_results_list_cannot_be_searched() {
        assert_eq!(search_under("/Users/x").as_deref(), Some("/Users/x"));
        assert_eq!(search_under("sftp://web/var"), None);
        assert_eq!(search_under(SEARCH_LOCATION), None);
        assert_eq!(search_under(""), None);
    }

    #[test]
    fn go_target_folder_and_cursor_name_of_a_result() {
        assert_eq!(
            go_target(&item("/x/a.txt")),
            GoTarget {
                folder: "/x".into(),
                name: "a.txt".into()
            }
        );
        let arc = Item {
            path: "/x/pack.tar/docs/a.txt".into(),
            name: "pack.tar ▸ docs/a.txt".into(),
            folder: "/x/pack.tar/docs".into(),
            in_archive: true,
            ..Default::default()
        };
        assert_eq!(
            go_target(&arc),
            GoTarget {
                folder: "/x/pack.tar/docs".into(),
                name: "a.txt".into()
            }
        );
    }

    #[test]
    fn move_index_for_up_down_pgup_pgdn() {
        use MoveKey::*;
        assert_eq!(move_index(0, Down, 5, 3), 1);
        assert_eq!(move_index(4, Down, 5, 3), 4);
        assert_eq!(move_index(0, Up, 5, 3), 0);
        assert_eq!(move_index(1, PageDown, 5, 3), 4);
        assert_eq!(move_index(4, PageUp, 5, 3), 1);
        assert_eq!(move_index(0, PageUp, 5, 3), 0);
        assert_eq!(move_index(0, Down, 0, 3), -1);
        assert_eq!(move_index(-1, Down, 3, 3), 0);
    }

    // ------------------------------------------------------------ Feed to listbox

    #[test]
    fn search_location_is_not_remote() {
        assert!(parse_remote(SEARCH_LOCATION).is_none());
        assert!(is_search_location(SEARCH_LOCATION));
        assert!(!is_search_location("/d"));
    }

    #[test]
    fn session_location_a_results_panel_saves_the_folder_it_came_from() {
        let none = crate::archives::RemoteArchives::new();
        let back = ResultsBack {
            location: Some("/Users/x/Docs".into()),
            cursor_name: Some("a.txt".into()),
        };
        let sl = |l: &str, c: &str| {
            Some(SessionLocation {
                location: l.into(),
                cursor_name: Some(c.into()),
            })
        };
        assert_eq!(
            session_location(SEARCH_LOCATION, Some("~/b/c.txt"), Some(&back), &none),
            sl("/Users/x/Docs", "a.txt")
        );
        assert_eq!(session_location(SEARCH_LOCATION, None, None, &none), None);
        assert_eq!(
            session_location("/a", Some("b"), None, &none),
            sl("/a", "b")
        );
        assert_eq!(session_location("", None, None, &none), None);
        // A server archive's temp copy saves the server folder (also as the results' way back).
        let arcs = crate::archives::RemoteArchives::from([(
            "/tmp/fxfm/1/p.zip".to_string(),
            "sftp://m/www".to_string(),
        )]);
        assert_eq!(
            session_location("/tmp/fxfm/1/p.zip/d", Some("x"), None, &arcs),
            sl("sftp://m/www", "p.zip")
        );
        let back = ResultsBack {
            location: Some("/tmp/fxfm/1/p.zip".into()),
            cursor_name: Some("x".into()),
        };
        assert_eq!(
            session_location(SEARCH_LOCATION, None, Some(&back), &arcs),
            sl("sftp://m/www", "p.zip")
        );
    }

    #[test]
    fn result_folder_the_items_folder_and_name() {
        let rf = |p: &str| result_folder(&entry(p, false, true));
        let want = |f: &str, n: &str| ResultFolder {
            folder: Some(f.into()),
            name: n.into(),
        };
        assert_eq!(rf("/Users/x/a/notes.txt"), want("/Users/x/a", "notes.txt"));
        assert_eq!(rf("/Users/x/a"), want("/Users/x", "a"));
        assert_eq!(
            rf("/x/pack.tar/docs/a.txt"),
            want("/x/pack.tar/docs", "a.txt")
        );
        assert_eq!(rf("/x/pack.zip/a.txt"), want("/x/pack.zip", "a.txt"));
        assert_eq!(rf("/a.txt"), want("/", "a.txt"));
    }

    #[test]
    fn result_op_refusal_archive_entries_and_unmounted_volumes() {
        let plain = entry("/a", false, true);
        let arc = entry("/p.zip/b", true, true);
        let gone = entry("/Volumes/N/c", false, false);
        assert_eq!(
            result_op_refusal(std::slice::from_ref(&plain), ResultOp::Move),
            None
        );
        assert_eq!(result_op_refusal(&[], ResultOp::Del), None);
        assert_eq!(
            result_op_refusal(&[plain, arc.clone()], ResultOp::Move),
            Some("Not available for items inside archives")
        );
        assert_eq!(
            result_op_refusal(std::slice::from_ref(&arc), ResultOp::Edit),
            Some("Not available for items inside archives")
        );
        assert_eq!(
            result_op_refusal(std::slice::from_ref(&arc), ResultOp::Copy),
            None
        );
        assert_eq!(
            result_op_refusal(std::slice::from_ref(&arc), ResultOp::View),
            None
        );
        assert_eq!(
            result_op_refusal(std::slice::from_ref(&gone), ResultOp::View),
            Some("Not available for items on a volume that is not mounted")
        );
        assert_eq!(
            result_op_refusal(&[arc, gone], ResultOp::Copy),
            Some("Not available for items on a volume that is not mounted")
        );
    }

    #[test]
    fn results_recheck_unmounted_entries_are_never_checked_nor_dropped() {
        let entries = [
            entry("/a", false, true),
            entry("/b", false, true),
            entry("/Volumes/N/c", false, false),
        ];
        assert_eq!(paths_to_check(&entries), ["/a", "/b"]);
        let kept = keep_existing(&entries, &["/b".to_string()]);
        assert_eq!(
            kept.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            ["/b", "/Volumes/N/c"]
        );
    }

    #[test]
    fn group_sources_local_items_in_one_group_each_archives_entries_in_their_own() {
        let v = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let g = |p: &[&str], cwd: &str| SourceGroup {
            paths: v(p),
            cwd: cwd.into(),
        };
        assert_eq!(
            group_sources(
                &v(&[
                    "/a/x.txt",
                    "/p/one.zip/d/i.txt",
                    "/b/y.txt",
                    "/q/two.tar/j.txt",
                    "/p/one.zip/k.txt",
                    "/c/three.zip"
                ]),
                "/a"
            ),
            [
                g(&["/a/x.txt", "/b/y.txt", "/c/three.zip"], "/a"),
                g(&["/p/one.zip/d/i.txt", "/p/one.zip/k.txt"], "/a"),
                g(&["/q/two.tar/j.txt"], "/a"),
            ]
        );
        // A normal panel's sources share a folder: always one group, unchanged.
        assert_eq!(
            group_sources(&v(&["/p/one.zip/d/a", "/p/one.zip/d/b"]), "/p/one.zip/d"),
            [g(&["/p/one.zip/d/a", "/p/one.zip/d/b"], "/p/one.zip/d")]
        );
        assert_eq!(
            group_sources(&v(&["sftp://m/a", "sftp://m/b"]), "sftp://m/"),
            [g(&["sftp://m/a", "sftp://m/b"], "sftp://m/")]
        );
        assert!(group_sources(&[], "/a").is_empty());
    }

    #[test]
    fn panel_folder_a_results_list_uses_the_folder_it_came_from() {
        let back = ResultsBack {
            location: Some("/Users/x/Docs".into()),
            cursor_name: None,
        };
        assert_eq!(
            panel_folder(SEARCH_LOCATION, Some(&back), "/Users/x"),
            "/Users/x/Docs"
        );
        assert_eq!(panel_folder(SEARCH_LOCATION, None, "/Users/x"), "/Users/x");
        assert_eq!(panel_folder("/tmp/a", Some(&back), "/Users/x"), "/tmp/a");
    }
}
