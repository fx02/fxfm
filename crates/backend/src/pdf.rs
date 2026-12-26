//! PDF pages as pictures for the F3 viewer (macOS: AppKit's PDF image rep). A [`PdfDoc`] is
//! not `Send`: open and use it on one thread (the viewer keeps one worker per window).

/// Largest page side rendered, in pixels (about 11 MB for an A4 page at most).
pub const MAX_SIDE: u32 = 2000;

/// Pixel size of page `w`×`h` (points) at `width` pixels wide, both sides within MAX_SIDE.
pub fn render_size(w: f64, h: f64, width: u32) -> (u32, u32) {
    if !(w > 0.0 && h > 0.0) {
        return (1, 1);
    }
    let mut scale = f64::from(width.clamp(1, MAX_SIDE)) / w;
    if h * scale > f64::from(MAX_SIDE) {
        scale = f64::from(MAX_SIDE) / h;
    }
    (
        ((w * scale).round() as u32).max(1),
        ((h * scale).round() as u32).max(1),
    )
}

/// A drawn page: `width`×`height` pixels, RGBA, opaque.
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[cfg(target_os = "macos")]
pub struct PdfDoc {
    rep: objc2::rc::Retained<objc2_app_kit::NSPDFImageRep>,
}

#[cfg(target_os = "macos")]
impl PdfDoc {
    pub fn open(path: &str) -> Result<PdfDoc, String> {
        // A worker thread has no autorelease pool of its own to drain: each call gets one.
        objc2::rc::autoreleasepool(|_| Self::open_in_pool(path))
    }

    fn open_in_pool(path: &str) -> Result<PdfDoc, String> {
        use objc2_app_kit::NSPDFImageRep;
        use objc2_foundation::{NSData, NSString};
        let data = NSData::dataWithContentsOfFile(&NSString::from_str(path))
            .ok_or_else(|| "cannot read the file".to_string())?;
        let rep = NSPDFImageRep::imageRepWithData(&data)
            .ok_or_else(|| "not a PDF macOS can read".to_string())?;
        if rep.pageCount() < 1 {
            return Err("the PDF has no pages".into());
        }
        Ok(PdfDoc { rep })
    }

    pub fn page_count(&self) -> usize {
        self.rep.pageCount().max(0) as usize
    }

    /// Size of page `page` (from 0) in points.
    pub fn page_size(&self, page: usize) -> (f64, f64) {
        objc2::rc::autoreleasepool(|_| {
            self.rep.setCurrentPage(page as isize);
            let b = self.rep.bounds();
            (b.size.width, b.size.height)
        })
    }

    /// Page `page` `width` pixels wide (see [`render_size`]), on white, as RGBA rows. Drawn into
    /// a bitmap of exactly that size (an NSImage would follow the screen's backing scale).
    pub fn render(&self, page: usize, width: u32) -> Result<Page, String> {
        // Without a pool the bitmap and its context (up to 16 MB a page) would stay until
        // the thread ends.
        objc2::rc::autoreleasepool(|_| self.render_in_pool(page, width))
    }

    fn render_in_pool(&self, page: usize, width: u32) -> Result<Page, String> {
        use objc2::AnyThread;
        use objc2_app_kit::{
            NSBezierPath, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSGraphicsContext,
        };
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        let (w, h) = self.page_size(page);
        let (pw, ph) = render_size(w, h, width);
        // SAFETY: no planes (AppKit allocates them); 8-bit RGBA, rows computed by AppKit.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                pw as isize,
                ph as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                0,
                0,
            )
        }
        .ok_or_else(|| "cannot make the page bitmap".to_string())?;
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
            .ok_or_else(|| "cannot draw the page".to_string())?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        let rect = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(f64::from(pw), f64::from(ph)),
        );
        NSColor::whiteColor().setFill();
        NSBezierPath::fillRect(rect);
        let drawn = self.rep.drawInRect(rect);
        ctx.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        if !drawn {
            return Err("cannot draw the page".into());
        }
        let stride = bitmap.bytesPerRow() as usize;
        let base = bitmap.bitmapData();
        if base.is_null() || stride < pw as usize * 4 {
            return Err("cannot read the page bitmap".into());
        }
        let mut rgba = Vec::with_capacity(pw as usize * ph as usize * 4);
        for row in 0..ph as usize {
            // SAFETY: AppKit allocated `ph` rows of `stride` bytes; each row holds `pw` RGBA pixels.
            let line =
                unsafe { std::slice::from_raw_parts(base.add(row * stride), pw as usize * 4) };
            rgba.extend_from_slice(line);
        }
        Ok(Page {
            width: pw,
            height: ph,
            rgba,
        })
    }
}

/// Elsewhere PDFs are opened with the default app (no renderer here).
#[cfg(not(target_os = "macos"))]
pub struct PdfDoc;

#[cfg(not(target_os = "macos"))]
impl PdfDoc {
    pub fn open(_path: &str) -> Result<PdfDoc, String> {
        Err("PDF pages are shown on macOS only".into())
    }
    pub fn page_count(&self) -> usize {
        0
    }
    pub fn page_size(&self, _page: usize) -> (f64, f64) {
        (0.0, 0.0)
    }
    pub fn render(&self, _page: usize, _width: u32) -> Result<Page, String> {
        Err("PDF pages are shown on macOS only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_size_fits_width_and_caps_tall_pages() {
        assert_eq!(render_size(612.0, 792.0, 1224), (1224, 1584));
        assert_eq!(render_size(100.0, 10000.0, 800), (20, 2000));
        assert_eq!(render_size(612.0, 792.0, 99999), (1545, 2000));
        assert_eq!(render_size(0.0, 792.0, 800), (1, 1));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn renders_a_generated_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("a.pdf");
        // A one-page PDF from the system's own converter.
        let ok = std::process::Command::new("/usr/sbin/cupsfilter")
            .arg("/etc/hosts")
            .stdout(std::fs::File::create(&pdf).unwrap())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let doc = PdfDoc::open(pdf.to_str().unwrap()).unwrap();
        assert!(doc.page_count() >= 1);
        let (w, h) = doc.page_size(0);
        assert!(w > 100.0 && h > 100.0);
        let page = doc.render(0, 600).unwrap();
        assert_eq!(page.width, 600);
        assert_eq!(page.rgba.len(), 600 * page.height as usize * 4);
        // The corner is the white background, opaque.
        assert_eq!(&page.rgba[0..4], &[255, 255, 255, 255]);
        // Some ink on the page.
        assert!(page.rgba.chunks(4).any(|p| p[0] < 128));
        assert!(PdfDoc::open(dir.path().join("none.pdf").to_str().unwrap()).is_err());
    }
}
