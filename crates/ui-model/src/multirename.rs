//! Ported from `ui/lib.mjs`: multi-rename (Ctrl+M) — masks, search and replace, the
//! preview plan. The search-and-replace step uses JavaScript regular expression rules
//! (`js_regex` below, on `fancy_regex`).

use std::collections::{HashMap, HashSet};

use crate::location::last_component;
use crate::quicksearch::is_letter;
use crate::text::fold;

/// How a multi-rename changes the case of the new name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenameCase {
    /// Unchanged.
    #[default]
    Same,
    Lower,
    Upper,
    /// First letter upper, the rest lower.
    First,
    /// Each word's first letter upper.
    Words,
}

/// Multi-rename options; `Default` gives the JS `MULTI_RENAME_DEFAULTS`.
#[derive(Debug, Clone, PartialEq)]
pub struct RenameOptions {
    /// Name mask ("[N]").
    pub name: String,
    /// Extension mask ("[E]").
    pub ext: String,
    pub search: String,
    pub replace: String,
    pub regex: bool,
    pub match_case: bool,
    pub case: RenameCase,
    pub start: i64,
    pub step: i64,
    pub digits: i64,
    /// The counter starts again in each folder (a results list mixes folders).
    pub per_folder: bool,
    /// New names from a file (whole names, one per row); `None` uses the masks.
    pub names: Option<Vec<String>>,
}

impl Default for RenameOptions {
    fn default() -> Self {
        RenameOptions {
            name: "[N]".into(),
            ext: "[E]".into(),
            search: String::new(),
            replace: String::new(),
            regex: false,
            match_case: false,
            case: RenameCase::Same,
            start: 1,
            step: 1,
            digits: 1,
            per_folder: false,
            names: None,
        }
    }
}

/// Placeholders of the name and extension masks, for the dialog's help line.
pub const MULTI_RENAME_HELP: &str = "[N] name  [N2-5] chars 2–5  [N3-] from 3  [E] extension  [C] counter  [P] folder  [Y][M][D] date  [h][m][s] time  [[ = [";

/// Name and extension of a name: the last dot splits it; folders and dot-files (".bashrc")
/// have no extension. Returns (base, ext).
pub fn split_extension(name: &str, is_dir: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if !is_dir && dot > 0 && dot != name.len() - 1 => {
            (&name[..dot], &name[dot + 1..])
        }
        _ => (name, ""),
    }
}

/// What a mask is expanded with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenameVars {
    pub base: String,
    pub ext: String,
    pub counter: String,
    pub parent: String,
    /// Modification time, Unix seconds.
    pub mtime: i64,
}

/// Characters `from`..`to` (1-based, inclusive; `to` None = to the end) of `s`.
fn char_range(s: &str, from: usize, to: Option<usize>) -> String {
    let cs: Vec<char> = s.chars().collect();
    let a = from.saturating_sub(1);
    let b = to.unwrap_or(cs.len()).min(cs.len());
    if a >= b {
        return String::new();
    }
    cs[a..b].iter().collect()
}

/// Local calendar fields of Unix seconds: (year, month 1-12, day, hour, minute, second).
fn local_fields(secs: i64) -> (i64, i32, i32, i32, i32, i32) {
    let t = secs as libc::time_t;
    // SAFETY: tm is plain data; localtime_r only writes it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (
        tm.tm_year as i64 + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
    )
}

