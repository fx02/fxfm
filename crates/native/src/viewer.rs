//! F3 (phase 8): the viewer window, as the webview's `ui/viewer.js`. Text and hex dumps are
//! lines (Ctrl+F finds, 1/2/3 read the text as UTF-8, windows-1250 or ISO-8859-2), images
//! are shown fitted, PDF pages are drawn as they scroll into view (macOS), with a Quick
//! Look button. Files in archives and on servers are
//! viewed through a local copy; the title and the image status show the original location.
//! Escape, F3 and Ctrl+W close the window.

use crate::app::{later, with, App};
use crate::keys::{self, SlintMods};
use crate::{PdfPage, ViewerInfo, ViewerWindow};
use fxfm_backend::api;
use fxfm_core::viewer::ViewContent;
use fxfm_ui_model::format::group_thousands;
use fxfm_ui_model::keys::combo_from_event;
use fxfm_ui_model::location::{last_component, parse_remote};
use fxfm_ui_model::viewer::{format_view_status, hex_lines, image_status, ImageInfo};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Keys 1, 2 and 3 in a text: the encodings they read it as.
const ENCODINGS: [(&str, &str); 3] = [("1", "UTF-8"), ("2", "windows-1250"), ("3", "ISO-8859-2")];

/// Lines wider than this many characters are cut for the horizontal scroll range.
const MAX_WIDTH_CHARS: usize = 4000;

#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
const MONO_FONT: &str = "monospace";

/// One open viewer window.
pub struct Viewer {
    id: u64,
    /// The zoom remembered when the window opened (0: fit).
    open_zoom: f32,
    ui: ViewerWindow,
    /// The file read (a copy for files in archives and on servers).
    local: PathBuf,
    /// The location shown (the original one).
    shown: String,
    /// "archive" or "server" for a copy: which of its file times still mean something.
    from: Option<&'static str>,
    /// The lines shown, lowercased per character for Ctrl+F.
    lines: Vec<String>,
    folded: Vec<Vec<char>>,
    info: ViewerInfo,
    is_text: bool,
    status_before_find: String,
    find_seq: i32,
    body_seq: i32,
    /// Counts encoding switches (1/2/3): an older answer is dropped.
    load_seq: u64,
    pdf: Option<PdfView>,
    /// Where the mouse selection started (line, column).
    sel_anchor: (i32, i32),
    /// An animated GIF's frames and the timer that shows the next one.
    anim: Option<Anim>,
}

/// A GIF playing in the viewer (as the webview's `<img>` played it).
struct Anim {
    frames: Vec<(slint::Image, std::time::Duration)>,
    at: usize,
    timer: slint::Timer,
}

/// One decoded GIF frame: RGBA bytes, width, height, delay.
type RawFrame = (Vec<u8>, u32, u32, std::time::Duration);

/// The frames of all GIF frames together stay under this (else only the first one shows).
const GIF_MAX_BYTES: usize = 256 << 20;

/// An animated GIF's frames, composed (None: not a GIF, one frame, or too big to keep).
fn gif_frames(path: &Path) -> Option<Vec<RawFrame>> {
    use image::AnimationDecoder;
    let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let decoder = image::codecs::gif::GifDecoder::new(file).ok()?;
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for frame in decoder.into_frames() {
        let frame = frame.ok()?;
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = num.checked_div(den).unwrap_or(0);
        // Browsers play a delay of 10 ms or less at 100 ms.
        let delay = std::time::Duration::from_millis(if ms <= 10 { 100 } else { u64::from(ms) });
        let buf = frame.into_buffer();
        bytes += buf.len();
        if bytes > GIF_MAX_BYTES {
            return None;
        }
        let (w, h) = buf.dimensions();
        out.push((buf.into_raw(), w, h, delay));
    }
    (out.len() > 1).then_some(out)
}

/// Padding around and gap between PDF pages (as in viewer.slint).
const PDF_PAD: f32 = 12.0;

/// A PDF in a viewer: a worker thread owns the document and draws the pages asked for.
struct PdfView {
    tx: std::sync::mpsc::Sender<(usize, u32)>,
    /// The `(page, width)` requests still wanted: the worker skips the others (a page
    /// scrolled past before its turn is not drawn).
    wanted: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<(usize, u32)>>>,
    /// Height per unit of width, per page.
    ratios: Vec<f32>,
    model: Rc<VecModel<PdfPage>>,
    /// Pixel width each page was asked at (0: not asked, or dropped).
    asked: Vec<u32>,
}

/// Pages that overlap `top..top + view_h` when each is `page_w` wide (`ratios`: height per
/// width), stacked with PDF_PAD around and between them.
fn visible_pages(ratios: &[f32], page_w: f32, top: f32, view_h: f32) -> std::ops::Range<usize> {
    let mut y = PDF_PAD;
    let mut first = None;
    for (i, r) in ratios.iter().enumerate() {
        let bottom = y + page_w * r;
        if bottom >= top && first.is_none() {
            first = Some(i);
        }
        if y > top + view_h {
            return first.unwrap_or(i)..i;
        }
        y = bottom + PDF_PAD;
    }
    first.unwrap_or(ratios.len())..ratios.len()
}

/// The open viewers.
#[derive(Default)]
pub struct Viewers {
    list: Vec<Viewer>,
    seq: u64,
}

impl Viewers {
    fn get(&mut self, id: u64) -> Option<&mut Viewer> {
        self.list.iter_mut().find(|v| v.id == id)
    }

    fn remove(&mut self, id: u64) {
        self.list.retain(|v| v.id != id);
    }
}

