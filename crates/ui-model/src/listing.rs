//! Ported from `ui/lib.mjs`: how a panel row looks (date, size, mode, name, icon,
//! colors), TC file masks, visible row ranges and cursor jumps, the selection summary and the
//! navigation step.

use crate::format::{format_k, group_thousands};
use crate::location::trim_slash;
use crate::text::nfc;
use fxfm_core::config::{Colors, TypeRule};
use fxfm_core::listing::{Entry, ListError};
use std::collections::{HashMap, HashSet};

/// A row of a panel list: a listing entry, the "[..]" row, or a search result (which carries
/// its real full path; its `name` is the shown path).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelEntry {
    pub entry: Entry,
    /// The "[..]" row.
    pub up: bool,
    /// The real full path of a search result.
    pub path: Option<String>,
}

impl PanelEntry {
    /// The "[..]" row.
    pub fn up_row() -> Self {
        PanelEntry {
            entry: Entry {
                name: "..".into(),
                is_dir: true,
                is_symlink: false,
                size: 0,
                mtime: 0,
                mode: 0,
                hidden: false,
            },
            up: true,
            path: None,
        }
    }

    /// A plain file or folder of a listing.
    pub fn new(entry: Entry) -> Self {
        PanelEntry {
            entry,
            up: false,
            path: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.entry.name
    }
}

impl From<Entry> for PanelEntry {
    fn from(entry: Entry) -> Self {
        PanelEntry::new(entry)
    }
}

/// "[Macintosh HD]  288,594,048 k of 971,350,180 k free".
pub fn free_line(name: &str, free: u64, total: u64) -> String {
    format!("[{name}]  {} of {} free", format_k(free), format_k(total))
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Unix seconds as "dd.MM.yyyy HH:mm" in the zone that is `utc_offset_secs` ahead of UTC at
/// that instant (see [`local_utc_offset`] for the system zone).
pub fn format_date(unix_secs: i64, utc_offset_secs: i64) -> String {
    let t = unix_secs + utc_offset_secs;
    let (y, mo, d) = civil_from_days(t.div_euclid(86_400));
    let sod = t.rem_euclid(86_400);
    format!(
        "{d:02}.{mo:02}.{y:04} {:02}:{:02}",
        sod / 3600,
        sod % 3600 / 60
    )
}

/// The system time zone's offset from UTC (seconds, east positive) at `unix_secs`.
#[cfg(unix)]
pub fn local_utc_offset(unix_secs: i64) -> i64 {
    let t = unix_secs as libc::time_t;
    // SAFETY: `localtime_r` only reads `t` and fills the `tm` we own; a zeroed `tm` is valid.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// The system time zone's offset from UTC (seconds, east positive) at `unix_secs`.
#[cfg(not(unix))]
pub fn local_utc_offset(_unix_secs: i64) -> i64 {
    0
}

/// "<DIR>" for folders, otherwise the byte size with commas.
pub fn format_size(entry: &Entry) -> String {
    if entry.is_dir {
        "<DIR>".to_string()
    } else {
        group_thousands(entry.size as i64)
    }
}

/// Unix permission string: "drwxr-xr-x", "lrwxr-xr-x", "-rw-r--r--".
pub fn format_mode(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let bit = |mask: u32, ch: char| if mode & mask != 0 { ch } else { '-' };
    let special = |exec: u32, flag: u32, on: char, off: char| {
        if mode & flag != 0 {
            if mode & exec != 0 {
                on
            } else {
                off
            }
        } else {
            bit(exec, 'x')
        }
    };
    [
        if is_symlink {
            'l'
        } else if is_dir {
            'd'
        } else {
            '-'
        },
        bit(0o400, 'r'),
        bit(0o200, 'w'),
        special(0o100, 0o4000, 's', 'S'),
        bit(0o040, 'r'),
        bit(0o020, 'w'),
        special(0o010, 0o2000, 's', 'S'),
        bit(0o004, 'r'),
        bit(0o002, 'w'),
        special(0o001, 0o1000, 't', 'T'),
    ]
    .iter()
    .collect()
}

/// Folders are shown as "[name]".
pub fn display_name(entry: &Entry) -> String {
    if entry.is_dir {
        format!("[{}]", entry.name)
    } else {
        entry.name.clone()
    }
}

const ARCHIVE_EXT: [&str; 18] = [
    "zip", "tar", "tgz", "gz", "7z", "bz2", "xz", "rar", "tbz2", "txz", "iso", "zst", "tzst",
    "jar", "apk", "whl", "cab", "img",
];
const MEDIA_EXT: [&str; 11] = [
    "mp4", "mkv", "mov", "avi", "webm", "mp3", "flac", "wav", "m4a", "ogg", "aac",
];

/// Which icon a file gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    /// No special icon (colors come from the file-type rules).
    None,
    Archive,
    Media,
}

/// Which icon a file gets (JS: "arc" | "med" | "").
pub fn icon_kind(entry: &Entry) -> IconKind {
    if entry.is_dir {
        return IconKind::None;
    }
    let dot = match entry.name.rfind('.') {
        Some(d) if d > 0 => d,
        _ => return IconKind::None,
    };
    let ext = entry.name[dot + 1..].to_lowercase();
    if ARCHIVE_EXT.contains(&ext.as_str()) {
        IconKind::Archive
    } else if MEDIA_EXT.contains(&ext.as_str()) {
        IconKind::Media
    } else {
        IconKind::None
    }
}

/// `*` and `?` wildcards over characters; everything else is literal.
fn wild(pat: &[char], s: &[char]) -> bool {
    let (mut p, mut i) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while i < s.len() {
        if p < pat.len() && pat[p] == '*' {
            star = Some((p, i));
            p += 1;
        } else if p < pat.len() && (pat[p] == '?' || pat[p] == s[i]) {
            p += 1;
            i += 1;
        } else if let Some((sp, si)) = star {
            p = sp + 1;
            i = si + 1;
            star = Some((sp, si + 1));
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == '*' {
        p += 1;
    }
    p == pat.len()
}

/// One TC mask (already NFC and lower case) against a name (same). TC: "name.*" also matches
/// "name" without an extension, so "*.*" matches everything.
fn mask_matches(pattern: &[char], name: &[char]) -> bool {
    if wild(pattern, name) {
        return true;
    }
    match pattern {
        [base @ .., '.', '*'] => wild(base, name),
        _ => false,
    }
}

/// Splits TC masks (";" or spaces) into normalized patterns.
fn mask_patterns(mask: &str) -> Vec<Vec<char>> {
    nfc(mask)
        .to_lowercase()
        .split(|c: char| c == ';' || c.is_whitespace() || c == '\u{feff}')
        .filter(|p| !p.is_empty())
        .map(|p| p.chars().collect())
        .collect()
}

fn normalized(name: &str) -> Vec<char> {
    nfc(name).to_lowercase().chars().collect()
}

/// TC file mask match: masks separated by ";" or spaces, "*" and "?", case- and NFC-insensitive.
pub fn match_mask(name: &str, mask: &str) -> bool {
    let n = normalized(name);
    mask_patterns(mask).iter().any(|p| mask_matches(p, &n))
}

/// "Define colors by file type" rules compiled once (see [`compile_type_rules`]).
#[derive(Clone, Debug)]
pub struct TypeMatcher {
    rules: Vec<(Vec<Vec<char>>, String)>,
}

impl TypeMatcher {
    /// The color of the first rule with a matching mask (case- and NFC-insensitive).
    pub fn color(&self, name: &str) -> Option<&str> {
        let n = normalized(name);
        self.rules
            .iter()
            .find(|(pats, _)| pats.iter().any(|p| mask_matches(p, &n)))
            .map(|(_, c)| c.as_str())
    }
}

/// Compiles "Define colors by file type" rules once.
pub fn compile_type_rules(rules: &[TypeRule]) -> TypeMatcher {
    TypeMatcher {
        rules: rules
            .iter()
            .map(|r| (mask_patterns(&r.masks), r.color.clone()))
            .collect(),
    }
}

/// An entry's own color: the first matching file-type rule (when on), else hidden, else `None`
/// (the font color).
pub fn entry_color(entry: &PanelEntry, colors: &Colors, matcher: &TypeMatcher) -> Option<String> {
    if entry.up {
        return None;
    }
    if colors.by_type {
        if let Some(c) = matcher.color(&entry.entry.name) {
            return Some(c.to_string());
        }
    }
    entry.entry.hidden.then(|| colors.hidden.clone())
}

/// The frame around a row's cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outline {
    /// No frame.
    None,
    /// A solid 1 px frame in this color (the active panel's cursor when it is no bar).
    Solid(String),
    /// The cursor in the inactive panel: only a dashed 1 px frame (#8a8a8a).
    InactiveDashed,
}

/// What a panel row looks like: text color, background and cursor frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowStyle {
    pub color: String,
    pub background: String,
    pub outline: Outline,
}

/// The state of a row that decides its style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowState {
    pub marked: bool,
    pub cursor: bool,
    /// The row is in the active panel.
    pub active: bool,
    /// The row's index (rows alternate background / background2).
    pub index: usize,
}

/// Style of a panel row. Text: marked > cursorFont on the cursor bar (unless empty) > entry
/// color > font. Rows alternate background / background2; the active panel's cursor is a bar
/// (inverted cursor) or a frame in the cursor color, the inactive panel's cursor only a dashed
/// frame.
pub fn row_style(
    entry: &PanelEntry,
    state: RowState,
    colors: &Colors,
    matcher: &TypeMatcher,
) -> RowStyle {
    let bar = state.cursor && state.active && colors.inverted_cursor;
    let color = if state.marked {
        colors.mark.clone()
    } else if bar && !colors.cursor_font.is_empty() {
        colors.cursor_font.clone()
    } else {
        entry_color(entry, colors, matcher).unwrap_or_else(|| colors.font.clone())
    };
    let background = if bar {
        colors.cursor.clone()
    } else if state.index % 2 == 1 {
        colors.background2.clone()
    } else {
        colors.background.clone()
    };
    let outline = if !state.cursor || bar {
        Outline::None
    } else if state.active {
        Outline::Solid(colors.cursor.clone())
    } else {
        Outline::InactiveDashed
    };
    RowStyle {
        color,
        background,
        outline,
    }
}

/// Rows to render for a virtual list: [start, end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowRange {
    pub start: usize,
    pub end: usize,
}