/// Expands a multi-rename mask. Unknown placeholders stay as written; "[[" is a literal "[".
pub fn expand_rename_mask(mask: &str, v: &RenameVars) -> String {
    let (year, mon, day, hour, min, sec) = local_fields(v.mtime);
    let simple = |c: char| -> String {
        match c {
            'C' => v.counter.clone(),
            'P' => v.parent.clone(),
            'Y' => year.to_string(),
            'M' => format!("{mon:02}"),
            'D' => format!("{day:02}"),
            'h' => format!("{hour:02}"),
            'm' => format!("{min:02}"),
            _ => format!("{sec:02}"),
        }
    };
    let cs: Vec<char> = mask.chars().collect();
    let digits = |mut j: usize| -> (Option<usize>, usize) {
        let s = j;
        while j < cs.len() && cs[j].is_ascii_digit() {
            j += 1;
        }
        if j == s {
            return (None, j);
        }
        let n = cs[s..j].iter().fold(0usize, |n, c| {
            n.saturating_mul(10)
                .saturating_add(*c as usize - '0' as usize)
        });
        (Some(n), j)
    };
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] != '[' {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        if cs.get(i + 1) == Some(&'[') {
            out.push('[');
            i += 2;
            continue;
        }
        match (cs.get(i + 1), cs.get(i + 2)) {
            (Some(&ne @ ('N' | 'E')), _) => {
                // [N], [N3], [N2-5], [N3-]
                let (from, mut j) = digits(i + 2);
                let mut dash = false;
                let mut to = None;
                if from.is_some() && cs.get(j) == Some(&'-') {
                    dash = true;
                    (to, j) = digits(j + 1);
                }
                if cs.get(j) == Some(&']') {
                    let src = if ne == 'N' { &v.base } else { &v.ext };
                    out.push_str(&match from {
                        None => src.clone(),
                        Some(f) if !dash => char_range(src, f, Some(f)),
                        Some(f) => char_range(src, f, to),
                    });
                    i = j + 1;
                    continue;
                }
            }
            (Some(&c), Some(&']')) if "CPYMDhms".contains(c) => {
                out.push_str(&simple(c));
                i += 3;
                continue;
            }
            _ => {}
        }
        out.push('[');
        i += 1;
    }
    out
}

fn apply_case(name: &str, mode: RenameCase) -> String {
    match mode {
        RenameCase::Lower => name.to_lowercase(),
        RenameCase::Upper => name.to_uppercase(),
        RenameCase::First => {
            let mut it = name.chars();
            match it.next() {
                None => String::new(),
                Some(c) => c.to_uppercase().collect::<String>() + &it.as_str().to_lowercase(),
            }
        }
        RenameCase::Words => {
            let cs: Vec<char> = name.to_lowercase().chars().collect();
            let sep = |c: char| c.is_whitespace() || c == '\u{feff}' || "_-.([".contains(c);
            let mut out = String::new();
            let mut i = 0;
            while i < cs.len() {
                if i == 0 && is_letter(cs[0]) {
                    out.extend(cs[0].to_uppercase());
                    i = 1;
                } else if sep(cs[i]) && i + 1 < cs.len() && is_letter(cs[i + 1]) {
                    out.push(cs[i]);
                    out.extend(cs[i + 1].to_uppercase());
                    i += 2;
                } else {
                    out.push(cs[i]);
                    i += 1;
                }
            }
            out
        }
        RenameCase::Same => name.to_string(),
    }
}

/// The search-and-replace step of a multi-rename.
#[derive(Debug, Clone)]
pub struct Replacer(ReplacerKind);

#[derive(Debug, Clone)]
enum ReplacerKind {
    Identity,
    /// `expand`: "$1", "$&" … in the replacement (regex mode); plain text keeps "$" literal.
    Search {
        re: js_regex::Regex,
        rep: String,
        expand: bool,
    },
}

impl Replacer {
    /// Changes nothing.
    pub fn identity() -> Replacer {
        Replacer(ReplacerKind::Identity)
    }

    /// Replaces every match of the search in `s`.
    pub fn apply(&self, s: &str) -> String {
        match &self.0 {
            ReplacerKind::Identity => s.to_string(),
            ReplacerKind::Search { re, rep, expand } => re.replace_all(s, rep, *expand),
        }
    }
}

/// The search-and-replace step as a `Replacer`, or the error text ("Search: …") for a bad
/// regular expression.
pub fn rename_replacer(opts: &RenameOptions) -> Result<Replacer, String> {
    if opts.search.is_empty() {
        return Ok(Replacer::identity());
    }
    let ignore_case = !opts.match_case;
    let re = if opts.regex {
        js_regex::Regex::new(&opts.search, ignore_case).map_err(|e| format!("Search: {e}"))?
    } else {
        js_regex::Regex::literal(&opts.search, ignore_case)
    };
    Ok(Replacer(ReplacerKind::Search {
        re,
        rep: opts.replace.clone(),
        expand: opts.regex,
    }))
}

/// A row of a multi-rename: name, kind, date and the folder it is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenameEntry {
    pub name: String,
    pub is_dir: bool,
    /// Modification time, Unix seconds.
    pub mtime: i64,
    /// The path of the item's folder (a results list mixes folders).
    pub folder: String,
}

