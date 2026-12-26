//! Fonts the renderer cannot draw. Slint's software renderer panics on a face without a usable
//! `head` table (macOS ships "GB18030 Bitmap", a bitmap-only font), so such families are left
//! out of the font lists and a saved one is drawn in the system font.

use std::cell::RefCell;
use std::collections::HashMap;

use skrifa::MetadataProvider;

thread_local! {
    static COLLECTION: RefCell<Option<fontique::Collection>> = const { RefCell::new(None) };
    static VERDICTS: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// Whether every face of an installed family can be drawn. A family that is not installed is
/// drawable: the renderer falls back to the system font for it.
pub fn drawable(family: &str) -> bool {
    if family.is_empty() {
        return true;
    }
    if let Some(v) = VERDICTS.with(|m| m.borrow().get(family).copied()) {
        return v;
    }
    let v = COLLECTION.with(|c| {
        let mut c = c.borrow_mut();
        let c = c.get_or_insert_with(|| {
            fontique::Collection::new(fontique::CollectionOptions {
                shared: false,
                system_fonts: true,
            })
        });
        match c.family_by_name(family) {
            None => true,
            Some(fam) => fam
                .fonts()
                .iter()
                .all(|f| face_drawable(f.load(None), f.index())),
        }
    });
    VERDICTS.with(|m| m.borrow_mut().insert(family.to_string(), v));
    v
}

fn face_drawable(blob: Option<fontique::Blob<u8>>, index: u32) -> bool {
    let Some(blob) = blob else { return true };
    match skrifa::FontRef::from_index(blob.data(), index) {
        Err(_) => false,
        Ok(face) => {
            face.metrics(
                skrifa::instance::Size::unscaled(),
                skrifa::instance::LocationRef::default(),
            )
            .units_per_em
                > 0
        }
    }
}

/// The family to hand the renderer: the saved one, or the system font ("") for one it cannot draw.
pub fn family_or_system(family: &str) -> &str {
    if drawable(family) {
        family
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_and_system_families_are_drawable() {
        assert!(super::drawable(""));
        assert!(super::drawable("No Such Font Family 0xF0F0"));
        assert_eq!(
            super::family_or_system("No Such Font Family 0xF0F0"),
            "No Such Font Family 0xF0F0"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_bitmap_only_gb18030_font_is_not_drawable() {
        // Shipped with every macOS; the renderer panicked drawing it (2026-12-26).
        if std::path::Path::new("/System/Library/Fonts/Supplemental/NISC18030.ttf").exists() {
            assert!(!super::drawable("GB18030 Bitmap"));
            assert_eq!(super::family_or_system("GB18030 Bitmap"), "");
        }
        assert!(super::drawable("Menlo"));
    }
}
