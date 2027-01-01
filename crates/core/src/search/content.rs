//! Content search (Alt+F7 "Containing text"): does a file contain a piece of text?
//!
//! The file is read in blocks; each block overlaps the previous one by more than the text's
//! length, so a match across a block boundary is still found. Bytes are read as UTF-8 (invalid
//! sequences become U+FFFD, so binary files are searched too) and, with [`TextOptions::utf16`],
//! also as UTF-16 (little and big endian), as TC's Find text can. Whole words only takes a match
//! that has no letter, digit or `_` right before or after it. With [`TextOptions::regex`] the
//! text is a regular expression; a match must then fit in [`REGEX_SPAN`] bytes, since the
//! blocks overlap only by that much.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK: usize = 256 * 1024;
/// Longest match of a regular expression found across a block seam, in bytes.
pub const REGEX_SPAN: usize = 4096;
/// Distance a regex match must keep from a cut block edge (in bytes of the decoded text):
/// lookarounds, `\b`, `^`/`$` and a character split by the cut all see the edge as the
/// text's end, so a match that close could be false. The overlap brings it back whole.
const REGEX_MARGIN: usize = 64;

/// TC's Find text options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextOptions {
    pub case_sensitive: bool,
    pub whole_words: bool,
    /// Also look for the text in UTF-16 (LE and BE).
    pub utf16: bool,
    /// The text is a regular expression (TC's RegEx).
    pub regex: bool,
}

/// The text to look for, folded once.
#[derive(Debug, Clone)]
pub struct Needle {
    text: String,
    opts: TextOptions,
    /// The compiled expression of a regex search (case folding is in it).
    re: Option<fancy_regex::Regex>,
    /// Bytes kept from the end of one block for the next (covers any match, in UTF-8 or UTF-16,
    /// and a split character; even, so UTF-16 pairs stay whole).
    overlap: usize,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Needle {
    /// None for empty text; an error for a regular expression that does not compile.
    pub fn new(text: &str, opts: TextOptions) -> Result<Option<Needle>, String> {
        if text.is_empty() {
            return Ok(None);
        }
        if opts.regex {
            // `^` and `$` mark each line, as in TC; case folding as an inline flag too, since
            // fancy-regex 0.14's builder option breaks `\b` (`\bzurich\b` never matched).
            let flags = if opts.case_sensitive { "(?m)" } else { "(?mi)" };
            // An error is reported for the text as typed (positions without the prefix).
            let re = fancy_regex::Regex::new(&format!("{flags}{text}")).map_err(|e| {
                let typed = fancy_regex::Regex::new(text).err().unwrap_or(e);
                format!("Invalid regular expression: {typed}")
            })?;
            return Ok(Some(Needle {
                text: text.to_string(),
                opts,
                re: Some(re),
                // A UTF-16 decoded margin can take up to twice its bytes in the file.
                overlap: REGEX_SPAN + 4 * REGEX_MARGIN,
            }));
        }
        let text = if opts.case_sensitive {
            text.to_string()
        } else {
            text.to_lowercase()
        };
        // Lower-casing can change a character's length (up to 3x in UTF-8), UTF-16 doubles
        // ASCII: stay generous.
        let overlap = (text.len() * 4 + 8) & !1;
        Ok(Some(Needle {
            text,
            opts,
            re: None,
            overlap,
        }))
    }

    /// Whether `hay` holds the text (folded as needed; whole words checked). `start` / `end`:
    /// `hay` begins / ends where the file does; elsewhere its edge cuts the text, so a match
    /// touching that edge is no whole word yet (the overlap shows it again with its neighbour).
    fn in_text(&self, hay: &str, start: bool, end: bool) -> bool {
        if let Some(re) = &self.re {
            // Windows line ends: `$` matches only before `\n`.
            let unix;
            let hay = if hay.contains('\r') {
                unix = hay.replace("\r\n", "\n");
                unix.as_str()
            } else {
                hay
            };
            let whole = |at: usize, len: usize| {
                let before = hay[..at].chars().next_back();
                let after = hay[at + len..].chars().next();
                before.map_or(start, |c| !is_word(c)) && after.map_or(end, |c| !is_word(c))
            };
            // A match near a cut edge may be false or only part of one (see REGEX_MARGIN).
            // A failed match (backtracking limit) counts as none.
            return re.find_iter(hay).map_while(Result::ok).any(|m| {
                (start || m.start() >= REGEX_MARGIN)
                    && (end || m.end() + REGEX_MARGIN <= hay.len())
                    && (!self.opts.whole_words || whole(m.start(), m.end() - m.start()))
            });
        }
        let folded;
        let hay = if self.opts.case_sensitive {
            hay
        } else {
            folded = hay.to_lowercase();
            &folded
        };
        if !self.opts.whole_words {
            return hay.contains(self.text.as_str());
        }
        hay.match_indices(self.text.as_str()).any(|(at, m)| {
            let before = hay[..at].chars().next_back();
            let after = hay[at + m.len()..].chars().next();
            let left = before.map_or(start, |c| !is_word(c));
            let right = after.map_or(end, |c| !is_word(c));
            left && right
        })
    }

    fn found_in(&self, bytes: &[u8], start: bool, end: bool) -> bool {
        if self.in_text(&String::from_utf8_lossy(bytes), start, end) {
            return true;
        }
        if !self.opts.utf16 {
            return false;
        }
        // The block may start on either byte of a UTF-16 unit: both alignments, both orders.
        (0..2).any(|skip| {
            let (pairs, _) = bytes[skip.min(bytes.len())..].as_chunks::<2>();
            let le: Vec<u16> = pairs.iter().map(|p| u16::from_le_bytes(*p)).collect();
            let be: Vec<u16> = pairs.iter().map(|p| u16::from_be_bytes(*p)).collect();
            // A skipped first byte is no file start.
            let start = start && skip == 0;
            self.in_text(&String::from_utf16_lossy(&le), start, end)
                || self.in_text(&String::from_utf16_lossy(&be), start, end)
        })
    }
}

/// Whether the file at `path` contains `needle`. Stops early (false) when `cancel` is set.
pub fn file_contains(path: &Path, needle: &Needle, cancel: &AtomicBool) -> io::Result<bool> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; BLOCK + needle.overlap];
    let mut kept = 0usize;
    // File offset of `buf[0]`.
    let mut at = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = match f.read(&mut buf[kept..]) {
            // The end: the kept tail once more, now known to end the file.
            Ok(0) => return Ok(kept > 0 && needle.found_in(&buf[..kept], at == 0, true)),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let end = kept + n;
        if needle.found_in(&buf[..end], at == 0, false) {
            return Ok(true);
        }
        kept = needle.overlap.min(end);
        at += (end - kept) as u64;
        buf.copy_within(end - kept..end, 0);
    }
}