/// The new name of `entry` as item `index` of the batch, in folder `parent` (its name only).
/// `replacer` comes from `rename_replacer`; `None` builds it from `opts` (a bad search then
/// replaces nothing).
pub fn multi_rename_name(
    entry: &RenameEntry,
    index: usize,
    opts: &RenameOptions,
    parent: &str,
    replacer: Option<&Replacer>,
) -> String {
    let own;
    let replacer = match replacer {
        Some(r) => Some(r),
        None => {
            own = rename_replacer(opts).ok();
            own.as_ref()
        }
    };
    let finish = |name: String| {
        let name = replacer.map_or(name.clone(), |r| r.apply(&name));
        apply_case(&name, opts.case)
    };
    // A names list (from a file) gives the whole new name; the rest of the list's rows keep theirs.
    if let Some(names) = &opts.names {
        return finish(names.get(index).unwrap_or(&entry.name).clone());
    }
    let (base, ext) = split_extension(&entry.name, entry.is_dir);
    let n = opts.start + index as i64 * opts.step;
    let digits = opts.digits.clamp(1, 10) as usize;
    let counter = if n < 0 {
        format!("-{:0>digits$}", -n)
    } else {
        format!("{n:0>digits$}")
    };
    let v = RenameVars {
        base: base.into(),
        ext: ext.into(),
        counter,
        parent: parent.into(),
        mtime: entry.mtime,
    };
    let new_base = expand_rename_mask(&opts.name, &v);
    let new_ext = expand_rename_mask(&opts.ext, &v);
    finish(if new_ext.is_empty() {
        new_base
    } else {
        format!("{new_base}.{new_ext}")
    })
}

/// New names from a text file: one per line (CR LF or LF), trailing empty lines dropped.
pub fn names_from_text(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let parts: Vec<&str> = text.split('\n').collect();
    let last = parts.len() - 1;
    let mut lines: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i < last {
                l.strip_suffix('\r').unwrap_or(l)
            } else {
                l
            }
        })
        .map(String::from)
        .collect();
    while lines.last().is_some_and(|l| {
        l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .is_empty()
    }) {
        lines.pop();
    }
    lines
}

/// One row of the preview.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRow {
    pub entry: RenameEntry,
    pub from: String,
    pub to: String,
    pub error: Option<String>,
}

/// Preview of a multi-rename. `ok`: something changes and no row has an error.
#[derive(Debug, Clone, PartialEq)]
pub struct RenamePlan {
    pub rows: Vec<PlanRow>,
    pub ok: bool,
    pub error: Option<String>,
}

/// Preview of a multi-rename. `others(folder)` gives the names in that folder (None when
/// unknown; the backend checks again anyway).
pub fn multi_rename_plan(
    entries: &[RenameEntry],
    opts: &RenameOptions,
    others: &dyn Fn(&str) -> Option<Vec<String>>,
) -> RenamePlan {
    let replacer = match rename_replacer(opts) {
        Ok(r) => r,
        Err(error) => {
            return RenamePlan {
                rows: entries
                    .iter()
                    .map(|e| PlanRow {
                        entry: e.clone(),
                        from: e.name.clone(),
                        to: e.name.clone(),
                        error: None,
                    })
                    .collect(),
                ok: false,
                error: Some(error),
            }
        }
    };
    let mut in_folder: HashMap<&str, usize> = HashMap::new();
    let mut rows: Vec<PlanRow> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let parent = last_component(&e.folder);
            let k = in_folder.entry(e.folder.as_str()).or_insert(0);
            let idx = if opts.per_folder { *k } else { i };
            *k += 1;
            let to = multi_rename_name(e, idx, opts, &parent, Some(&replacer));
            let bad =
                to.is_empty() || to == "." || to == ".." || to.contains('/') || to.contains('\0');
            PlanRow {
                entry: e.clone(),
                from: e.name.clone(),
                to,
                error: bad.then(|| "Invalid name".to_string()),
            }
        })
        .collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for i in 0..rows.len() {
        if rows[i].error.is_some() {
            continue;
        }
        let k = format!("{}\0{}", rows[i].entry.folder, fold(&rows[i].to));
        if let Some(&j) = seen.get(&k) {
            rows[i].error = Some("Same name twice".into());
            rows[j].error = Some("Same name twice".into());
        } else {
            seen.insert(k, i);
        }
    }
    let leaving: HashSet<String> = rows
        .iter()
        .filter(|r| r.from != r.to)
        .map(|r| format!("{}\0{}", r.entry.folder, fold(&r.from)))
        .collect();
    // Each folder's other names once as a set of keys (a big folder would otherwise be scanned
    // per row on every keystroke).
    let mut key_cache: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows.iter_mut() {
        if r.error.is_some() || r.from == r.to {
            continue;
        }
        let k = fold(&r.to);
        // A case-only change of the item itself is fine.
        if k == fold(&r.from) {
            continue;
        }
        let keys = key_cache.entry(r.entry.folder.clone()).or_insert_with(|| {
            others(&r.entry.folder)
                .unwrap_or_default()
                .iter()
                .map(|s| fold(s))
                .collect()
        });
        if keys.contains(&k) && !leaving.contains(&format!("{}\0{k}", r.entry.folder)) {
            r.error = Some("Already exists".into());
        }
    }
    let changed = rows.iter().any(|r| r.from != r.to);
    let ok = changed && rows.iter().all(|r| r.error.is_none());
    RenamePlan {
        rows,
        ok,
        error: None,
    }
}

