//! Text folding shared by masks, quick search and sorting (JS `normalize("NFC")`,
//! `toLowerCase()` and accent-insensitive collation).

use unicode_normalization::char::{decompose_canonical, is_combining_mark};
use unicode_normalization::UnicodeNormalization;

/// Unicode NFC (a macOS file name may be stored decomposed).
pub fn nfc(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    s.nfc().collect()
}

/// NFC and lower case: how names are compared everywhere (JS `normalize("NFC").toLowerCase()`).
pub fn fold(s: &str) -> String {
    nfc(s).to_lowercase()
}

/// The letter without its marks (for sorting): "č" -> "c". Characters without a canonical
/// decomposition stay.
pub fn strip_marks(c: char) -> char {
    let mut base = None;
    decompose_canonical(c, |d| {
        if base.is_none() && !is_combining_mark(d) {
            base = Some(d);
        }
    });
    base.unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nfc_fold_and_marks() {
        assert_eq!(nfc("c\u{30c}"), "č");
        assert_eq!(nfc("\u{1100}\u{1161}"), "가");
        // Marks reordered by combining class, then composed; Hangul syllables.
        assert_eq!(nfc("e\u{323}\u{302}"), "\u{1EC7}");
        assert_eq!(nfc("e\u{302}\u{323}"), "\u{1EC7}");
        assert_eq!(nfc("\u{1112}\u{1161}\u{11AB}"), "한");
        assert_eq!(fold("C\u{30c}A"), "ča");
        assert_eq!(strip_marks('č'), 'c');
        assert_eq!(strip_marks('Ǻ'), 'A');
        assert_eq!(strip_marks('x'), 'x');
        assert_eq!(strip_marks('\u{301}'), '\u{301}');
    }
}
