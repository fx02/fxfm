//! Ported from `ui/lib.mjs`: the Pack files dialog (Alt+F5) and the text-field
//! shortcut rule.

use fxfm_core::config::MacKey;
use fxfm_core::config::Modifiers;

use crate::location::{is_search_location, last_component};

/// A file or folder to pack.
#[derive(Debug, Clone, PartialEq)]
pub struct PackSource {
    pub name: String,
    pub is_dir: bool,
}

/// Default archive name: one file -> its name without the last extension, one folder -> its
/// name (a leading dot is kept: ".config" -> ".config.zip"); several entries -> the name of
/// the folder they are in, "archive" at the root. `ext` is e.g. ".zip".
pub fn pack_archive_name(entries: &[PackSource], folder_path: &str, ext: &str) -> String {
    if let [one] = entries {
        // A .gz keeps the whole file name (report.pdf.gz), as gzip does.
        if ext == ".gz" && !one.is_dir {
            return format!("{}.gz", one.name);
        }
        let stem = match one.name.rfind('.') {
            Some(dot) if !one.is_dir && dot > 0 => &one.name[..dot],
            _ => &one.name,
        };
        return format!("{stem}{ext}");
    }
    let last = last_component(folder_path);
    format!("{}{ext}", if last.is_empty() { "archive" } else { &last })
}

/// Pack formats: (id, label, extension). Only ZIP can be encrypted; GZ holds one file.
pub const PACK_FORMATS: [(&str, &str, &str); 8] = [
    ("zip", "ZIP", ".zip"),
    ("tar", "TAR", ".tar"),
    ("tgz", "TAR.GZ", ".tar.gz"),
    ("tbz2", "TAR.BZ2", ".tar.bz2"),
    ("txz", "TAR.XZ", ".tar.xz"),
    ("tzst", "TAR.ZST", ".tar.zst"),
    ("gz", "GZ (one file)", ".gz"),
    ("7z", "7Z", ".7z"),
];

const PACK_SUFFIXES: [(&str, &str); 13] = [
    (".tar.gz", "tgz"),
    (".tgz", "tgz"),
    (".tar.bz2", "tbz2"),
    (".tbz2", "tbz2"),
    (".tbz", "tbz2"),
    (".tar.xz", "txz"),
    (".txz", "txz"),
    (".tar.zst", "tzst"),
    (".tzst", "tzst"),
    (".tar", "tar"),
    (".zip", "zip"),
    (".gz", "gz"),
    (".7z", "7z"),
];

/// The pack format of an archive name by its suffix (case-insensitive), or None.
pub fn pack_format_of(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    PACK_SUFFIXES
        .iter()
        .find(|(sfx, _)| n.ends_with(sfx))
        .map(|(_, f)| *f)
}

/// `target` with its archive suffix replaced by the one of `format` (appended when it has none).
pub fn with_pack_format(target: &str, format: &str) -> String {
    let ext = PACK_FORMATS
        .iter()
        .find(|(id, _, _)| *id == format)
        .map_or(".zip", |(_, _, e)| e);
    let n = target.to_ascii_lowercase();
    let base = match PACK_SUFFIXES.iter().find(|(x, _)| n.ends_with(x)) {
        Some((sfx, _)) => &target[..target.len() - sfx.len()],
        None => target,
    };
    format!("{base}{ext}")
}

/// Folder the archive goes to (as in TC): the other panel's folder (also inside an archive or
/// on a server), unless it shows a results list; then the active panel's, and with results in
/// both, the folder of the first source (`fallback`).
pub fn pack_target_dir(active_location: &str, other_location: &str, fallback: &str) -> String {
    if !is_search_location(other_location) {
        return other_location.to_string();
    }
    if is_search_location(active_location) {
        fallback.to_string()
    } else {
        active_location.to_string()
    }
}

/// The Pack files dialog's first line.
pub fn pack_dialog_text(entries: &[PackSource]) -> String {
    match entries {
        [one] => format!("Pack \"{}\" to the archive:", one.name),
        _ => format!("Pack {} file(s) to the archive:", entries.len()),
    }
}

/// Text cursor of the target field: before ".zip" (at the end without one), as char
/// offsets: `(start, end)`.
pub fn pack_cursor(target: &str) -> (usize, usize) {
    let len = target.chars().count();
    let at = if target.to_ascii_lowercase().ends_with(".zip") {
        len - 4
    } else {
        len
    };
    (at, at)
}