mod js_regex {
    //! JavaScript regular expressions (the `g` flag, plus `i`) on `fancy_regex`, which has
    //! the JS features plain `regex` lacks: backreferences and lookaround.

    use fancy_regex::{Captures, RegexBuilder};

    #[derive(Debug, Clone)]
    pub struct Regex {
        re: fancy_regex::Regex,
        /// JS reads `$<name>` literally when the expression has no named groups.
        named: bool,
    }

    impl Regex {
        /// `src` as JS would compile `new RegExp(src, ignore_case ? "gi" : "g")`; the error
        /// text starts like V8's ("Invalid regular expression: /src/flags: …").
        pub fn new(src: &str, ignore_case: bool) -> Result<Regex, String> {
            let flags = if ignore_case { "gi" } else { "g" };
            // An inline flag: the builder's case option does not reach every part of a pattern.
            let pattern = if ignore_case {
                format!("(?i){src}")
            } else {
                src.to_string()
            };
            let re = RegexBuilder::new(&pattern)
                .build()
                .map_err(|e| format!("Invalid regular expression: /{src}/{flags}: {e}"))?;
            let named = re.capture_names().any(|n| n.is_some());
            Ok(Regex { re, named })
        }

        /// Plain text to find (no special characters).
        pub fn literal(text: &str, ignore_case: bool) -> Regex {
            let escaped = fancy_regex::escape(text);
            let pattern = if ignore_case {
                format!("(?i){escaped}")
            } else {
                escaped.into_owned()
            };
            let re = RegexBuilder::new(&pattern)
                .build()
                .expect("an escaped literal compiles");
            Regex { re, named: false }
        }

        /// Every match replaced by `rep`; with `expand`, `$1`…`$99`, `$<name>`, `$&`, "$`",
        /// `$'` and `$$` work as in JS `String.replace`, otherwise `rep` is literal.
        pub fn replace_all(&self, s: &str, rep: &str, expand: bool) -> String {
            let mut out = String::with_capacity(s.len());
            let mut last = 0;
            for caps in self.re.captures_iter(s) {
                let Ok(caps) = caps else { break };
                let m = caps.get(0).expect("group 0");
                out.push_str(&s[last..m.start()]);
                if expand {
                    self.expand_into(&mut out, rep, &caps, s);
                } else {
                    out.push_str(rep);
                }
                last = m.end();
            }
            out.push_str(&s[last..]);
            out
        }

