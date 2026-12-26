//! Options → Fonts: the font families installed here (AppKit on macOS, fontconfig on Linux),
//! which of them are fixed-pitch, and installing a font file for the user.

use std::path::{Path, PathBuf};

/// Font families whose letters all have one width, sorted; Menlo first when present.
pub fn fixed_fonts() -> Vec<String> {
    let mut v = native::families();
    v.sort_by_key(|f| (f.as_str() != "Menlo", f.to_lowercase()));
    v.dedup();
    v
}

/// Every font family, sorted case-insensitively, without duplicates.
pub fn all_fonts() -> Vec<String> {
    let mut v = native::all_families();
    v.sort_by_key(|f| f.to_lowercase());
    v.dedup();
    v
}

/// Font file extensions fxfm installs.
pub const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

/// The folder the system looks for the user's own fonts in.
pub fn user_font_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Fonts")
    } else {
        home.join(".local/share/fonts")
    })
}

/// Copies the font file `src` into `dir` (created when missing) and returns the new path.
/// An existing file of that name is an error, never replaced.
pub fn install_font(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    if !FONT_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!(
            "Not a font file (.ttf, .otf, .ttc or .otc): {}",
            src.display()
        ));
    }
    let name = src.file_name().ok_or("No file name")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let dest = dir.join(name);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => {
                format!("{} is already installed", Path::new(name).display())
            }
            _ => format!("Cannot write {}: {e}", dest.display()),
        })?;
    let copied = std::fs::File::open(src).and_then(|mut f| std::io::copy(&mut f, &mut out));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&dest);
        return Err(format!("Cannot copy {}: {e}", src.display()));
    }
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("fc-cache")
        .arg("-f")
        .arg(dir)
        .status();
    Ok(dest)
}

#[cfg(target_os = "macos")]
mod native {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSFont, NSFontManager, NSFontTraitMask};

    /// AppKit's font manager lives on the main thread (call it there).
    pub fn families() -> Vec<String> {
        let Some(mtm) = MainThreadMarker::new() else {
            return vec!["Menlo".into()];
        };
        let fm = NSFontManager::sharedFontManager(mtm);
        let Some(names) = fm.availableFontNamesWithTraits(NSFontTraitMask::FixedPitchFontMask)
        else {
            return vec!["Menlo".into()];
        };
        names
            .iter()
            .filter_map(|n| NSFont::fontWithName_size(&n, 12.0))
            .filter(|f| f.isFixedPitch())
            .filter_map(|f| f.familyName().map(|s| s.to_string()))
            // Hidden system fonts start with a dot.
            .filter(|f| !f.starts_with('.'))
            .collect()
    }

    pub fn all_families() -> Vec<String> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Vec::new();
        };
        NSFontManager::sharedFontManager(mtm)
            .availableFontFamilies()
            .iter()
            .map(|f| f.to_string())
            .filter(|f| !f.starts_with('.'))
            .collect()
    }
}

/// Families from `fc-list : family` output: one font per line, a family's names comma-separated
/// (the first is the family), hidden ones (starting with a dot) left out.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn fc_families(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.split(',').next())
        .map(|f| f.trim().replace('\\', ""))
        .filter(|f| !f.is_empty() && !f.starts_with('.'))
        .collect()
}

#[cfg(target_os = "linux")]
mod native {
    /// fontconfig's monospace families (`spacing=mono`, 100).
    pub fn families() -> Vec<String> {
        std::process::Command::new("fc-list")
            .args([":spacing=mono", "family"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| super::fc_families(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }

    pub fn all_families() -> Vec<String> {
        std::process::Command::new("fc-list")
            .args([":", "family"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| super::fc_families(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod native {
    pub fn families() -> Vec<String> {
        Vec::new()
    }
    pub fn all_families() -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn install_font_copies_once_and_refuses_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("My Font.TTF");
        std::fs::write(&src, b"font bytes").unwrap();
        let dir = tmp.path().join("fonts");
        let dest = super::install_font(&src, &dir).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"font bytes");
        assert!(super::install_font(&src, &dir)
            .unwrap_err()
            .contains("already installed"));
        let txt = tmp.path().join("notes.txt");
        std::fs::write(&txt, b"x").unwrap();
        assert!(super::install_font(&txt, &dir)
            .unwrap_err()
            .starts_with("Not a font file"));
    }

    #[test]
    fn fontconfig_lines_give_families() {
        let out = "DejaVu Sans Mono,DejaVu Sans Mono Book\nLiberation Mono\n.Hidden Mono\n\nNoto Sans Mono\\-Bold,Noto\n";
        assert_eq!(
            super::fc_families(out),
            ["DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono-Bold"]
        );
    }
}