/// The Pack files dialog's fields.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PackForm {
    pub target: String,
    pub encrypt: bool,
    pub password: String,
    pub repeat: String,
    /// The sources, when known (a .gz holds exactly one file).
    pub sources: Option<Vec<PackSource>>,
}

/// Why the Pack files dialog cannot be accepted yet, or None.
pub fn pack_form_error(f: &PackForm) -> Option<&'static str> {
    let target = f.target.trim();
    if target.is_empty() {
        return Some("Enter the archive name.");
    }
    let Some(format) = pack_format_of(target) else {
        return Some(
            "The name must end in .zip, .tar, .tar.gz, .tgz, .tar.bz2, .tar.xz, .tar.zst, .gz or .7z.",
        );
    };
    if f.encrypt && format != "zip" {
        return Some("Only ZIP archives can have a password.");
    }
    if format == "gz" {
        if let Some(s) = &f.sources {
            if s.len() != 1 || s[0].is_dir {
                return Some("A .gz file holds exactly one file; choose another format.");
            }
        }
    }
    if f.encrypt && f.password.is_empty() {
        return Some("Enter a password.");
    }
    if f.encrypt && f.password != f.repeat {
        return Some("The passwords do not match.");
    }
    None
}

/// Status line after packing `done` items into / adding them to `target`.
pub fn packed_text(done: usize, target: &str, add: bool) -> String {
    let name = last_component(target);
    if add {
        format!("Added {done} item(s) to {name}")
    } else {
        format!("Packed {done} file(s) into {name}")
    }
}

/// The key of a keyboard event, as far as [`text_edit_key`] needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct TextKey<'a> {
    /// Command is held.
    pub meta: bool,
    /// The physical key code, e.g. "KeyA".
    pub code: &'a str,
}