        /// JS replacement patterns (`GetSubstitution`).
        fn expand_into(&self, out: &mut String, rep: &str, caps: &Captures, s: &str) {
            let m = caps.get(0).expect("group 0");
            let groups = caps.len() - 1;
            let group = |n: usize| caps.get(n).map_or("", |g| g.as_str());
            let b = rep.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] != b'$' || i + 1 == b.len() {
                    let c = rep[i..].chars().next().expect("in bounds");
                    out.push(c);
                    i += c.len_utf8();
                    continue;
                }
                let next = b[i + 1];
                let (text, used): (&str, usize) = match next {
                    b'$' => ("$", 2),
                    b'&' => (m.as_str(), 2),
                    b'`' => (&s[..m.start()], 2),
                    b'\'' => (&s[m.end()..], 2),
                    b'<' if self.named => match rep[i + 2..].find('>') {
                        Some(end) => {
                            let name = &rep[i + 2..i + 2 + end];
                            (caps.name(name).map_or("", |g| g.as_str()), 3 + end)
                        }
                        None => ("$", 1),
                    },
                    d if d.is_ascii_digit() => {
                        // Two digits when that group exists, else one; "$0" and missing groups
                        // stay text.
                        let one = (d - b'0') as usize;
                        let two = b
                            .get(i + 2)
                            .filter(|c| c.is_ascii_digit())
                            .map(|c| one * 10 + (c - b'0') as usize)
                            .filter(|n| (1..=groups).contains(n));
                        match two {
                            Some(n) => (group(n), 3),
                            None if (1..=groups).contains(&one) => (group(one), 2),
                            None => ("$", 1),
                        }
                    }
                    _ => ("$", 1),
                };
                out.push_str(text);
                i += used;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o() -> RenameOptions {
        RenameOptions::default()
    }

    fn e(name: &str, folder: &str) -> RenameEntry {
        RenameEntry {
            name: name.into(),
            is_dir: false,
            mtime: 0,
            folder: folder.into(),
        }
    }

    fn none(_: &str) -> Option<Vec<String>> {
        None
    }

    #[test]
    fn multi_rename_extension_split() {
        assert_eq!(split_extension("a.tar.gz", false), ("a.tar", "gz"));
        assert_eq!(split_extension(".bashrc", false), (".bashrc", ""));
        assert_eq!(split_extension("noext", false), ("noext", ""));
        assert_eq!(split_extension("dir.d", true), ("dir.d", ""));
        assert_eq!(split_extension("trail.", false), ("trail.", ""));
    }

    fn local_secs(y: i32, mo: i32, d: i32, h: i32, mi: i32, s: i32) -> i64 {
        // SAFETY: tm is plain data; mktime reads and normalizes it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = y - 1900;
        tm.tm_mon = mo - 1;
        tm.tm_mday = d;
        tm.tm_hour = h;
        tm.tm_min = mi;
        tm.tm_sec = s;
        tm.tm_isdst = -1;
        unsafe { libc::mktime(&mut tm) as i64 }
    }

    #[test]
    fn multi_rename_mask_placeholders() {
        let v = RenameVars {
            base: "Holiday".into(),
            ext: "jpg".into(),
            counter: "007".into(),
            parent: "Pics".into(),
            mtime: local_secs(2026, 11, 20, 9, 5, 7),
        };
        let x = |m: &str| expand_rename_mask(m, &v);
        assert_eq!(x("[N]"), "Holiday");
        assert_eq!(x("[N2-4]"), "oli");
        assert_eq!(x("[N3]"), "l");
        assert_eq!(x("[N5-]"), "day");
        assert_eq!(x("[P]_[C]"), "Pics_007");
        assert_eq!(x("[Y]-[M]-[D] [h].[m].[s]"), "2026-11-20 09.05.07");
        assert_eq!(x("[E1]"), "j");
        assert_eq!(x("[[x] [Q]"), "[x] [Q]");
        let v2 = RenameVars {
            base: "čšž".into(),
            ..Default::default()
        };
        assert_eq!(expand_rename_mask("[N2-3]", &v2), "šž");
    }