/// Tabs as spaces to the next multiple of 8 (as a `<pre>` shows them), no carriage returns.
fn expand_tabs(line: &str) -> String {
    let line = line.strip_suffix('\r').unwrap_or(line);
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let n = 8 - col % 8;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

fn fold(line: &str) -> Vec<char> {
    line.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// The next match of `needle` (folded) from `(row, col)`: forward starts at that position,
/// backward ends before it; the search wraps around. `(row, col)` of the match.
fn find_in(
    lines: &[Vec<char>],
    needle: &[char],
    from: Option<(usize, usize)>,
    backward: bool,
) -> Option<(usize, usize)> {
    let n = lines.len();
    if n == 0 || needle.is_empty() {
        return None;
    }
    let hit = |line: &[char], start: usize, end: usize| -> Option<usize> {
        // Matches beginning in start..end (end exclusive), first or last.
        if line.len() < needle.len() {
            return None;
        }
        let last = (line.len() - needle.len() + 1).min(end);
        let range = start..last;
        let is = |i: &usize| line[*i..*i + needle.len()] == *needle;
        if backward {
            range.rev().find(is)
        } else {
            range.into_iter().find(is)
        }
    };
    if !backward {
        let (r0, c0) = from.map_or((0, 0), |(r, c)| (r, c + 1));
        for k in 0..=n {
            let r = (r0 + k) % n;
            let start = if k == 0 { c0 } else { 0 };
            let end = if k == n { c0 } else { usize::MAX };
            if let Some(c) = hit(&lines[r], start, end) {
                return Some((r, c));
            }
        }
    } else {
        let (r0, c0) = from.unwrap_or((n - 1, usize::MAX));
        for k in 0..=n {
            let r = (r0 + n - k % n) % n;
            let end = if k == 0 { c0 } else { usize::MAX };
            let start = if k == n { c0 } else { 0 };
            if let Some(c) = hit(&lines[r], start, end) {
                return Some((r, c));
            }
        }
    }
    None
}

impl Viewer {
    /// Selects from the anchor to `(row, col)` (a press: nothing yet).
    fn select_to(&mut self, row: i32, col: i32) {
        let last = self.lines.len() as i32 - 1;
        if last < 0 {
            return;
        }
        let a = self.sel_anchor;
        let b = (row.clamp(0, last), col.max(0));
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        if s == e {
            self.info.sel_r0 = -1;
        } else {
            (self.info.sel_r0, self.info.sel_c0) = s;
            (self.info.sel_r1, self.info.sel_c1) = e;
        }
        self.ui.set_info(self.info.clone());
    }

    fn select_all(&mut self) {
        let Some(last) = self.lines.last() else {
            return;
        };
        self.info.sel_r0 = 0;
        self.info.sel_c0 = 0;
        self.info.sel_r1 = self.lines.len() as i32 - 1;
        self.info.sel_c1 = last.chars().count() as i32;
        self.ui.set_info(self.info.clone());
    }

    /// The selected text (lines joined by newlines); None when nothing is selected.
    fn selected_text(&self) -> Option<String> {
        if self.info.sel_r0 < 0 || !self.is_text {
            return None;
        }
        let (r0, r1) = (self.info.sel_r0 as usize, self.info.sel_r1 as usize);
        let mut out = Vec::new();
        for (r, line) in self.lines.iter().enumerate().take(r1 + 1).skip(r0) {
            let chars: Vec<char> = line.chars().collect();
            let from = (if r == r0 {
                self.info.sel_c0 as usize
            } else {
                0
            })
            .min(chars.len());
            let to = (if r == r1 {
                self.info.sel_c1 as usize
            } else {
                chars.len()
            })
            .min(chars.len());
            out.push(chars[from..to.max(from)].iter().collect::<String>());
        }
        Some(out.join("\n"))
    }

    /// A GIF: decodes the frames off the UI thread, then plays them (the first one shows).
    fn start_gif(&mut self) {
        self.anim = None;
        let is_gif = self
            .local
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
        if !is_gif {
            return;
        }
        let (id, path, seq) = (self.id, self.local.clone(), self.load_seq);
        std::thread::spawn(move || {
            let Some(raw) = gif_frames(&path) else {
                return;
            };
            later(move |app| {
                let Some(v) = app.viewers.get(id) else {
                    return;
                };
                if v.load_seq != seq || v.info.kind != 1 {
                    return;
                }
                let frames = raw
                    .into_iter()
                    .map(|(px, w, h, d)| {
                        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                            &px, w, h,
                        );
                        (slint::Image::from_rgba8(buf), d)
                    })
                    .collect();
                v.anim = Some(Anim {
                    frames,
                    at: 0,
                    timer: slint::Timer::default(),
                });
                v.gif_next(id);
            });
        });
    }

    /// Shows the current frame and schedules the next one.
    fn gif_next(&mut self, id: u64) {
        // Shown as text or hex now: the animation stops.
        if self.info.kind != 1 {
            self.anim = None;
            return;
        }
        let Some(a) = self.anim.as_mut() else {
            return;
        };
        let (img, delay) = a.frames[a.at].clone();
        a.at = (a.at + 1) % a.frames.len();
        self.ui.set_picture(img);
        a.timer.start(slint::TimerMode::SingleShot, delay, move || {
            crate::app::with(|app| {
                if let Some(v) = app.viewers.get(id) {
                    v.gif_next(id);
                }
            });
        });
    }

    fn show_image(&mut self, mut info: ImageInfo, img: Result<slint::Image, String>) {
        match img {
            Ok(img) => {
                let s = img.size();
                info.width = Some(s.width);
                info.height = Some(s.height);
                self.ui.set_picture(img);
                self.info.kind = 1;
                self.set_status(image_status(&info, None));
                let zoom = self.open_zoom;
                if zoom > 0.0 {
                    // Opened at the remembered zoom, but never larger than the screen.
                    let fit = self.screen_fit().unwrap_or(zoom);
                    self.set_zoom(zoom.min(fit));
                }
                self.start_gif();
            }
            Err(_) => {
                self.info.kind = 3;
                self.set_status(format!("{} · Cannot load image", self.shown));
            }
        }
    }

    /// Shows the picture at `zoom` (0: fitted into the window), keeping the point in the
    /// middle of the view there, and grows the window (within the screen) to show it.
    fn set_zoom(&mut self, zoom: f32) {
        let s = self.ui.get_picture().size();
        let z = self.ui.get_shown_zoom();
        let (vw, vh) = (self.ui.get_img_view_w(), self.ui.get_img_view_h());
        let (cw, ch) = (s.width as f32 * z, s.height as f32 * z);
        // The middle of the view in picture terms (the picture is centred while it is
        // smaller than the view); the UI keeps it there while the window grows.
        let fx = (vw / 2.0 - self.ui.get_img_x() - ((vw - cw) / 2.0).max(0.0)) / cw.max(1.0);
        let fy = (vh / 2.0 - self.ui.get_img_y() - ((vh - ch) / 2.0).max(0.0)) / ch.max(1.0);
        self.ui.set_focus_x(fx.clamp(0.0, 1.0));
        self.ui.set_focus_y(fy.clamp(0.0, 1.0));
        self.ui.set_zoom(zoom);
        if zoom > 0.0 {
            self.grow_to_picture(zoom);
        }
    }

    /// The zoom at which the whole picture fits on the window's screen.
    fn screen_fit(&self) -> Option<f32> {
        let w = self.ui.window();
        let area = crate::app::work_area(w)?;
        let (_, ww, wh) = crate::app::window_place(w)?;
        let extra_w = ww as f32 - self.ui.get_img_view_w();
        let extra_h = wh as f32 - self.ui.get_img_view_h() + crate::app::TITLE_BAR;
        let s = self.ui.get_picture().size();
        (s.width > 0 && s.height > 0).then(|| {
            ((area.w as f32 - extra_w) / s.width as f32)
                .min((area.h as f32 - extra_h) / s.height as f32)
        })
    }

    /// Makes the window large enough for the picture at `zoom`, at most its screen, and
    /// moves it back onto the screen when it grew past the edge. It never shrinks.
    fn grow_to_picture(&self, zoom: f32) {
        let w = self.ui.window();
        let (Some(area), Some((pos, ww, wh))) =
            (crate::app::work_area(w), crate::app::window_place(w))
        else {
            return;
        };
        let s = self.ui.get_picture().size();
        let extra_w = ww - f64::from(self.ui.get_img_view_w());
        let extra_h = wh - f64::from(self.ui.get_img_view_h());
        let title = f64::from(crate::app::TITLE_BAR);
        let need_w = f64::from(s.width) * f64::from(zoom) + extra_w;
        let need_h = f64::from(s.height) * f64::from(zoom) + extra_h;
        let nw = ww.max(need_w).min(area.w);
        let nh = wh.max(need_h).min(area.h - title);
        if nw > ww || nh > wh {
            w.set_size(slint::LogicalSize::new(nw as f32, nh as f32));
        }
        if let Some((x, y)) = pos {
            let (px, py) = crate::app::keep_on(&area, x, y, nw, nh, title);
            if (px, py) != (x, y) {
                crate::app::set_window_place(w, px, py);
            }
        }
    }

    fn set_status(&mut self, s: String) {
        self.info.status = s.into();
        self.ui.set_info(self.info.clone());
    }

    fn set_lines(&mut self, lines: Vec<String>) {
        self.info.max_chars = lines
            .iter()
            .map(|l| l.chars().count().min(MAX_WIDTH_CHARS))
            .max()
            .unwrap_or(0) as i32;
        self.folded = if self.is_text {
            lines.iter().map(|l| fold(l)).collect()
        } else {
            Vec::new()
        };
        let model: Vec<SharedString> = lines.iter().map(SharedString::from).collect();
        self.lines = lines;
        self.ui
            .set_lines(ModelRc::from(Rc::new(VecModel::from(model))));
        self.info.kind = 0;
        self.info.hl_row = -1;
        self.info.sel_r0 = -1;
        self.ui.set_vy(0.0);
        self.ui.set_vx(0.0);
    }

    fn show(&mut self, content: Result<ViewContent, String>) {
        self.is_text = false;
        match content {
            Ok(ViewContent::Text {
                encoding,
                text,
                truncated,
                total,
            }) => {
                self.is_text = true;
                self.set_lines(text.split('\n').map(expand_tabs).collect());
                self.set_status(format_view_status(&encoding, total as i64, truncated));
            }
            Ok(ViewContent::Hex {
                bytes,
                offset,
                total,
            }) => {
                let shown = if (bytes.len() as u64) < total {
                    format!(" (first {})", group_thousands(bytes.len() as i64))
                } else {
                    String::new()
                };
                self.set_lines(hex_lines(&bytes, offset));
                self.set_status(format!(
                    "Hex · {} bytes{shown}",
                    group_thousands(total as i64)
                ));
            }
            Ok(ViewContent::Image {
                size,
                created,
                modified,
                ..
            }) => {
                let info = ImageInfo {
                    path: self.shown.clone(),
                    size: size.map(|s| s as f64),
                    // A copy was made just now: no creation date. An archive keeps the
                    // entry's last change on extracting; a server download does not.
                    created: if self.from.is_some() { None } else { created },
                    modified: if self.from == Some("server") {
                        None
                    } else {
                        modified
                    },
                    ..Default::default()
                };
                let svg = self
                    .local
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
                if svg {
                    let img = slint::Image::load_from_path(&self.local)
                        .map_err(|_| "cannot load".to_string());
                    return self.show_image(info, img);
                }
                // Decoding a large photo takes seconds: off the UI thread.
                self.set_status(format!("{} · Loading…", self.shown));
                let (id, path, seq) = (self.id, self.local.clone(), self.load_seq);
                std::thread::spawn(move || {
                    let r = decode_image(&path);
                    later(move |app| {
                        let Some(v) = app.viewers.get(id).filter(|v| v.load_seq == seq) else {
                            return;
                        };
                        let img = r.map(|(rgba, w, h)| {
                            slint::Image::from_rgba8(
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &rgba, w, h,
                                ),
                            )
                        });
                        v.show_image(info, img);
                    });
                });
            }
            Ok(ViewContent::Pdf) => {
                self.info.kind = 2;
                self.set_status(self.shown.clone());
                self.open_pdf();
            }
            Err(e) => {
                self.info.kind = 3;
                self.set_status(format!("Cannot view: {e}"));
            }
        }
    }

    /// Scrolls by `rows` lines (or to the start / end) and `cols` characters.
    fn scroll(&mut self, rows: f32, cols: f32) {
        let lh = self.ui.get_line_h();
        let total = self.lines.len() as f32 * lh;
        let min_y = (self.ui.get_list_h() - total).min(0.0);
        let y = (self.ui.get_vy() - rows * lh).clamp(min_y, 0.0);
        self.ui.set_vy(y);
        let cw = self.ui.get_char_w();
        let width = self.info.max_chars as f32 * cw + 20.0;
        let min_x = (self.ui.window().size().width as f32 / self.ui.window().scale_factor()
            - width)
            .min(0.0);
        let x = (self.ui.get_vx() - cols * cw).clamp(min_x, 0.0);
        self.ui.set_vx(x);
    }

    /// Shows line `row` (column `col`) when it is off screen.
    fn reveal(&mut self, row: usize, col: usize) {
        let lh = self.ui.get_line_h();
        let view_h = self.ui.get_list_h();
        let top = -self.ui.get_vy();
        let y = row as f32 * lh;
        if y < top || y + lh > top + view_h {
            let total = self.lines.len() as f32 * lh;
            let target = (y - view_h / 3.0).clamp(0.0, (total - view_h).max(0.0));
            self.ui.set_vy(-target);
        }
        let cw = self.ui.get_char_w();
        let view_w = self.ui.window().size().width as f32 / self.ui.window().scale_factor();
        let left = -self.ui.get_vx();
        let x = 10.0 + col as f32 * cw;
        if x < left || x + cw * 4.0 > left + view_w {
            self.ui.set_vx(-(x - view_w / 3.0).max(0.0));
        }
    }

    /// Opens the PDF on a worker thread of its own (AppKit's PDF objects stay on one thread).
    fn open_pdf(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel::<(usize, u32)>();
        let wanted: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<(usize, u32)>>> =
            Default::default();
        let still = wanted.clone();
        self.pdf = Some(PdfView {
            tx,
            wanted,
            ratios: Vec::new(),
            model: Rc::new(VecModel::default()),
            asked: Vec::new(),
        });
        let id = self.id;
        let p = self.local.to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let doc = match fxfm_backend::pdf::PdfDoc::open(&p) {
                Ok(d) => d,
                Err(e) => {
                    later(move |app| {
                        if let Some(v) = app.viewers.get(id) {
                            let s = format!("{} · {e}", v.shown);
                            v.set_status(s);
                        }
                    });
                    return;
                }
            };
            let ratios: Vec<f32> = (0..doc.page_count())
                .map(|i| {
                    let (w, h) = doc.page_size(i);
                    if w > 0.0 && h > 0.0 {
                        (h / w) as f32
                    } else {
                        1.414
                    }
                })
                .collect();
            later(move |app| {
                if let Some(v) = app.viewers.get(id) {
                    v.pdf_opened(ratios);
                }
            });
            // The newest request first; one no longer wanted (scrolled past) is skipped.
            let mut queue: Vec<(usize, u32)> = Vec::new();
            loop {
                if queue.is_empty() {
                    match rx.recv() {
                        Ok(r) => queue.push(r),
                        Err(_) => return,
                    }
                }
                loop {
                    match rx.try_recv() {
                        Ok(r) => {
                            queue.retain(|q| q.0 != r.0);
                            queue.push(r);
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        // The viewer closed.
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                let Some((page, width)) = queue.pop() else {
                    continue;
                };
                let current = still
                    .lock()
                    .map(|w| w.contains(&(page, width)))
                    .unwrap_or(false);
                if !current {
                    continue;
                }
                let drawn = doc.render(page, width);
                later(move |app| {
                    if let Some(v) = app.viewers.get(id) {
                        v.pdf_page(page, width, drawn);
                    }
                });
            }
        });
    }

    fn pdf_opened(&mut self, ratios: Vec<f32>) {
        let Some(pdf) = self.pdf.as_mut() else {
            return;
        };
        let n = ratios.len();
        pdf.model = Rc::new(VecModel::from(
            ratios
                .iter()
                .map(|r| PdfPage {
                    img: slint::Image::default(),
                    ready: false,
                    ratio: *r,
                })
                .collect::<Vec<_>>(),
        ));
        pdf.asked = vec![0; n];
        pdf.ratios = ratios;
        self.ui.set_pages(ModelRc::from(pdf.model.clone()));
        let pages = if n == 1 {
            "1 page".to_string()
        } else {
            format!("{} pages", group_thousands(n as i64))
        };
        let s = format!("{} · {pages}", self.shown);
        self.set_status(s);
        self.pdf_update();
    }

    /// Asks for the pages in view (and one on each side) at the current width, and drops
    /// the pictures of the others.
    fn pdf_update(&mut self) {
        let scale = self.ui.window().scale_factor();
        let page_w = self.ui.get_page_w();
        let top = -self.ui.get_pdf_y();
        let view_h = self.ui.get_pdf_view_h();
        let Some(pdf) = self.pdf.as_mut() else {
            return;
        };
        let n = pdf.ratios.len();
        if n == 0 || page_w <= 0.0 {
            return;
        }
        // Rounded up to 100 px, so a small resize draws nothing again.
        let px = (((page_w * scale) / 100.0).ceil() * 100.0) as u32;
        let px = px.clamp(100, fxfm_backend::pdf::MAX_SIDE);
        let seen = visible_pages(&pdf.ratios, page_w, top, view_h);
        let want = seen.start.saturating_sub(1)..(seen.end + 1).min(n);
        for i in 0..n {
            if !want.contains(&i) && pdf.asked[i] != 0 {
                if let Ok(mut w) = pdf.wanted.lock() {
                    w.remove(&(i, pdf.asked[i]));
                }
                pdf.asked[i] = 0;
                pdf.model.set_row_data(
                    i,
                    PdfPage {
                        img: slint::Image::default(),
                        ready: false,
                        ratio: pdf.ratios[i],
                    },
                );
            }
        }
        let order = seen
            .clone()
            .chain(want.clone().filter(|i| !seen.contains(i)));
        // Sent last is drawn first: the pages in view go last.
        let mut ask: Vec<usize> = order.filter(|i| pdf.asked[*i] != px).collect();
        ask.reverse();
        for i in ask {
            if let Ok(mut w) = pdf.wanted.lock() {
                if pdf.asked[i] != 0 {
                    w.remove(&(i, pdf.asked[i]));
                }
                w.insert((i, px));
            }
            pdf.asked[i] = px;
            let _ = pdf.tx.send((i, px));
        }
    }

    fn pdf_page(
        &mut self,
        page: usize,
        width: u32,
        drawn: Result<fxfm_backend::pdf::Page, String>,
    ) {
        let Some(pdf) = self.pdf.as_mut() else {
            return;
        };
        if pdf.asked.get(page) != Some(&width) {
            return;
        }
        match drawn {
            Ok(p) => {
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &p.rgba, p.width, p.height,
                );
                pdf.model.set_row_data(
                    page,
                    PdfPage {
                        img: slint::Image::from_rgba8(buf),
                        ready: true,
                        ratio: pdf.ratios[page],
                    },
                );
            }
            Err(e) => {
                let s = format!("{} · Page {}: {e}", self.shown, page + 1);
                self.set_status(s);
            }
        }
    }

    /// Scrolls the PDF by `dy` pixels (clamped to its length).
    fn pdf_scroll(&mut self, dy: f32) {
        let max = (self.ui.get_pdf_content_h() - self.ui.get_pdf_view_h()).max(0.0);
        let y = (-self.ui.get_pdf_y() + dy).clamp(0.0, max);
        self.ui.set_pdf_y(-y);
    }

    fn page_rows(&self) -> f32 {
        (self.ui.get_list_h() / self.ui.get_line_h())
            .floor()
            .max(2.0)
            - 1.0
    }

    fn open_find(&mut self) {
        if self.info.status != "Not found" {
            self.status_before_find = self.info.status.to_string();
        }
        self.info.find_open = true;
        self.ui.set_info(self.info.clone());
        self.find_seq += 1;
        self.ui.set_find_seq(self.find_seq);
    }

    fn close_find(&mut self) {
        self.info.find_open = false;
        self.ui.set_info(self.info.clone());
        self.body_seq += 1;
        self.ui.set_body_seq(self.body_seq);
    }

    fn find_next(&mut self, backward: bool) {
        let needle = fold(&self.ui.get_find_text());
        let from = (self.info.hl_row >= 0)
            .then_some((self.info.hl_row as usize, self.info.hl_col as usize));
        match find_in(&self.folded, &needle, from, backward) {
            Some((r, c)) => {
                self.info.hl_row = r as i32;
                self.info.hl_col = c as i32;
                self.info.hl_len = needle.len() as i32;
                let before = self.status_before_find.clone();
                self.set_status(before);
                self.reveal(r, c);
            }
            None => self.set_status("Not found".into()),
        }
    }
}

