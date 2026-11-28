//! Content search (Alt+F7 "Containing text"): does a file contain a piece of text?
//!
//! The file is read in blocks; each block overlaps the previous one by more than the text's
//! length, so a match across a block boundary is still found. Bytes are read as UTF-8 (invalid
//! sequences become U+FFFD, so binary files are searched too) and, with [`TextOptions::utf16`],
//! also as UTF-16 (little and big endian), as TC's Find text can. Whole words only takes a match
//! that has no letter, digit or `_` right before or after it.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK: usize = 256 * 1024;

/// TC's Find text options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextOptions {
    pub case_sensitive: bool,
    pub whole_words: bool,
    /// Also look for the text in UTF-16 (LE and BE).
    pub utf16: bool,
}

/// The text to look for, folded once.
#[derive(Debug, Clone)]
pub struct Needle {
    text: String,
    opts: TextOptions,
    /// Bytes kept from the end of one block for the next (covers any match, in UTF-8 or UTF-16,
    /// and a split character; even, so UTF-16 pairs stay whole).
    overlap: usize,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Needle {
    /// None for empty text.
    pub fn new(text: &str, opts: TextOptions) -> Option<Needle> {
        if text.is_empty() {
            return None;
        }
        let text = if opts.case_sensitive {
            text.to_string()
        } else {
            text.to_lowercase()
        };
        // Lower-casing can change a character's length (up to 3x in UTF-8), UTF-16 doubles
        // ASCII: stay generous.
        let overlap = (text.len() * 4 + 8) & !1;
        Some(Needle {
            text,
            opts,
            overlap,
        })
    }

    /// Whether `hay` holds the text (folded as needed; whole words checked). `start` / `end`:
    /// `hay` begins / ends where the file does; elsewhere its edge cuts the text, so a match
    /// touching that edge is no whole word yet (the overlap shows it again with its neighbour).
    fn in_text(&self, hay: &str, start: bool, end: bool) -> bool {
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
        assert!(Needle::new("", TextOptions::default()).is_none());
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
            &Needle::new(text, opts).unwrap(),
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
}