/// Reads the entries of archive `archive` (inner paths in `inners`, files only) and tells,
/// for each one that could be read, whether its content contains `needle`. They are taken out
/// to a temp folder, read and removed again; entries that cannot be taken out (encrypted,
/// damaged) are not in the result.
pub fn archive_entries_containing(
    archive: &Path,
    kind: crate::archive::ArchiveKind,
    inners: &[String],
    needle: &Needle,
    cancel: &AtomicBool,
) -> Vec<(String, bool)> {
    use crate::ops::{ConflictAnswer, ConflictInfo, ErrorAnswer, OpObserver, Progress};
    use std::collections::HashSet;
    /// Skips failed entries and remembers them: a partly written file is not read.
    struct Quiet<'a>(&'a AtomicBool, std::sync::Mutex<Vec<String>>);
    impl OpObserver for Quiet<'_> {
        fn progress(&self, _p: &Progress) {}
        fn conflict(&self, _c: &ConflictInfo) -> ConflictAnswer {
            ConflictAnswer::Overwrite
        }
        fn error(&self, path: &str, _msg: &str) -> ErrorAnswer {
            self.1
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(path.to_string());
            ErrorAnswer::Skip
        }
        fn is_cancelled(&self) -> bool {
            self.0.load(Ordering::Relaxed)
        }
    }
    // Extraction puts each item under its own name, so same-named entries of different
    // folders go in separate rounds.
    // shortcut: each round is one pass over the archive (a solid RAR/7z is unpacked again per
    // round); extract into one tree with relative paths if many duplicate names show up.
    let base = |i: &str| i.rsplit('/').next().unwrap_or(i).to_string();
    let mut rounds: Vec<(HashSet<String>, Vec<String>)> = Vec::new();
    for inner in inners {
        let b = base(inner);
        match rounds.iter_mut().find(|(names, _)| !names.contains(&b)) {
            Some((names, items)) => {
                names.insert(b);
                items.push(inner.clone());
            }
            None => rounds.push((HashSet::from([b]), vec![inner.clone()])),
        }
    }
    let mut read = Vec::new();
    for (_, round) in rounds {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(dir) = tempfile::tempdir() else {
            break;
        };
        let obs = Quiet(cancel, Default::default());
        // A whole-archive error (a password asked) leaves this round unread: what was written
        // before it may be partial.
        if crate::archive::read::extract(archive, kind, &round, dir.path(), None, &obs).is_err() {
            continue;
        }
        let failed = obs.1.into_inner().unwrap_or_default();
        for inner in round {
            // Base names are unique within a round, whatever form the error path has.
            if failed.iter().any(|f| base(f) == base(&inner)) {
                continue;
            }
            let p = dir.path().join(base(&inner));
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                continue;
            }
            if let Ok(has) = file_contains(&p, needle, cancel) {
                read.push((inner, has));
            }
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn has(content: &[u8], text: &str, case: bool) -> bool {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        fs::write(&p, content).unwrap();
        file_contains(
            &p,
            &Needle::new(
                text,
                TextOptions {
                    case_sensitive: case,
                    ..TextOptions::default()
                },
            )
            .unwrap()
            .unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn finds_text_with_or_without_case() {
        assert!(has(b"Hello World", "world", false));
        assert!(!has(b"Hello World", "world", true));
        assert!(has(b"Hello World", "World", true));
        assert!(!has(b"Hello", "bye", false));
        assert!(has("Čevapi i ŠLJIVE".as_bytes(), "šljive", false));
        assert!(!has("Čevapi i ŠLJIVE".as_bytes(), "šljive", true));
        assert!(Needle::new("", TextOptions::default()).unwrap().is_none());
    }

    #[test]
    fn a_match_across_a_block_boundary_is_found() {
        for shift in [0usize, 1, 2, 3, 7] {
            let mut data = vec![b'x'; BLOCK - shift];
            data.extend_from_slice("Ključna riječ".as_bytes());
            data.extend(vec![b'y'; 1000]);
            assert!(has(&data, "ključna RIJEČ", false), "shift {shift}");
        }
        // Far past the first block, and with nothing there.
        let mut data = vec![b'a'; BLOCK * 3 + 17];
        data.extend_from_slice(b"needle");
        assert!(has(&data, "needle", true));
        assert!(!has(&vec![b'a'; BLOCK * 2], "needle", true));
    }

    #[test]
    fn binary_files_are_searched_and_cancel_stops() {
        let mut data = vec![0u8, 255, 254, 1, 2];
        data.extend_from_slice(b"PK marker");
        data.extend([0xC3u8, 0x28]);
        assert!(has(&data, "marker", false));
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        fs::write(&p, b"abc").unwrap();
        let n = Needle::new(
            "abc",
            TextOptions {
                case_sensitive: true,
                ..TextOptions::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(!file_contains(&p, &n, &AtomicBool::new(true)).unwrap());
        assert!(file_contains(&t.path().join("missing"), &n, &AtomicBool::new(false)).is_err());
    }

    fn with(content: &[u8], text: &str, opts: TextOptions) -> bool {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        fs::write(&p, content).unwrap();
        file_contains(
            &p,
            &Needle::new(text, opts).unwrap().unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    #[test]
    fn whole_words_only() {
        let w = TextOptions {
            whole_words: true,
            ..TextOptions::default()
        };
        assert!(with(b"call the main() now", "main", w));
        assert!(!with(b"remainder", "main", w));
        assert!(!with(b"main_loop", "main", w));
        assert!(with(b"x = Main;", "main", w), "case folded first");
        assert!(with("čaša, kava".as_bytes(), "kava", w));
        assert!(!with("kavana".as_bytes(), "kava", w));
    }

    #[test]
    fn whole_words_across_a_block_seam_need_the_real_neighbour() {
        let w = TextOptions {
            whole_words: true,
            ..TextOptions::default()
        };
        // "main" ends the first block, "x" starts the second: "mainx" is no whole word.
        let mut data = vec![b' '; BLOCK - 4];
        data.extend_from_slice(b"mainx rest");
        assert!(!with(&data, "main", w));
        // The same word followed by a space across the seam is one.
        let mut data = vec![b' '; BLOCK - 4];
        data.extend_from_slice(b"main rest");
        assert!(with(&data, "main", w));
        // At the very start and the very end of a file.
        assert!(with(b"main", "main", w));
        assert!(with(b"x main", "main", w));
    }

    #[test]
    fn utf16_files_are_matched_on_request() {
        let le: Vec<u8> = "\u{feff}Hello Wörld"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let be: Vec<u8> = "Hello Wörld"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let u = TextOptions {
            utf16: true,
            ..TextOptions::default()
        };
        assert!(
            !with(&le, "wörld", TextOptions::default()),
            "not without the option"
        );
        assert!(with(&le, "wörld", u));
        assert!(with(&be, "WÖRLD", u));
        // An odd start in the file (one stray byte) still finds it.
        let mut odd = vec![0u8];
        odd.extend(&le);
        assert!(with(&odd, "hello", u));
        // Across a block boundary.
        let mut big = vec![b'x'; BLOCK - 3];
        big.extend("needle here".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(with(&big, "needle", u));
    }

    #[test]
    fn regular_expressions() {
        let r = TextOptions {
            regex: true,
            ..TextOptions::default()
        };
        assert!(with(b"error 404 here", r"\d{3}", r));
        assert!(!with(b"error here", r"\d{3}", r));
        assert!(with(b"Version: 2.14", r"^version:\s+\d", r), "case folded");
        assert!(with(b"first\nVersion: 2", r"^version: \d$", r), "per line");
        assert!(!with(b"my version: 2", r"^version", r));
        // A block that starts or ends mid-line is no line start or end.
        // (The last block re-reads the final REGEX_SPAN bytes, from mid-line here.)
        let mut seam = vec![b'x'; BLOCK];
        seam.extend_from_slice(b"version: 1");
        seam.extend(vec![b'y'; REGEX_SPAN - 10]);
        assert!(!with(&seam, r"^version", r));
        let mut cut = vec![b'x'; BLOCK + REGEX_SPAN];
        cut.extend_from_slice(b"x tail");
        assert!(!with(&cut, r"x$", r));
        assert!(with(&cut, r"tail$", r));
        let cs = TextOptions {
            case_sensitive: true,
            ..r
        };
        assert!(!with(b"Version: 2.14", r"^version", cs));
        let w = TextOptions {
            whole_words: true,
            ..r
        };
        assert!(with(b"call main() now", "ma.n", w));
        assert!(!with(b"remainder", "ma.n", w));
        // Across a block seam, and in UTF-16.
        let mut data = vec![b'x'; BLOCK - 3];
        data.extend_from_slice(b" id=12345 ");
        assert!(with(&data, r"id=\d+", r));
        let le: Vec<u8> = "abc key=7"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let ru = TextOptions { utf16: true, ..r };
        assert!(with(&le, r"key=\d", ru));
        assert!(!with(&le, r"key=\d", r));
        let bad = Needle::new("(unclosed", r).unwrap_err();
        assert!(bad.starts_with("Invalid regular expression"), "{bad}");
        assert!(
            !bad.contains("(?m)"),
            "the error shows the text as typed: {bad}"
        );
    }

    #[test]
    fn regex_seams_give_no_false_matches() {
        let r = TextOptions {
            regex: true,
            ..TextOptions::default()
        };
        let overlap = Needle::new("x", r).unwrap().unwrap().overlap;
        // The first read is BLOCK + overlap bytes; the last block re-reads from BLOCK.
        let first = BLOCK + overlap;
        // "foob|ar": the cut must not make "foo" look unfollowed by "bar".
        let mut data = vec![b' '; first - 4];
        data.extend_from_slice(b"foobar");
        data.extend(vec![b' '; 100]);
        assert!(!with(&data, "foo(?!bar)", r));
        assert!(with(&data, "foo(?=bar)", r));
        // A cut inside "ü": the half character is no word boundary.
        let mut data = vec![b' '; BLOCK - 2];
        data.extend_from_slice("Zürich".as_bytes());
        data.resize(first, b' ');
        assert!(!with(&data, r"\brich\b", r));
        assert!(with(&data, r"\bzürich\b", r));
        // Windows line ends.
        assert!(with(b"name: a\r\nsize: 12\r\n", r"^size: \d+$", r));
    }
    #[test]
    fn archive_entries_are_searched_inside() {
        use crate::archive::{testutil::build, ArchiveKind};
        let t = tempfile::tempdir().unwrap();
        let z = t.path().join("a.zip");
        build(
            ArchiveKind::Zip,
            &z,
            &[
                ("d/yes.txt", Some(b"has needle here")),
                ("no.txt", Some(b"nothing")),
                ("e/yes.txt", Some(b"no")),
            ],
        );
        let n = Needle::new("needle", TextOptions::default())
            .unwrap()
            .unwrap();
        let found = archive_entries_containing(
            &z,
            ArchiveKind::Zip,
            &["d/yes.txt".into(), "no.txt".into(), "e/yes.txt".into()],
            &n,
            &AtomicBool::new(false),
        );
        let has: Vec<&str> = found
            .iter()
            .filter(|(_, h)| *h)
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(has, ["d/yes.txt"]);
        assert_eq!(found.len(), 3);
    }
}