/// The RGBA pixels of the raster image at `path` (width, height); HEIC on macOS goes
/// through `sips` first.
fn decode_image(path: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let heic = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("heic"));
    let decode = |p: &Path| {
        // By content, not by extension: a JPEG named .png loads too.
        image::ImageReader::open(p)
            .and_then(|r| r.with_guessed_format())
            .map_err(image::ImageError::IoError)
            .and_then(|r| r.decode())
            .map(|i| {
                let i = i.to_rgba8();
                let (w, h) = i.dimensions();
                (i.into_raw(), w, h)
            })
            .map_err(|_| "cannot load".to_string())
    };
    if cfg!(target_os = "macos") && heic {
        let tmp = std::env::temp_dir().join(format!(
            "fxfm-heic-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let ok = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "png"])
            .arg(path)
            .arg("--out")
            .arg(&tmp)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let img = if ok {
            decode(&tmp)
        } else {
            Err("cannot convert".to_string())
        };
        let _ = std::fs::remove_file(&tmp);
        return img;
    }
    decode(path)
}

/// Zoom steps of + and −, as image viewers go.
const ZOOM_STEPS: [f32; 17] = [
    0.05, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0,
];

/// The next zoom step above (or below) `now`.
fn next_zoom(now: f32, up: bool) -> f32 {
    if up {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|z| *z > now * 1.001)
            .unwrap_or(ZOOM_STEPS[16])
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|z| *z < now * 0.999)
            .unwrap_or(ZOOM_STEPS[0])
    }
}