    #[test]
    fn multi_rename_names_with_counter_replace_and_case() {
        let ent = e("IMG_0001.JPG", "");
        let name =
            |en: &RenameEntry, i, op: &RenameOptions| multi_rename_name(en, i, op, "P", None);
        assert_eq!(name(&ent, 0, &o()), "IMG_0001.JPG");
        let op = RenameOptions {
            name: "photo_[C]".into(),
            start: 5,
            step: 2,
            digits: 3,
            ..o()
        };
        assert_eq!(name(&ent, 2, &op), "photo_009.JPG");
        assert_eq!(
            name(
                &ent,
                0,
                &RenameOptions {
                    case: RenameCase::Lower,
                    ..o()
                }
            ),
            "img_0001.jpg"
        );
        let sr = |s: &str, r: &str| RenameOptions {
            search: s.into(),
            replace: r.into(),
            ..o()
        };
        assert_eq!(name(&ent, 0, &sr("img_", "Pic-")), "Pic-0001.JPG");
        assert_eq!(
            name(
                &ent,
                0,
                &RenameOptions {
                    match_case: true,
                    ..sr("img_", "x")
                }
            ),
            "IMG_0001.JPG"
        );
        assert_eq!(
            name(
                &ent,
                0,
                &RenameOptions {
                    regex: true,
                    ..sr("(\\d+)", "<$1>")
                }
            ),
            "IMG_<0001>.JPG"
        );
        assert_eq!(name(&ent, 0, &sr("IMG", "$1")), "$1_0001.JPG");
        let song = e("my song-name.mp3", "");
        assert_eq!(
            name(
                &song,
                0,
                &RenameOptions {
                    case: RenameCase::Words,
                    ..o()
                }
            ),
            "My Song-Name.Mp3"
        );
        let song2 = e("my song.mp3", "");
        assert_eq!(
            name(
                &song2,
                0,
                &RenameOptions {
                    case: RenameCase::First,
                    ..o()
                }
            ),
            "My song.mp3"
        );
        assert_eq!(
            name(
                &ent,
                0,
                &RenameOptions {
                    ext: String::new(),
                    ..o()
                }
            ),
            "IMG_0001"
        );
        let dir = RenameEntry {
            name: "Dir.d".into(),
            is_dir: true,
            ..Default::default()
        };
        assert_eq!(
            name(
                &dir,
                0,
                &RenameOptions {
                    name: "[N]_x".into(),
                    ..o()
                }
            ),
            "Dir.d_x"
        );
    }

    #[test]
    fn multi_rename_plan_finds_duplicates_existing_names_and_bad_input() {
        let es = vec![e("a.txt", "/d"), e("b.txt", "/d")];
        let errs = |p: &RenamePlan| p.rows.iter().map(|r| r.error.clone()).collect::<Vec<_>>();
        let s = |x: &str| Some(x.to_string());
        let mut p = multi_rename_plan(
            &es,
            &RenameOptions {
                name: "x".into(),
                ..o()
            },
            &none,
        );
        assert!(!p.ok);
        assert_eq!(errs(&p), [s("Same name twice"), s("Same name twice")]);
        let lst =
            |v: &[&str]| -> Option<Vec<String>> { Some(v.iter().map(|x| x.to_string()).collect()) };
        p = multi_rename_plan(
            &es,
            &RenameOptions {
                name: "[N]_[C]".into(),
                ..o()
            },
            &|_| lst(&["a_1.txt", "keep"]),
        );
        assert_eq!(
            p.rows.iter().map(|r| r.to.as_str()).collect::<Vec<_>>(),
            ["a_1.txt", "b_2.txt"]
        );
        assert_eq!(errs(&p), [s("Already exists"), None]);
        // Shifting names inside the batch is fine: b.txt leaves before a.txt takes its name.
        let sw = multi_rename_plan(
            &es,
            &RenameOptions {
                search: "a".into(),
                replace: "b".into(),
                ..o()
            },
            &|_| lst(&["a.txt", "b.txt"]),
        );
        assert_eq!(errs(&sw), [s("Same name twice"), s("Same name twice")]);
        let ab = vec![e("a", "/d"), e("b", "/d")];
        let shift = multi_rename_plan(&ab, &o(), &|_| lst(&["a", "b"]));
        assert!(!shift.ok); // nothing changes
        let swap = multi_rename_plan(
            &[e("a", "/d")],
            &RenameOptions {
                name: "b".into(),
                ..o()
            },
            &|_| lst(&["a", "b"]),
        );
        assert_eq!(swap.rows[0].error, s("Already exists"));
        p = multi_rename_plan(
            &es,
            &RenameOptions {
                name: String::new(),
                ext: String::new(),
                ..o()
            },
            &none,
        );
        assert_eq!(p.rows[0].error, s("Invalid name"));
        p = multi_rename_plan(
            &es,
            &RenameOptions {
                search: "(".into(),
                regex: true,
                ..o()
            },
            &none,
        );
        assert!(p.error.unwrap().starts_with("Search:"));
        p = multi_rename_plan(
            &[e("a", "/d")],
            &RenameOptions {
                case: RenameCase::Upper,
                ..o()
            },
            &|_| lst(&["a"]),
        );
        assert!(p.ok);
        p = multi_rename_plan(
            &ab,
            &RenameOptions {
                name: "[N]x".into(),
                ..o()
            },
            &|_| lst(&["a", "b", "bx"]),
        );
        assert_eq!(errs(&p), [None, s("Already exists")]);
    }