/// The `overscan` the list renders on each side of the view.
pub const DEFAULT_OVERSCAN: usize = 10;

/// Rows to render for a virtual list: [start, end) including `overscan` rows each side.
pub fn visible_range(
    scroll_top: f64,
    row_h: f64,
    view_h: f64,
    count: usize,
    overscan: usize,
) -> RowRange {
    let first = (scroll_top / row_h).floor();
    let shown = (view_h / row_h).ceil();
    let clamp = |v: f64| v.min(count as f64).max(0.0) as usize;
    RowRange {
        start: clamp(first - overscan as f64),
        end: clamp(first + shown + overscan as f64),
    }
}

/// First and last row fully inside the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullRows {
    pub first: usize,
    pub last: usize,
}

/// First and last row fully inside the view (Left/Right jump there).
pub fn fully_visible_rows(scroll_top: f64, row_h: f64, view_h: f64, count: usize) -> FullRows {
    if count == 0 {
        return FullRows { first: 0, last: 0 };
    }
    let clamp = |i: f64| i.min((count - 1) as f64).max(0.0) as usize;
    let first = clamp((scroll_top / row_h - 0.01).ceil());
    let last = clamp(((scroll_top + view_h) / row_h + 0.01).floor() - 1.0);
    FullRows {
        first,
        last: last.max(first),
    }
}