/// The zoom remembered for pictures (0: fit into the window).
fn saved_zoom(l: Option<&serde_json::Value>) -> f32 {
    l.and_then(|l| l.get("zoom"))
        .and_then(serde_json::Value::as_f64)
        .map_or(0.0, |z| z.clamp(0.0, 8.0) as f32)
}

impl App {
    /// F3 on a file that is not audio: copies it out of an archive or off a server when
    /// needed (asking for an archive's password), then opens a viewer window.
    pub(crate) fn open_viewer(&mut self, path: String) {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let r = api::view_copy(&state, &path);
            later(move |app| match r {
                Ok(local) => app.show_viewer(path, local),
                Err(e) => {
                    let again = path.clone();
                    let asked = app.ask_password(&e, move |app, ok| {
                        if ok {
                            app.open_viewer(again);
                        }
                    });
                    if !asked {
                        app.show_error(format!("Cannot view: {e}"));
                    }
                }
            });
        });
    }

    fn show_viewer(&mut self, path: String, local: PathBuf) {
        let ui = match ViewerWindow::new() {
            Ok(ui) => ui,
            Err(e) => return self.show_error(format!("Cannot view: {e}")),
        };
        crate::physical::hook(ui.window());
        let copy = api::needs_copy(&path);
        let title = if copy {
            path.clone()
        } else {
            last_component(&path)
        };
        let from = copy.then(|| {
            if parse_remote(&path).is_some() {
                "server"
            } else {
                "archive"
            }
        });
        self.viewers.seq += 1;
        let id = self.viewers.seq;
        ui.set_caption(title.into());
        ui.set_mono_font(MONO_FONT.into());
        ui.set_chrome_font(self.settings.dialog_font_px());
        ui.set_dialog_family(
            crate::fontcheck::family_or_system(&self.settings.dialog_font_family).into(),
        );
        ui.on_key(move |t, c, a, s, m| {
            let m = SlintMods {
                control: c,
                alt: a,
                shift: s,
                meta: m,
            };
            with(|app| app.viewer_key(id, &t, m)).unwrap_or(false)
        });
        ui.on_sel_press(move |row, col| {
            with(|app| {
                if let Some(v) = app.viewers.get(id) {
                    v.sel_anchor = (row, col);
                    v.select_to(row, col);
                }
            });
        });
        ui.on_sel_move(move |row, col| {
            with(|app| {
                if let Some(v) = app.viewers.get(id) {
                    v.select_to(row, col);
                }
            });
        });
        ui.on_find_key(move |t, c, a, s, m| {
            let m = SlintMods {
                control: c,
                alt: a,
                shift: s,
                meta: m,
            };
            with(|app| app.viewer_find_key(id, &t, m)).unwrap_or(false)
        });
        let ql = local.clone();
        ui.on_quick_look(move || {
            let p = ql.to_string_lossy().into_owned();
            with(|app| app.quick_look(p));
        });
        ui.on_pdf_moved(move || {
            later(move |app| {
                if let Some(v) = app.viewers.get(id) {
                    v.pdf_update();
                }
            });
        });
        ui.on_image_cmd(move |c| {
            let c = c.to_string();
            later(move |app| app.viewer_image_cmd(id, &c));
        });
        crate::app::apply_window_geom(ui.window(), self.layouts.get("viewer"));
        ui.window().on_close_requested(move || {
            later(move |app| app.viewers.remove(id));
            slint::CloseRequestResponse::HideWindow
        });
        let v = Viewer {
            id,
            open_zoom: saved_zoom(self.layouts.get("viewer")),
            ui,
            local: local.clone(),
            shown: path,
            from,
            lines: Vec::new(),
            folded: Vec::new(),
            info: ViewerInfo {
                kind: 3,
                status: "Loading…".into(),
                find_open: false,
                hl_row: -1,
                hl_col: 0,
                hl_len: 0,
                max_chars: 0,
                sel_r0: -1,
                sel_c0: 0,
                sel_r1: -1,
                sel_c1: 0,
            },
            is_text: false,
            status_before_find: String::new(),
            find_seq: 0,
            body_seq: 0,
            load_seq: 0,
            pdf: None,
            sel_anchor: (0, 0),
            anim: None,
        };
        v.ui.set_info(v.info.clone());
        if let Err(e) = v.ui.show() {
            return self.show_error(format!("Cannot view: {e}"));
        }
        self.viewers.list.push(v);
        let p = local.to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let c = api::view_content(&p);
            later(move |app| {
                if let Some(v) = app.viewers.get(id) {
                    v.show(c);
                }
            });
        });
    }

    fn close_viewer(&mut self, id: u64) {
        if let Some(v) = self.viewers.get(id) {
            let _ = v.ui.hide();
        }
        // Dropped after this key's callback has returned.
        later(move |app| app.viewers.remove(id));
    }

    fn viewer_combo(&self, text: &str, m: SlintMods) -> Option<String> {
        let physical = crate::physical::take_code();
        keys::key_event(text, m, physical)
            .and_then(|e| combo_from_event(&e, self.mods, crate::physical::fn_held()))
    }

    pub(crate) fn viewer_key(&mut self, id: u64, text: &str, m: SlintMods) -> bool {
        let combo = self.viewer_combo(text, m);
        if std::env::var_os("FXFM_KEYLOG").is_some() {
            eprintln!("fxfm-native: viewer key {text:?} {m:?} -> {combo:?}");
        }
        let Some(combo) = combo else {
            return false;
        };
        if matches!(combo.as_str(), "Escape" | "F3" | "Ctrl+W") {
            self.close_viewer(id);
            return true;
        }
        let Some(v) = self.viewers.get(id) else {
            return false;
        };
        if v.is_text && matches!(combo.as_str(), "Ctrl+A" | "Cmd+A") {
            v.select_all();
            return true;
        }
        if matches!(combo.as_str(), "Ctrl+C" | "Cmd+C") {
            if std::env::var_os("FXFM_KEYLOG").is_some() {
                let i = &v.info;
                eprintln!(
                    "fxfm-native: viewer selection {},{} - {},{} of {} lines",
                    i.sel_r0,
                    i.sel_c0,
                    i.sel_r1,
                    i.sel_c1,
                    v.lines.len()
                );
            }
            if let Some(text) = v.selected_text() {
                fxfm_backend::clipboard::clipboard_write(&self.state.host, text, &[]);
            }
            return true;
        }
        if combo == "Ctrl+F" {
            if v.is_text {
                v.open_find();
            }
            return true;
        }
        if v.is_text {
            if let Some((_, enc)) = ENCODINGS.iter().find(|(k, _)| *k == combo) {
                let enc = enc.to_string();
                let p = v.local.to_string_lossy().into_owned();
                v.set_status("Loading…".into());
                // Keys 1/2/3 pressed quickly: only the last one's text is shown.
                v.load_seq += 1;
                let seq = v.load_seq;
                std::thread::spawn(move || {
                    let c = api::view_text_as(&p, &enc);
                    later(move |app| {
                        if let Some(v) = app.viewers.get(id).filter(|v| v.load_seq == seq) {
                            v.show(c);
                        }
                    });
                });
                return true;
            }
        }
        if v.info.kind == 2 && v.pdf.is_some() {
            let view = v.ui.get_pdf_view_h();
            let step = 40.0;
            match combo.as_str() {
                "Up" => v.pdf_scroll(-step),
                "Down" => v.pdf_scroll(step),
                "PageUp" | "Shift+Space" => v.pdf_scroll(-(view - step).max(step)),
                "PageDown" | "Space" => v.pdf_scroll((view - step).max(step)),
                "Home" | "Ctrl+Home" => v.pdf_scroll(f32::MIN / 4.0),
                "End" | "Ctrl+End" => v.pdf_scroll(f32::MAX / 4.0),
                _ => return false,
            }
            return true;
        }
        if v.info.kind == 1 {
            let cmd = match combo.as_str() {
                "+" | "=" | "Shift+=" | "Cmd+=" | "Ctrl+=" | "Cmd++" | "Ctrl++" => "in",
                "-" | "Cmd+-" | "Ctrl+-" => "out",
                "0" | "Cmd+9" => "fit",
                "1" | "Cmd+0" => "actual",
                _ => return false,
            };
            self.viewer_image_cmd(id, cmd);
            return true;
        }
        if v.info.kind != 0 {
            return false;
        }
        let page = v.page_rows();
        let all = v.lines.len() as f32;
        match combo.as_str() {
            "Up" => v.scroll(-1.0, 0.0),
            "Down" => v.scroll(1.0, 0.0),
            "PageUp" | "Shift+Space" => v.scroll(-page, 0.0),
            "PageDown" | "Space" => v.scroll(page, 0.0),
            "Home" | "Ctrl+Home" => v.scroll(-all, -(MAX_WIDTH_CHARS as f32)),
            "End" | "Ctrl+End" => v.scroll(all, 0.0),
            "Left" => v.scroll(0.0, -4.0),
            "Right" => v.scroll(0.0, 4.0),
            _ => return false,
        }
        true
    }

    /// The image bar's buttons and keys: zoom out / in, fit, 100 %, center the window,
    /// save its place as where viewers open. A zoom chosen is remembered for the next
    /// pictures.
    pub(crate) fn viewer_image_cmd(&mut self, id: u64, cmd: &str) {
        let Some(v) = self.viewers.get(id) else {
            return;
        };
        let zoom = match cmd {
            "in" => Some(next_zoom(v.ui.get_shown_zoom(), true)),
            "out" => Some(next_zoom(v.ui.get_shown_zoom(), false)),
            "fit" => Some(0.0),
            "actual" => Some(1.0),
            "center" => {
                let w = v.ui.window();
                if let (Some(a), Some((_, ww, wh))) =
                    (crate::app::work_area(w), crate::app::window_place(w))
                {
                    let t = f64::from(crate::app::TITLE_BAR);
                    let x = a.x + (a.w - ww).max(0.0) / 2.0;
                    let y = a.y + t + (a.h - t - wh).max(0.0) / 2.0;
                    crate::app::set_window_place(w, x, y);
                }
                None
            }
            "save" => {
                let g = crate::app::window_geom(v.ui.window());
                let mut l = g.unwrap_or_else(|| serde_json::json!({}));
                let zoom = saved_zoom(self.layouts.get("viewer"));
                if let Some(m) = l.as_object_mut() {
                    m.insert("zoom".into(), zoom.into());
                }
                self.layouts.insert("viewer".into(), l);
                self.save_now();
                if let Some(v) = self.viewers.get(id) {
                    v.set_status(format!(
                        "{} · Position saved",
                        v.info
                            .status
                            .split(" · Position saved")
                            .next()
                            .unwrap_or_default()
                    ));
                }
                None
            }
            _ => None,
        };
        if let Some(z) = zoom {
            if let Some(v) = self.viewers.get(id) {
                v.set_zoom(z);
            }
            let l = self
                .layouts
                .entry("viewer".into())
                .or_insert_with(|| serde_json::json!({}));
            if let Some(m) = l.as_object_mut() {
                m.insert("zoom".into(), z.into());
            }
        }
    }

    pub(crate) fn viewer_find_key(&mut self, id: u64, text: &str, m: SlintMods) -> bool {
        let Some(combo) = self.viewer_combo(text, m) else {
            return false;
        };
        let Some(v) = self.viewers.get(id) else {
            return false;
        };
        match combo.as_str() {
            "Escape" => v.close_find(),
            "Enter" => v.find_next(false),
            "Shift+Enter" => v.find_next(true),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decode_image_gives_rgba_pixels() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))
            .save(&p)
            .unwrap();
        let (rgba, w, h) = super::decode_image(&p).unwrap();
        assert_eq!((w, h, rgba.len()), (3, 2, 24));
        let named_wrong = t.path().join("b.jpg");
        std::fs::copy(&p, &named_wrong).unwrap();
        assert!(super::decode_image(&named_wrong).is_ok());
        std::fs::write(&p, b"not an image").unwrap();
        assert!(super::decode_image(&p).is_err());
    }

    use super::*;

    fn lines(s: &[&str]) -> Vec<Vec<char>> {
        s.iter().map(|l| fold(l)).collect()
    }

    #[test]
    fn visible_pages_follow_the_scroll() {
        // Pages 100 px wide and 100 px high, 12 px around and between: page i starts at
        // 12 + 112 i.
        let r = [1.0_f32; 5];
        assert_eq!(visible_pages(&r, 100.0, 0.0, 50.0), 0..1);
        assert_eq!(visible_pages(&r, 100.0, 0.0, 150.0), 0..2);
        assert_eq!(visible_pages(&r, 100.0, 130.0, 50.0), 1..2);
        assert_eq!(visible_pages(&r, 100.0, 500.0, 300.0), 4..5);
        assert_eq!(visible_pages(&r, 100.0, 0.0, 10_000.0), 0..5);
        assert_eq!(visible_pages(&[], 100.0, 0.0, 100.0), 0..0);
    }

    #[test]
    fn zoom_steps_go_up_and_down_from_anywhere() {
        assert_eq!(next_zoom(1.0, true), 1.25);
        assert_eq!(next_zoom(1.0, false), 0.75);
        assert_eq!(next_zoom(0.4, true), 0.5);
        assert_eq!(next_zoom(0.4, false), 0.33);
        assert_eq!(next_zoom(8.0, true), 8.0);
        assert_eq!(next_zoom(0.01, false), 0.05);
        assert_eq!(saved_zoom(Some(&serde_json::json!({"zoom": 0.5}))), 0.5);
        assert_eq!(saved_zoom(None), 0.0);
    }

    #[test]
    fn tabs_expand_to_eight_columns() {
        assert_eq!(expand_tabs("a\tb"), "a       b");
        assert_eq!(expand_tabs("\tx\r"), "        x");
        assert_eq!(expand_tabs("plain"), "plain");
    }

    #[test]
    fn find_walks_forward_and_wraps() {
        let l = lines(&["Foo bar", "nothing", "a FOO b foo"]);
        let n = fold("foo");
        assert_eq!(find_in(&l, &n, None, false), Some((0, 0)));
        assert_eq!(find_in(&l, &n, Some((0, 0)), false), Some((2, 2)));
        assert_eq!(find_in(&l, &n, Some((2, 2)), false), Some((2, 8)));
        assert_eq!(find_in(&l, &n, Some((2, 8)), false), Some((0, 0)));
        assert_eq!(find_in(&l, &fold("zzz"), None, false), None);
    }

    #[test]
    fn find_walks_backward_and_wraps() {
        let l = lines(&["Foo bar", "nothing", "a FOO b foo"]);
        let n = fold("foo");
        assert_eq!(find_in(&l, &n, None, true), Some((2, 8)));
        assert_eq!(find_in(&l, &n, Some((2, 8)), true), Some((2, 2)));
        assert_eq!(find_in(&l, &n, Some((2, 2)), true), Some((0, 0)));
        assert_eq!(find_in(&l, &n, Some((0, 0)), true), Some((2, 8)));
    }

    #[test]
    fn find_one_match_finds_itself_again() {
        let l = lines(&["only here"]);
        assert_eq!(
            find_in(&l, &fold("here"), Some((0, 5)), false),
            Some((0, 5))
        );
        assert_eq!(find_in(&l, &fold("here"), Some((0, 5)), true), Some((0, 5)));
    }

    #[test]
    fn find_ignores_case_of_croatian_letters() {
        let l = lines(&["ŠUMA i čvor"]);
        assert_eq!(find_in(&l, &fold("šuma"), None, false), Some((0, 0)));
        assert_eq!(find_in(&l, &fold("ČVOR"), None, false), Some((0, 7)));
    }
}
