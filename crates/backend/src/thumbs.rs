//! Small pictures of image files for the panel's thumbnail view (TC Ctrl+Shift+F1). macOS
//! makes them with ImageIO (every format Preview opens), Linux with gdk-pixbuf.

/// Names the thumbnail view draws a picture for (by extension, case-insensitive).
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "heic", "heif", "webp", "ico", "icns",
];

/// Pictures larger than this are not opened (a 100 MB TIFF would stall the worker).
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub fn is_image(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && IMAGE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext))
    })
}

/// A picture `width`×`height` pixels, RGBA (straight alpha).
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The picture of local file `path` within `side`×`side` pixels (the longer side may be
/// smaller); None: not a picture this system can draw, or too large.
pub fn thumbnail(path: &str, side: u32) -> Option<Thumb> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    native::thumbnail(path, side)
}

#[cfg(target_os = "macos")]
mod native {
    //! ImageIO makes the picture: it decodes subsampled (a 50 MP photo never decodes whole),
    //! takes an embedded thumbnail when there is one and applies the EXIF orientation.
    use super::Thumb;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use core_foundation::url::CFURL;
    use std::ffi::c_void;

    type Ref = *mut c_void;

    #[repr(C)]
    struct Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
        static kCGImageSourceCreateThumbnailFromImageIfAbsent: CFStringRef;
        static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
        fn CGImageSourceCreateWithURL(url: Ref, options: Ref) -> Ref;
        fn CGImageSourceCreateThumbnailAtIndex(src: Ref, index: usize, options: Ref) -> Ref;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageGetWidth(img: Ref) -> usize;
        fn CGImageGetHeight(img: Ref) -> usize;
        fn CGColorSpaceCreateDeviceRGB() -> Ref;
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: Ref,
            bitmap_info: u32,
        ) -> Ref;
        fn CGContextDrawImage(ctx: Ref, rect: Rect, img: Ref);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// Releases a Core Foundation object (an owned reference from a Create function).
    struct Owned(Ref);
    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: an owned reference this code created and releases once.
                unsafe { CFRelease(self.0.cast_const()) }
            }
        }
    }

    /// RGBA, alpha premultiplied, bytes in that order.
    const PREMULTIPLIED_LAST: u32 = 1;

    pub fn thumbnail(path: &str, side: u32) -> Option<Thumb> {
        let url = CFURL::from_path(path, false)?;
        // SAFETY: ImageIO's keys are constant CFStrings that live for the whole process.
        let key = |k: CFStringRef| unsafe { CFString::wrap_under_get_rule(k) };
        let (max, absent, transform) = unsafe {
            (
                key(kCGImageSourceThumbnailMaxPixelSize),
                key(kCGImageSourceCreateThumbnailFromImageIfAbsent),
                key(kCGImageSourceCreateThumbnailWithTransform),
            )
        };
        let options: CFDictionary<CFString, CFType> = CFDictionary::from_CFType_pairs(&[
            (max, CFNumber::from(i64::from(side)).as_CFType()),
            (absent, CFBoolean::true_value().as_CFType()),
            (transform, CFBoolean::true_value().as_CFType()),
        ]);
        // SAFETY: valid CF objects in; each Create result is owned and released by `Owned`.
        unsafe {
            let src = Owned(CGImageSourceCreateWithURL(
                url.as_concrete_TypeRef() as Ref,
                std::ptr::null_mut(),
            ));
            if src.0.is_null() {
                return None;
            }
            let img = Owned(CGImageSourceCreateThumbnailAtIndex(
                src.0,
                0,
                options.as_concrete_TypeRef() as Ref,
            ));
            if img.0.is_null() {
                return None;
            }
            let (w, h) = (CGImageGetWidth(img.0), CGImageGetHeight(img.0));
            let limit = side as usize * 2;
            if w == 0 || h == 0 || w > limit || h > limit {
                return None;
            }
            let mut rgba = vec![0u8; w * h * 4];
            let space = Owned(CGColorSpaceCreateDeviceRGB());
            let ctx = Owned(CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                space.0,
                PREMULTIPLIED_LAST,
            ));
            if ctx.0.is_null() {
                return None;
            }
            CGContextDrawImage(
                ctx.0,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    w: w as f64,
                    h: h as f64,
                },
                img.0,
            );
            drop(ctx);
            // Slint takes straight alpha.
            for px in rgba.as_chunks_mut::<4>().0 {
                let a = u32::from(px[3]);
                if a > 0 && a < 255 {
                    for c in &mut px[..3] {
                        *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
            Some(Thumb {
                width: w as u32,
                height: h as u32,
                rgba,
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    use super::Thumb;
    use gtk::gdk_pixbuf::Pixbuf;

    pub fn thumbnail(path: &str, side: u32) -> Option<Thumb> {
        let side = side.min(i32::MAX as u32) as i32;
        let pix = Pixbuf::from_file_at_scale(path, side, side, true).ok()?;
        // Phone photos carry their rotation in EXIF.
        let pix = pix.apply_embedded_orientation().unwrap_or(pix);
        let pix = pix.add_alpha(false, 0, 0, 0).ok()?;
        let (w, h) = (pix.width().max(0) as usize, pix.height().max(0) as usize);
        let stride = pix.rowstride().max(0) as usize;
        let bytes = pix.read_pixel_bytes();
        if w == 0 || h == 0 || stride < w * 4 || bytes.len() < stride * (h - 1) + w * 4 {
            return None;
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            rgba.extend_from_slice(&bytes[row * stride..row * stride + w * 4]);
        }
        Some(Thumb {
            width: w as u32,
            height: h as u32,
            rgba,
        })
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod native {
    pub fn thumbnail(_path: &str, _side: u32) -> Option<super::Thumb> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_names() {
        assert!(is_image("a.JPG"));
        assert!(is_image("x.y.webp"));
        assert!(!is_image("png"));
        assert!(!is_image(".png"));
        assert!(!is_image("a.txt"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn draws_a_png() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.png");
        let png = crate::icons::icon_png("dir").expect("a folder icon to save");
        std::fs::write(&p, png).unwrap();
        let t = thumbnail(p.to_str().unwrap(), 16).expect("a thumbnail");
        assert!(t.width <= 16 && t.height <= 16);
        assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize);
        assert!(t.rgba.chunks(4).any(|px| px[3] > 0));
        assert!(thumbnail(dir.path().join("none.png").to_str().unwrap(), 16).is_none());
    }

    /// A large photo comes back within the asked size (ImageIO subsamples it).
    #[cfg(target_os = "macos")]
    #[test]
    fn large_picture_fits() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("s.png");
        std::fs::write(&small, crate::icons::icon_png("dir").unwrap()).unwrap();
        let big = dir.path().join("big.jpg");
        let ok = std::process::Command::new("sips")
            .args(["-s", "format", "jpeg", "-z", "3000", "4500"])
            .arg(&small)
            .arg("--out")
            .arg(&big)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(ok, "sips made the test photo");
        let t = thumbnail(big.to_str().unwrap(), 192).expect("a thumbnail");
        assert_eq!((t.width, t.height), (192, 128));
    }
}
