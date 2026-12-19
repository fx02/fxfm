//! Ported from `ui/lib.mjs`: the command line (`cd`) and caret keys of text fields.

use crate::location::is_remote;

/// `cd X` -> location (case-insensitive, trimmed, `~` expanded, schemes untouched) or None.
pub fn parse_cd(command: &str, home: &str) -> Option<String> {
    let c = command.trim();
    if !c.get(..2)?.eq_ignore_ascii_case("cd") {
        return None;
    }
    let rest = &c[2..];
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let x = rest.trim();
    if x.is_empty() {
        return None;
    }
    if is_remote(x) {
        return Some(x.to_string());
    }
    if x == "~" {
        return Some(home.to_string());
    }
    if let Some(r) = x.strip_prefix("~/") {
        return Some(format!("{}/{r}", home.trim_end_matches('/')));
    }
    Some(x.to_string())
}

/// A text field's selection; `backward` when the caret is at `start`. Offsets are in chars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub start: usize,
    pub end: usize,
    pub backward: bool,
}

/// Modifier keys held with a caret key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaretMods {
    pub alt: bool,
    pub cmd: bool,
    pub shift: bool,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Caret keys of the Mac in a one-line text field, for every field in fxfm (rename,
/// questions, the command line, Find files): Home/End (Fn+←/→) and Cmd+←/→ go to the
/// start/end, Option+←/→ one word left/right; Shift extends the selection. Returns the new
/// selection, or None for any other key. Offsets count chars (the JS counts UTF-16 units).
pub fn caret_move(value: &str, sel: Selection, key: &str, mods: CaretMods) -> Option<Selection> {
    let CaretMods { alt, cmd, shift } = mods;
    let (left, line) = match key {
        "Home" | "End" => (key == "Home", true),
        "ArrowLeft" | "ArrowRight" if alt || cmd => (key == "ArrowLeft", cmd),
        _ => return None,
    };
    let chars: Vec<char> = value.chars().collect();
    let anchor = if sel.backward { sel.end } else { sel.start };
    let focus = if sel.backward { sel.start } else { sel.end };
    // Without Shift a selection collapses on the side the caret moves to, then moves.
    let mut pos = if shift {
        focus
    } else if left {
        sel.start
    } else {
        sel.end
    };
    if line {
        pos = if left { 0 } else { chars.len() };
    } else if left {
        while pos > 0 && !word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && word_char(chars[pos - 1]) {
            pos -= 1;
        }
    } else {
        while pos < chars.len() && !word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && word_char(chars[pos]) {
            pos += 1;
        }
    }
    if !shift {
        return Some(Selection {
            start: pos,
            end: pos,
            backward: false,
        });
    }
    Some(if pos < anchor {
        Selection {
            start: pos,
            end: anchor,
            backward: true,
        }
    } else {
        Selection {
            start: anchor,
            end: pos,
            backward: false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cd_mirrors_core() {
        let home = "/Users/x";
        assert_eq!(
            parse_cd("cd ~/Downloads", home).as_deref(),
            Some("/Users/x/Downloads")
        );
        assert_eq!(parse_cd("CD /tmp ", home).as_deref(), Some("/tmp"));
        assert_eq!(
            parse_cd("cd sftp://web-1/var/www", home).as_deref(),
            Some("sftp://web-1/var/www")
        );
        assert_eq!(parse_cd("ls", home), None);
        assert_eq!(parse_cd("cdx /tmp", home), None);
        assert_eq!(parse_cd("cd ~", home).as_deref(), Some("/Users/x"));
        assert_eq!(parse_cd("cd", home), None);
        assert_eq!(parse_cd("cd   ", home), None);
        assert_eq!(parse_cd("  cd\t/a b", home).as_deref(), Some("/a b"));
    }

    fn at(n: usize) -> Selection {
        Selection {
            start: n,
            end: n,
            backward: false,
        }
    }
    fn sel(start: usize, end: usize, backward: bool) -> Selection {
        Selection {
            start,
            end,
            backward,
        }
    }
    const NONE: CaretMods = CaretMods {
        alt: false,
        cmd: false,
        shift: false,
    };
    const ALT: CaretMods = CaretMods {
        alt: true,
        cmd: false,
        shift: false,
    };
    const CMD: CaretMods = CaretMods {
        alt: false,
        cmd: true,
        shift: false,
    };
    const SHIFT: CaretMods = CaretMods {
        alt: false,
        cmd: false,
        shift: true,
    };
    const ALT_SHIFT: CaretMods = CaretMods {
        alt: true,
        cmd: false,
        shift: true,
    };

    #[test]
    fn caret_move_keys() {
        let v = "report final.v2.txt";
        let n = v.chars().count();
        assert_eq!(caret_move(v, at(8), "Home", NONE), Some(at(0)));
        assert_eq!(caret_move(v, at(3), "End", NONE), Some(at(n)));
        assert_eq!(caret_move(v, at(3), "ArrowRight", CMD), Some(at(n)));
        assert_eq!(caret_move(v, at(9), "ArrowLeft", ALT), Some(at(7)));
        assert_eq!(caret_move(v, at(7), "ArrowLeft", ALT), Some(at(0)));
        assert_eq!(caret_move(v, at(0), "ArrowRight", ALT), Some(at(6)));
        assert_eq!(caret_move(v, at(6), "ArrowRight", ALT), Some(at(12)));
        assert_eq!(
            caret_move("čaša žlica", at(10), "ArrowLeft", ALT),
            Some(at(5))
        );
        // Shift extends from the anchor; going back past it flips the direction.
        assert_eq!(caret_move(v, at(6), "End", SHIFT), Some(sel(6, n, false)));
        assert_eq!(caret_move(v, at(6), "Home", SHIFT), Some(sel(0, 6, true)));
        assert_eq!(
            caret_move(v, sel(2, 6, false), "ArrowLeft", ALT_SHIFT),
            Some(sel(0, 2, true))
        );
        // A selection collapses on the side the caret goes to.
        assert_eq!(
            caret_move(v, sel(7, 12, false), "ArrowLeft", ALT),
            Some(at(0))
        );
        assert_eq!(
            caret_move(v, sel(7, 12, false), "ArrowRight", ALT),
            Some(at(15))
        );
        assert_eq!(caret_move(v, at(3), "ArrowLeft", NONE), None);
        assert_eq!(caret_move(v, at(3), "a", ALT), None);
    }
}