    #[test]
    fn multi_rename_counter_per_folder() {
        let op = RenameOptions {
            name: "[P]_[C]".into(),
            digits: 2,
            per_folder: true,
            ..o()
        };
        let es = vec![e("a.jpg", "/x/A"), e("b.jpg", "/x/B"), e("c.jpg", "/x/A")];
        let to = |p: RenamePlan| p.rows.into_iter().map(|r| r.to).collect::<Vec<_>>();
        assert_eq!(
            to(multi_rename_plan(&es, &op, &none)),
            ["A_01.jpg", "B_01.jpg", "A_02.jpg"]
        );
        let op2 = RenameOptions {
            per_folder: false,
            ..op
        };
        assert_eq!(
            to(multi_rename_plan(&es, &op2, &none)),
            ["A_01.jpg", "B_02.jpg", "A_03.jpg"]
        );
    }

    #[test]
    fn multi_rename_names_from_a_file() {
        assert_eq!(
            names_from_text("\u{feff}one.txt\r\ntwo.txt\n\n"),
            ["one.txt", "two.txt"]
        );
        let op = RenameOptions {
            names: Some(vec!["x.txt".into(), "y.txt".into()]),
            ..o()
        };
        let es = vec![e("a", "/d"), e("b", "/d"), e("c", "/d")];
        let to = |p: RenamePlan| p.rows.into_iter().map(|r| r.to).collect::<Vec<_>>();
        assert_eq!(
            to(multi_rename_plan(&es, &op, &none)),
            ["x.txt", "y.txt", "c"]
        );
        let up = RenameOptions {
            case: RenameCase::Upper,
            ..op.clone()
        };
        assert_eq!(
            to(multi_rename_plan(&es, &up, &none)),
            ["X.TXT", "Y.TXT", "C"]
        );
        let bad = RenameOptions {
            names: Some(vec![String::new(), "y".into()]),
            ..op
        };
        assert_eq!(
            multi_rename_plan(&es, &bad, &none).rows[0].error.as_deref(),
            Some("Invalid name")
        );
    }

    #[test]
    fn regex_engine_matches_js_behaviour() {
        let r = |src: &str, ic: bool, s: &str, rep: &str| {
            js_regex::Regex::new(src, ic)
                .unwrap()
                .replace_all(s, rep, true)
        };
        assert_eq!(r("(\\d+)", false, "a12b345", "<$1>"), "a<12>b<345>");
        assert_eq!(r("a|b", false, "xaby", "-"), "x--y");
        assert_eq!(r("^", false, "ab", ">"), ">ab");
        assert_eq!(r("x*", false, "abc", "-"), "-a-b-c-");
        assert_eq!(r("(a)(b)?", false, "a", "[$2|$&|$$]"), "[|a|$]");
        assert_eq!(r("[a-c]+?", false, "abcd", "X"), "XXXd");
        assert_eq!(r("(?<n>\\w)\\k<n>", false, "aabc", "<$<n>>"), "<a>bc");
        assert_eq!(r("(\\w)\\1", false, "aabb", "$1"), "ab");
        assert_eq!(r("\\bfoo\\b", true, "Foo food FOO", "x"), "x food x");
        assert_eq!(r("a(?=b)", false, "ab ac", "X"), "Xb ac");
        assert_eq!(r("[^.]+$", false, "a.b.txt", "ext"), "a.b.ext");
        assert_eq!(r("(a*)*b", false, "aaab", "X"), "X");
        // Lookbehind (JS since ES2018).
        assert_eq!(r("(?<=a)b", false, "ab cb", "X"), "aX cb");
        for bad in ["(", ")", "*a", "[a", "a{2,1}", "[z-a]"] {
            let e = js_regex::Regex::new(bad, true).unwrap_err();
            let want = format!("Invalid regular expression: /{bad}/gi: ");
            assert!(e.starts_with(&want), "{bad}: {e}");
        }
    }
}