/// Left/Right target: first press goes to the first/last visible row; when the cursor is
/// already there, a further press moves a whole window up/down so the cursor lands on the
/// first/last row of the previous/next window. `dir` < 0 is Left. The result can lie outside
/// the list (the caller clamps).
pub fn side_jump(cursor: i64, first: i64, last: i64, dir: i32) -> i64 {
    let page = last - first + 1;
    if dir < 0 {
        if cursor != first {
            first
        } else {
            first - page
        }
    } else if cursor != last {
        last
    } else {
        last + page
    }
}

/// TC selection summary: "4,218 k / 288,594 k in 2 / 31 file(s)", plus ", 1 / 3 dir(s)" when
/// the listing has folders. Folder bytes count only when computed (`dir_sizes`: name ->
/// bytes). The "[..]" row is ignored.
pub fn mark_summary(
    entries: &[PanelEntry],
    marked: &HashSet<String>,
    dir_sizes: &HashMap<String, u64>,
) -> String {
    let (mut m_bytes, mut t_bytes) = (0u64, 0u64);
    let (mut m_files, mut t_files, mut m_dirs, mut t_dirs) = (0, 0, 0, 0);
    for e in entries.iter().filter(|e| !e.up) {
        let on = marked.contains(&e.entry.name);
        let bytes = if e.entry.is_dir {
            dir_sizes.get(&e.entry.name).copied().unwrap_or(0)
        } else {
            e.entry.size
        };
        t_bytes += bytes;
        if on {
            m_bytes += bytes;
        }
        match (e.entry.is_dir, on) {
            (true, true) => {
                t_dirs += 1;
                m_dirs += 1;
            }
            (true, false) => t_dirs += 1,
            (false, true) => {
                t_files += 1;
                m_files += 1;
            }
            (false, false) => t_files += 1,
        }
    }
    let head = format!(
        "{} / {} in {m_files} / {t_files} file(s)",
        format_k(m_bytes),
        format_k(t_bytes)
    );
    if t_dirs > 0 {
        format!("{head}, {m_dirs} / {t_dirs} dir(s)")
    } else {
        head
    }
}