/// Command+A/C/V/X/Z in a text field while Command acts as Alt or Ctrl: left to the field
/// (select all, copy, paste, cut, undo) instead of becoming a TC command.
pub fn text_edit_key(e: &TextKey, map: &Modifiers) -> bool {
    let command_mapped = map.alt == MacKey::Command || map.ctrl == MacKey::Command;
    e.meta && command_mapped && ["KeyA", "KeyC", "KeyV", "KeyX", "KeyZ"].contains(&e.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::SEARCH_LOCATION;

    fn f(name: &str) -> PackSource {
        PackSource {
            name: name.into(),
            is_dir: false,
        }
    }
    fn d(name: &str) -> PackSource {
        PackSource {
            name: name.into(),
            is_dir: true,
        }
    }

    #[test]
    fn archive_name_one_entry_several_root() {
        let n = |e: &[PackSource], p: &str| pack_archive_name(e, p, ".zip");
        assert_eq!(n(&[f("report.pdf")], "/Users/x"), "report.zip");
        assert_eq!(n(&[f("archive.tar.gz")], "/Users/x"), "archive.tar.zip");
        assert_eq!(n(&[f("README")], "/Users/x"), "README.zip");
        assert_eq!(n(&[f(".config")], "/Users/x"), ".config.zip");
        assert_eq!(n(&[f(".bash.rc")], "/Users/x"), ".bash.zip");
        assert_eq!(n(&[d("site")], "/Users/x"), "site.zip");
        assert_eq!(n(&[d("v1.2")], "/Users/x"), "v1.2.zip");
        let three = [f("a.txt"), d("b"), f("c.md")];
        assert_eq!(n(&three, "/Users/x/Projects/web"), "web.zip");
        assert_eq!(n(&three, "/Users/x/Projects/web/"), "web.zip");
        assert_eq!(n(&three, "/"), "archive.zip");
    }

    #[test]
    fn target_dir_the_other_panel() {
        assert_eq!(pack_target_dir("/a", "/b", "/"), "/b");
        assert_eq!(
            pack_target_dir("/a", "sftp://web/var", "/"),
            "sftp://web/var"
        );
        assert_eq!(
            pack_target_dir("/a", "/b/x.zip/inner", "/"),
            "/b/x.zip/inner"
        );
        assert_eq!(
            pack_target_dir(SEARCH_LOCATION, SEARCH_LOCATION, "/c"),
            "/c"
        );
        // A results list in the other panel is no target folder.
        assert_eq!(pack_target_dir("/a", SEARCH_LOCATION, "/"), "/a");
    }

    #[test]
    fn dialog_text_and_cursor() {
        assert_eq!(
            pack_dialog_text(&[f("site")]),
            "Pack \"site\" to the archive:"
        );
        assert_eq!(
            pack_dialog_text(&[f("a"), f("b")]),
            "Pack 2 file(s) to the archive:"
        );
        assert_eq!(pack_cursor("/b/site.zip"), (7, 7));
        assert_eq!(pack_cursor("/b/site"), (7, 7));
    }

    #[test]
    fn form_error_basic() {
        let ok = PackForm {
            target: "/b/a.zip".into(),
            ..Default::default()
        };
        assert_eq!(pack_form_error(&ok), None);
        let with = |f: &dyn Fn(&mut PackForm)| {
            let mut x = ok.clone();
            f(&mut x);
            pack_form_error(&x)
        };
        assert_eq!(
            with(&|x| x.target = "  ".into()),
            Some("Enter the archive name.")
        );
        assert_eq!(with(&|x| x.encrypt = true), Some("Enter a password."));
        assert_eq!(
            with(&|x| {
                x.encrypt = true;
                x.password = "x".into();
                x.repeat = "y".into();
            }),
            Some("The passwords do not match.")
        );
        assert_eq!(
            with(&|x| {
                x.encrypt = true;
                x.password = "x".into();
                x.repeat = "x".into();
            }),
            None
        );
    }

    #[test]
    fn packed_text_lines() {
        assert_eq!(
            packed_text(3, "/b/web.zip", false),
            "Packed 3 file(s) into web.zip"
        );
        assert_eq!(packed_text(2, "/x/a.zip", true), "Added 2 item(s) to a.zip");
    }

    #[test]
    fn pack_formats_names_suffixes_and_form_checks() {
        assert_eq!(
            pack_archive_name(&[f("report.pdf")], "/x", ".tar.gz"),
            "report.tar.gz"
        );
        assert_eq!(
            pack_archive_name(&[f("report.pdf")], "/x", ".gz"),
            "report.pdf.gz"
        );
        assert_eq!(pack_format_of("a.TGZ"), Some("tgz"));
        assert_eq!(pack_format_of("a.tar.gz"), Some("tgz"));
        assert_eq!(pack_format_of("a.gz"), Some("gz"));
        assert_eq!(pack_format_of("a.rar"), None);
        assert_eq!(pack_format_of("x.tar.xz"), Some("txz"));
        assert_eq!(with_pack_format("/x/site.zip", "7z"), "/x/site.7z");
        assert_eq!(with_pack_format("/x/site.tar.gz", "tar"), "/x/site.tar");
        assert_eq!(with_pack_format("/x/site", "zip"), "/x/site.zip");
        assert_eq!(with_pack_format("/x/a.tar.bz2", "zip"), "/x/a.zip");
        let t = |target: &str| PackForm {
            target: target.into(),
            ..Default::default()
        };
        assert_eq!(
            pack_form_error(&t("a.rar")),
            Some("The name must end in .zip, .tar, .tar.gz, .tgz, .tar.bz2, .tar.xz, .tar.zst, .gz or .7z.")
        );
        let tar = PackForm {
            encrypt: true,
            password: "x".into(),
            repeat: "x".into(),
            ..t("a.tar")
        };
        assert_eq!(
            pack_form_error(&tar),
            Some("Only ZIP archives can have a password.")
        );
        let two = PackForm {
            sources: Some(vec![f("a"), f("b")]),
            ..t("a.gz")
        };
        assert!(pack_form_error(&two).unwrap().contains("exactly one file"));
        let one = PackForm {
            sources: Some(vec![f("a")]),
            ..t("a.gz")
        };
        assert_eq!(pack_form_error(&one), None);
    }

    #[test]
    fn text_edit_key_with_command_mapped() {
        let cmd_ctrl = Modifiers {
            alt: MacKey::Option,
            ctrl: MacKey::Command,
        };
        let k = |code, meta| TextKey { meta, code };
        assert!(text_edit_key(&k("KeyA", true), &cmd_ctrl));
        assert!(text_edit_key(&k("KeyZ", true), &cmd_ctrl));
        assert!(!text_edit_key(&k("KeyD", true), &cmd_ctrl));
        assert!(!text_edit_key(&k("KeyA", false), &cmd_ctrl));
        // With Command unmapped Cmd+A is not a TC combo anyway (Cmd+A).
        assert!(!text_edit_key(&k("KeyA", true), &Modifiers::default()));
    }
}