/// Finds the closest existing folder to a missing one.
pub type NearestFn<'a> = dyn Fn(&str) -> Result<String, ListError> + 'a;

/// Options of [`navigate`].
#[derive(Default)]
pub struct NavigateOpts<'a> {
    /// The cursor goes on this name (else: the child we came from when going up).
    pub cursor_name: Option<String>,
    /// On "not found": the closest existing folder to list instead.
    pub nearest: Option<&'a NearestFn<'a>>,
}

/// A successful [`navigate`].
#[derive(Clone, Debug, PartialEq)]
pub struct Navigated {
    pub location: String,
    pub entries: Vec<Entry>,
    pub cursor_name: Option<String>,
}

/// Lists `target` via `list`. On a not-found error, `opts.nearest(target)` gives the closest
/// existing folder to list instead. `current` is the panel's location now; nothing is mutated.
/// cursor_name: `opts.cursor_name`, else the folder we came from when going up.
pub fn navigate(
    current: &str,
    target: &str,
    list: &dyn Fn(&str) -> Result<Vec<Entry>, ListError>,
    opts: &NavigateOpts,
) -> Result<Navigated, ListError> {
    let mut location = trim_slash(target);
    let entries = match list(&location) {
        Ok(e) => e,
        Err(ListError::NotFound(_)) if opts.nearest.is_some() => {
            let nearest = opts.nearest.unwrap();
            location = trim_slash(&nearest(&location)?);
            list(&location)?
        }
        Err(e) => return Err(e),
    };
    let mut cursor_name = opts.cursor_name.clone();
    if cursor_name.is_none() {
        // Going up (or falling back): put the cursor on the child we came from.
        let from = if location == trim_slash(target) {
            trim_slash(current)
        } else {
            trim_slash(target)
        };
        let prefix = if location.ends_with('/') {
            location.clone()
        } else {
            format!("{location}/")
        };
        if from.starts_with(&prefix) && from != location {
            cursor_name = from[prefix.len()..]
                .split('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }
    Ok(Navigated {
        location,
        entries,
        cursor_name,
    })
}

/// Folder a refresh should re-list, or `None`: nothing for an empty panel, and nothing while a
/// user navigation is pending (a refresh would cancel it, and that navigation brings a fresh
/// listing anyway).
pub fn refresh_target<'a>(location: &'a str, pending_target: Option<&str>) -> Option<&'a str> {
    (!location.is_empty() && pending_target.is_none()).then_some(location)
}

/// A window or monitor rectangle in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// True when at least 100×50 (logical px) of `rect` is on one of `monitors`.
pub fn rect_on_screen(rect: &Rect, monitors: &[Rect]) -> bool {
    monitors.iter().any(|m| {
        let w = (rect.x + rect.w).min(m.x + m.w) - rect.x.max(m.x);
        let h = (rect.y + rect.h).min(m.y + m.h) - rect.y.max(m.y);
        w >= 100.0 && h >= 50.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::parent_location;
    use std::cell::RefCell;

    fn entry(name: &str, is_dir: bool, size: u64, hidden: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            is_symlink: false,
            size,
            mtime: 0,
            mode: 0,
            hidden,
        }
    }
    fn file(name: &str) -> PanelEntry {
        entry(name, false, 0, false).into()
    }
    fn dir(name: &str) -> PanelEntry {
        entry(name, true, 0, false).into()
    }
    fn hidden(name: &str, is_dir: bool) -> PanelEntry {
        entry(name, is_dir, 0, true).into()
    }
    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }
    fn rule(masks: &str, color: &str) -> TypeRule {
        TypeRule {
            masks: masks.into(),
            color: color.into(),
        }
    }

    /// Unix seconds of a UTC date and time.
    fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
        // days from civil (Hinnant), the inverse of civil_from_days
        let y2 = if mo <= 2 { y - 1 } else { y };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let mp = if mo > 2 { mo - 3 } else { mo + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        ((era * 146_097 + doe - 719_468) * 24 + h) * 3600 + mi * 60
    }

    // The JS tests name "Europe/Zagreb"; the offset that zone has at each instant is given:
    // +1 h in winter (CET), +2 h in summer (CEST).
    #[test]
    fn format_date_in_a_fixed_zone() {
        assert_eq!(format_date(1793890560, 3600), "05.11.2026 15:56");
        // summer time (UTC+2), single-digit day/month padded
        assert_eq!(format_date(utc(2026, 7, 4, 7, 5), 7200), "04.07.2026 09:05");
        assert_eq!(
            format_date(utc(2026, 1, 1, 23, 30), 3600),
            "02.01.2026 00:30"
        );
        // UTC and the epoch
        assert_eq!(format_date(0, 0), "01.01.1970 00:00");
        assert_eq!(format_date(utc(2024, 2, 29, 12, 0), 0), "29.02.2024 12:00");
        // the system zone's offset is a plausible one
        assert!(local_utc_offset(1793890560).abs() <= 14 * 3600);
    }

    #[test]
    fn free_line_text() {
        assert_eq!(
            free_line("Macintosh HD", 295520305152, 994662584320),
            "[Macintosh HD]  288,594,048 k of 971,350,180 k free"
        );
    }

    #[test]
    fn format_size_cases() {
        assert_eq!(format_size(&entry("a", true, 96, false)), "<DIR>");
        assert_eq!(format_size(&entry("a", false, 4218, false)), "4,218");
        assert_eq!(format_size(&entry("a", false, 7, false)), "7");
        assert_eq!(format_size(&entry("a", false, 1234567, false)), "1,234,567");
    }

    #[test]
    fn format_mode_cases() {
        assert_eq!(format_mode(0o40755, true, false), "drwxr-xr-x");
        assert_eq!(format_mode(0o40755, true, true), "lrwxr-xr-x");
        assert_eq!(format_mode(0o100644, false, false), "-rw-r--r--");
        assert_eq!(format_mode(0, false, false), "----------");
        assert_eq!(format_mode(0o104755, false, false), "-rwsr-xr-x");
        assert_eq!(format_mode(0o101644, false, false), "-rw-r--r-T");
    }

    #[test]
    fn display_name_cases() {
        assert_eq!(display_name(&entry("DEBIAN", true, 0, false)), "[DEBIAN]");
        assert_eq!(display_name(&entry("a.txt", false, 0, false)), "a.txt");
    }

    #[test]
    fn icon_kind_cases() {
        let f = |name: &str| icon_kind(&entry(name, false, 0, name.starts_with('.')));
        assert_eq!(f("a.tgz"), IconKind::Archive);
        assert_eq!(f(".x.zip"), IconKind::Archive);
        assert_eq!(f("B.TAR"), IconKind::Archive);
        assert_eq!(f("film.MKV"), IconKind::Media);
        assert_eq!(f("song.mp3"), IconKind::Media);
        assert_eq!(f("notes.txt"), IconKind::None);
        assert_eq!(f("zip"), IconKind::None);
        assert_eq!(icon_kind(&entry("x.zip", true, 0, false)), IconKind::None);
    }

    #[test]
    fn compile_type_rules_semicolon_spaces_case_nfd_first_match_wins() {
        let m = compile_type_rules(&[
            rule("*.txt  *.MD;;", "#111111"),
            rule("č*", "#222222"),
            rule("*.txt", "#333333"),
            rule("", "#444444"),
        ]);
        assert_eq!(m.color("a.txt"), Some("#111111"));
        assert_eq!(m.color("README.md"), Some("#111111"));
        assert_eq!(m.color("čapek.doc"), Some("#222222"));
        assert_eq!(m.color("c\u{30c}apek.doc"), Some("#222222"));
        assert_eq!(m.color("čapek.txt"), Some("#111111"));
        assert_eq!(m.color("x.bin"), None);
        assert_eq!(compile_type_rules(&[]).color("a.txt"), None);
    }

    #[test]
    fn entry_color_each_default_group_folders_hidden_fallback_by_type_off() {
        let c = Colors::default();
        let m = compile_type_rules(&c.type_rules);
        let e = |entry: PanelEntry, colors: &Colors| entry_color(&entry, colors, &m);
        let s = |x: &str| Some(x.to_string());
        assert_eq!(e(file("notes.TXT"), &c), s("#c8c8c8"));
        assert_eq!(e(file("doc.pdf"), &c), s("#c8c8c8"));
        assert_eq!(e(file("Install.pkg"), &c), s("#5fd35f"));
        assert_eq!(e(file("run.sh"), &c), s("#5fd35f"));
        assert_eq!(e(file("photo.JPG"), &c), s("#ffff4d"));
        assert_eq!(e(file("a.7z"), &c), s("#ff6a4d"));
        assert_eq!(e(file("disk.dmg"), &c), s("#ff6a4d"));
        assert_eq!(e(file("film.mkv"), &c), s("#8a8aff"));
        assert_eq!(e(file("song.flac"), &c), s("#8a8aff"));
        assert_eq!(e(file("Makefile"), &c), None);
        // Folders are matched too (TC): an app bundle is green.
        assert_eq!(e(dir("Safari.app"), &c), s("#5fd35f"));
        // A matching rule beats hidden; hidden is the fallback.
        assert_eq!(e(hidden(".notes.txt", false), &c), s("#c8c8c8"));
        assert_eq!(e(hidden(".DS_Store", false), &c), Some(c.hidden.clone()));
        assert_eq!(e(hidden(".git", true), &c), Some(c.hidden.clone()));
        // The ".." row is never colored by a rule.
        assert_eq!(e(PanelEntry::up_row(), &c), None);
        let off = Colors {
            by_type: false,
            ..c.clone()
        };
        assert_eq!(e(file("a.7z"), &off), None);
        assert_eq!(e(hidden(".a.7z", false), &off), Some(c.hidden.clone()));
    }

    #[test]
    fn entry_color_a_folder_mask_without_an_extension() {
        let rules = [rule("www*", "#00ffff")];
        let m = compile_type_rules(&rules);
        let c = Colors {
            type_rules: rules.to_vec(),
            ..Colors::default()
        };
        assert_eq!(
            entry_color(&dir("www-root"), &c, &m),
            Some("#00ffff".to_string())
        );
        assert_eq!(entry_color(&dir("html"), &c, &m), None);
    }

    // The JS test compares {color, background, outline} CSS; here the outline is an `Outline`.
    #[test]
    fn row_style_precedence_cursor_marked_rule_hidden_font() {
        let c = Colors {
            background2: "#0a0a0a".into(),
            ..Colors::default()
        };
        let m = compile_type_rules(&c.type_rules);
        let st = |entry: PanelEntry, state: RowState, colors: &Colors| {
            row_style(&entry, state, colors, &m)
        };
        let base = RowState {
            active: true,
            ..RowState::default()
        };
        let rs = |color: &str, background: &str, outline| RowStyle {
            color: color.into(),
            background: background.into(),
            outline,
        };
        // Plain rows alternate the backgrounds and use rule / hidden / font colors.
        assert_eq!(
            st(file("a.zip"), base, &c),
            rs("#ff6a4d", "#000000", Outline::None)
        );
        assert_eq!(
            st(file("Makefile"), RowState { index: 1, ..base }, &c),
            rs("#ffffff", "#0a0a0a", Outline::None)
        );
        assert_eq!(st(hidden(".DS_Store", false), base, &c).color, c.hidden);
        // Marked beats the rule.
        assert_eq!(
            st(
                file("a.zip"),
                RowState {
                    marked: true,
                    ..base
                },
                &c
            )
            .color,
            c.mark
        );
        // Cursor in the active panel with an inverted cursor: a bar with cursorFont.
        let cur = RowState {
            cursor: true,
            ..base
        };
        assert_eq!(
            st(file("a.zip"), RowState { index: 1, ..cur }, &c),
            rs(&c.cursor_font, &c.cursor, Outline::None)
        );
        // Selected+Cursor: mark text on the cursor bar.
        assert_eq!(
            st(
                file("a.zip"),
                RowState {
                    marked: true,
                    ..cur
                },
                &c
            ),
            rs(&c.mark, &c.cursor, Outline::None)
        );
        // Empty cursorFont: the entry keeps its own color on the bar.
        let keep = Colors {
            cursor_font: String::new(),
            ..c.clone()
        };
        assert_eq!(st(file("a.zip"), cur, &keep).color, "#ff6a4d");
        assert_eq!(st(file("Makefile"), cur, &keep).color, c.font);
        // Not inverted: no fill, a frame in the cursor color, the text keeps its color.
        let frame = Colors {
            inverted_cursor: false,
            ..c.clone()
        };
        assert_eq!(
            st(file("a.zip"), RowState { index: 1, ..cur }, &frame),
            rs("#ff6a4d", "#0a0a0a", Outline::Solid(c.cursor.clone()))
        );
        assert_eq!(
            st(
                file("a.zip"),
                RowState {
                    marked: true,
                    ..cur
                },
                &frame
            )
            .color,
            c.mark
        );
        // Inactive panel: only a dashed frame, whatever invertedCursor says.
        for colors in [&c, &frame] {
            let inactive = RowState {
                active: false,
                ..cur
            };
            assert_eq!(
                st(file("a.zip"), inactive, colors),
                rs("#ff6a4d", "#000000", Outline::InactiveDashed)
            );
        }
        let inactive_marked = RowState {
            active: false,
            marked: true,
            ..cur
        };
        assert_eq!(st(file("a.zip"), inactive_marked, &c).color, c.mark);
    }

    #[test]
    fn match_mask_cases() {
        assert!(match_mask("index.PHP", "*.php"));
        assert!(match_mask("čćžšđ.txt", "*.txt"));
        // NFD file name (as macOS may store it) against an NFC mask
        assert!(match_mask("c\u{30c}apek.txt", "č*.txt"));
        assert!(match_mask("Makefile", "*.*"));
        assert!(match_mask("a.sh", "*.php;*.sh"));
        assert!(match_mask("a.sh", "*.php *.sh"));
        assert!(!match_mask("a.txt", "*.php;*.sh"));
        assert!(match_mask("ab.md", "a?.md"));
        assert!(!match_mask("abc.md", "a?.md"));
        assert!(match_mask("a+b(1).md", "a+b(?).md"));
        assert!(!match_mask("x.md", ""));
    }

    #[test]
    fn visible_range_cases() {
        let r = |s, e| RowRange { start: s, end: e };
        let v = |top, h, view, count| visible_range(top, h, view, count, DEFAULT_OVERSCAN);
        assert_eq!(v(0.0, 25.0, 500.0, 50000), r(0, 30));
        assert_eq!(v(25.0 * 1000.0, 25.0, 500.0, 50000), r(990, 1030));
        assert_eq!(v(0.0, 25.0, 500.0, 5), r(0, 5));
        assert_eq!(v(0.0, 25.0, 0.0, 0), r(0, 0));
    }

    #[test]
    fn mark_summary_cases() {
        let mut entries = vec![PanelEntry::up_row()];
        for i in 0..29 {
            entries.push(entry(&format!("f{i}"), false, 0, false).into());
        }
        entries.push(entry("a", false, 2000, false).into());
        entries.push(entry("b", false, 2319, false).into());
        entries[1].entry.size = 295520305152 - 4319;
        let none = HashMap::new();
        assert_eq!(
            mark_summary(&entries, &set(&["a", "b"]), &none),
            "4 k / 288,594,048 k in 2 / 31 file(s)"
        );
        let mut small = entries.clone();
        small[1].entry.size = 295520300 - 4319359;
        small[30].entry.size = 4319359 - 2319;
        small[31].entry.size = 2319;
        assert_eq!(
            mark_summary(&small, &set(&["a", "b"]), &none),
            "4,218 k / 288,594 k in 2 / 31 file(s)"
        );
        assert_eq!(
            mark_summary(&small, &set(&[]), &none),
            "0 k / 288,594 k in 0 / 31 file(s)"
        );
    }

    #[test]
    fn mark_summary_counts_dirs_separately_and_uses_computed_dir_sizes() {
        let entries = vec![
            PanelEntry::up_row(),
            entry("d1", true, 96, false).into(),
            entry("d2", true, 96, false).into(),
            entry("f", false, 2048, false).into(),
        ];
        let sizes = HashMap::from([("d1".to_string(), 10240u64)]);
        assert_eq!(
            mark_summary(&entries, &set(&["d1"]), &sizes),
            "10 k / 12 k in 0 / 1 file(s), 1 / 2 dir(s)"
        );
    }

    fn no_entries(_: &str) -> Result<Vec<Entry>, ListError> {
        Ok(vec![])
    }

    #[test]
    fn navigate_returns_the_new_listing_and_suggests_the_cursor() {
        let list = |loc: &str| {
            assert_eq!(loc, "/a");
            Ok(vec![entry("b", true, 0, false)])
        };
        let r = navigate("/a/b", "/a", &list, &NavigateOpts::default()).unwrap();
        assert_eq!(r.location, "/a");
        assert_eq!(r.cursor_name.as_deref(), Some("b"));
        assert_eq!(r.entries, vec![entry("b", true, 0, false)]);
        let opts = NavigateOpts {
            cursor_name: Some("y".into()),
            ..NavigateOpts::default()
        };
        let r2 = navigate("/a/b", "/x", &no_entries, &opts).unwrap();
        assert_eq!(r2.cursor_name.as_deref(), Some("y"));
        let r3 = navigate("/a/b", "/x", &no_entries, &NavigateOpts::default()).unwrap();
        assert_eq!(r3.cursor_name, None);
    }

    #[test]
    fn navigate_keeps_old_path_on_error() {
        let list = |_: &str| Err(ListError::PermissionDenied("/a/secret".into()));
        let nearest = |_: &str| Ok("/a".to_string());
        let opts = NavigateOpts {
            nearest: Some(&nearest),
            ..NavigateOpts::default()
        };
        let r = navigate("/a", "/a/secret", &list, &opts);
        assert_eq!(r, Err(ListError::PermissionDenied("/a/secret".into())));
    }

    #[test]
    fn refresh_falls_back_on_missing_dir() {
        let listed = RefCell::new(Vec::<String>::new());
        let list = |loc: &str| {
            listed.borrow_mut().push(loc.to_string());
            if loc.starts_with("/Volumes/USB") {
                return Err(ListError::NotFound(loc.to_string()));
            }
            Ok(vec![entry("Other", true, 0, false)])
        };
        let nearest = |loc: &str| Ok(parent_location(&parent_location(loc).unwrap()).unwrap());
        let opts = NavigateOpts {
            nearest: Some(&nearest),
            ..NavigateOpts::default()
        };
        let r = navigate("/Volumes/USB/x", "/Volumes/USB/x", &list, &opts).unwrap();
        assert_eq!(r.location, "/Volumes");
        assert_eq!(*listed.borrow(), ["/Volumes/USB/x", "/Volumes"]);
        assert_eq!(r.cursor_name.as_deref(), Some("USB"));
        // without a nearest function the error is returned unchanged
        let gone = |_: &str| Err(ListError::NotFound("/gone".into()));
        let r2 = navigate("/Volumes/USB/x", "/gone", &gone, &NavigateOpts::default());
        assert_eq!(r2, Err(ListError::NotFound("/gone".into())));
    }

    #[test]
    fn navigate_keeps_a_server_root_as_scheme_name_slash() {
        let r = navigate(
            "sftp://m/var",
            "sftp://m/",
            &no_entries,
            &NavigateOpts::default(),
        )
        .unwrap();
        assert_eq!(r.location, "sftp://m/");
        assert_eq!(r.cursor_name.as_deref(), Some("var"));
        let r2 = navigate("", "sftp://m/var/", &no_entries, &NavigateOpts::default()).unwrap();
        assert_eq!(r2.location, "sftp://m/var");
    }

    #[test]
    fn refresh_target_skips_empty_panels_and_pending_user_navigation() {
        assert_eq!(refresh_target("/a", None), Some("/a"));
        assert_eq!(refresh_target("", None), None);
        assert_eq!(refresh_target("/a", Some("/a/slow")), None);
    }

    #[test]
    fn rect_on_screen_needs_a_usable_overlap_with_a_monitor() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let mons = [
            r(0.0, 0.0, 1440.0, 900.0),
            r(1440.0, -200.0, 1920.0, 1080.0),
        ];
        assert!(rect_on_screen(&r(100.0, 80.0, 1300.0, 820.0), &mons));
        assert!(rect_on_screen(&r(2000.0, 0.0, 800.0, 600.0), &mons));
        // monitor that used to be on the right is gone
        assert!(!rect_on_screen(&r(2000.0, 0.0, 800.0, 600.0), &mons[..1]));
        // only a 20 px sliver visible
        assert!(!rect_on_screen(&r(1420.0, 0.0, 800.0, 600.0), &mons[..1]));
        assert!(!rect_on_screen(&r(-5000.0, -5000.0, 800.0, 600.0), &mons));
        assert!(!rect_on_screen(&r(0.0, 0.0, 800.0, 600.0), &[]));
    }

    #[test]
    fn fully_visible_rows_first_last_row_fully_in_view() {
        let f = |first, last| FullRows { first, last };
        // 20 rows of 25 px fit in 500 px
        assert_eq!(fully_visible_rows(0.0, 25.0, 500.0, 1000), f(0, 19));
        // scrolled by half a row: row 0 and row 20 are cut, so 1..19
        assert_eq!(fully_visible_rows(12.0, 25.0, 500.0, 1000), f(1, 19));
        // short list: last is the last entry
        assert_eq!(fully_visible_rows(0.0, 25.0, 500.0, 5), f(0, 4));
        // scrolled to the end
        assert_eq!(
            fully_visible_rows(25.0 * 980.0, 25.0, 500.0, 1000),
            f(980, 999)
        );
        assert_eq!(fully_visible_rows(0.0, 25.0, 500.0, 0), f(0, 0));
    }

    #[test]
    fn side_jump_to_the_window_edge_then_a_window_further_on_each_press() {
        // window shows rows 0..19
        assert_eq!(side_jump(5, 0, 19, 1), 19);
        assert_eq!(side_jump(19, 0, 19, 1), 39);
        assert_eq!(side_jump(5, 0, 19, -1), 0);
        // window shows rows 20..39 (cursor at its bottom after scrolling)
        assert_eq!(side_jump(39, 20, 39, 1), 59);
        assert_eq!(side_jump(30, 20, 39, -1), 20);
        assert_eq!(side_jump(20, 20, 39, -1), 0);
    }
}
