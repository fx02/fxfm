//! The panel's thumbnail view (TC Ctrl+Shift+F1): the entries as tiles in a grid, a picture of
//! each image file (from the backend's `thumbs`) and the file's icon otherwise.

use crate::app::App;
use fxfm_ui_model::panel::PanelKey;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

/// Pixels of a generated picture's longer side for a tile picture of `side` points: twice
/// that for HiDPI screens, at least 128 and at most 512.
pub fn picture_px(side: f32) -> u32 {
    ((side * 2.0).round() as u32).clamp(128, 512)
}
/// Memory the finished pictures may take (RGBA); the oldest go first.
const CACHE_BYTES: usize = 48 * 1024 * 1024;
/// Entries kept at most (failed files cost no pixels but still a key).
const CACHE_ENTRIES: usize = 4000;

/// The grid for a list `width`×`height` at list font size `font` and row height `row_h`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    /// Tile rows that fit whole (at least one).
    pub rows: usize,
    pub tile_w: f32,
    pub tile_h: f32,
    /// Side of the square the picture is drawn in.
    pub picture: f32,
}

impl Grid {
    /// `picture`: side of a tile's picture (`Settings::thumb_px`).
    pub fn new(width: f32, height: f32, font: f32, row_h: f32, picture: f32) -> Grid {
        let picture = picture.round();
        let tile_w = (picture + font * 2.5).max(font * 8.5).round();
        let tile_h = (picture + row_h + 10.0).round();
        Grid {
            cols: ((width / tile_w).floor() as usize).max(1),
            rows: ((height / tile_h).floor() as usize).max(1),
            tile_w,
            tile_h,
            picture,
        }
    }

    /// Tiles on one screen.
    pub fn page(&self) -> usize {
        self.cols * self.rows
    }

    /// The first tile shown so that `cursor` is on screen, starting from `top` (always the
    /// start of a tile row).
    pub fn scroll(&self, top: usize, cursor: usize, n: usize) -> usize {
        let row_of = |k: usize| k / self.cols;
        let mut first = row_of(top);
        let cur = row_of(cursor);
        if cur < first {
            first = cur;
        } else if cur >= first + self.rows {
            first = cur + 1 - self.rows;
        }
        let last_first = row_of(n.saturating_sub(1)).saturating_sub(self.rows - 1);
        first.min(last_first) * self.cols
    }

    /// Where a key moves the cursor: arrows by one tile (Up/Down by a row), pages by a screen.
    pub fn key(&self, key: PanelKey, cursor: usize, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let (c, last) = (cursor as i64, n as i64 - 1);
        let to = match key {
            PanelKey::Left => c - 1,
            PanelKey::Right => c + 1,
            PanelKey::Up if c < self.cols as i64 => c,
            PanelKey::Up => c - self.cols as i64,
            PanelKey::Down
                if c + self.cols as i64 > last
                    && c / self.cols as i64 == last / self.cols as i64 =>
            {
                c
            }
            PanelKey::Down => c + self.cols as i64,
            PanelKey::PageUp => c - self.page() as i64,
            PanelKey::PageDown => c + self.page() as i64,
            PanelKey::Home => 0,
            PanelKey::End => last,
        };
        to.clamp(0, last) as usize
    }

    /// The shown tile at point `x`, `y` of the list (from 0), if there is one.
    pub fn hit(&self, x: f32, y: f32, shown: usize) -> Option<usize> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let col = (x / self.tile_w) as usize;
        if col >= self.cols {
            return None;
        }
        let k = (y / self.tile_h) as usize * self.cols + col;
        (k < shown).then_some(k)
    }
}

/// Wanted pictures (key, path, pixels), drawn one at a time by one worker.
type Queue = Arc<Mutex<(VecDeque<(String, String, u32)>, bool)>>;

/// The pictures drawn so far, by file and version (None: the file has no picture), and the
/// ones queued or being drawn.
#[derive(Default)]
pub struct Pictures {
    map: HashMap<String, Option<slint::Image>>,
    /// Finished keys, oldest first (what goes when the cache is full).
    order: VecDeque<String>,
    bytes: usize,
    pending: HashSet<String>,
    /// Picture keys on screen in each panel: never evicted, so large pictures on a large
    /// screen do not push each other out and get drawn again forever.
    shown: [HashSet<String>; 2],
    /// The queue and whether the worker runs, under one lock.
    queue: Queue,
}

/// The cache key of a local file's picture: path, size, change time and picture pixels.
pub fn picture_key(path: &str, size: u64, modified: Option<i64>, px: u32) -> String {
    format!("{path}\u{0}{size}\u{0}{}\u{0}{px}", modified.unwrap_or(0))
}

/// The picture of the file at `loc`: a local file directly; a file in an archive from a copy
/// extracted into a temp folder (removed again). No password is asked: a protected archive
/// gives none.
fn picture_of(
    vfs: &fxfm_core::vfs::Ctx,
    loc: &str,
    px: u32,
) -> Option<fxfm_backend::thumbs::Thumb> {
    if fxfm_ui_model::location::archive_of(loc).is_none() {
        return fxfm_backend::thumbs::thumbnail(loc, px);
    }
    let copy = fxfm_core::vfs::materialize(vfs, loc, "thumb").ok()?;
    let thumb = fxfm_backend::thumbs::thumbnail(&copy.to_string_lossy(), px);
    if let Some(dir) = copy.parent() {
        vfs.cleanup_dir(dir);
    }
    thumb
}

/// Pixel bytes of a picture.
fn image_bytes(img: &Option<slint::Image>) -> usize {
    img.as_ref().map_or(0, |i| {
        let s = i.size();
        s.width as usize * s.height as usize * 4
    })
}

impl Pictures {
    /// Some: finished (the picture, or None for a file without one); None: not drawn yet.
    pub fn get(&self, key: &str) -> Option<&Option<slint::Image>> {
        self.map.get(key)
    }

    fn finished(&mut self, key: String, img: Option<slint::Image>) {
        self.pending.remove(&key);
        if self.map.contains_key(&key) {
            return;
        }
        self.bytes += image_bytes(&img);
        self.map.insert(key.clone(), img);
        self.order.push_back(key);
        // Oldest first, skipping (and keeping) what is on screen; one pass at most.
        let mut left = self.order.len();
        while (self.bytes > CACHE_BYTES || self.order.len() > CACHE_ENTRIES) && left > 0 {
            left -= 1;
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if self.shown.iter().any(|s| s.contains(&old)) {
                self.order.push_back(old);
                continue;
            }
            if let Some(img) = self.map.remove(&old) {
                self.bytes -= image_bytes(&img);
            }
        }
    }
}

impl App {
    /// Asks for the pictures of the tiles on screen now (`wanted`: key, path, all not drawn
    /// yet), drawn `px` pixels on the longer side. Queued pictures no longer on screen are
    /// dropped (unless the other panel shows them); the worker draws the rest in order and each
    /// shows when it is done.
    /// `side`'s `shown`: every picture key on its screen now (kept in the cache).
    pub(crate) fn fetch_pictures(
        &mut self,
        side: usize,
        shown: HashSet<String>,
        wanted: Vec<(String, String)>,
        px: u32,
    ) {
        let pics = &mut self.pictures;
        pics.shown[side % 2] = shown;
        if wanted.is_empty() && pics.pending.is_empty() {
            return;
        }
        let on_screen: HashSet<&str> = wanted.iter().map(|(k, _)| k.as_str()).collect();
        let other = &pics.shown[(side + 1) % 2];
        let start = {
            let mut q = pics.queue.lock().unwrap_or_else(|e| e.into_inner());
            // The other panel's queued pictures stay: they are still on its screen.
            q.0.retain(|(k, _, _)| {
                let keep = on_screen.contains(k.as_str()) || other.contains(k);
                if !keep {
                    pics.pending.remove(k);
                }
                keep
            });
            for (k, path) in &wanted {
                if pics.pending.insert(k.clone()) {
                    q.0.push_back((k.clone(), path.clone(), px));
                }
            }
            let start = !q.1 && !q.0.is_empty();
            if start {
                q.1 = true;
            }
            start
        };
        if !start {
            return;
        }
        let queue = pics.queue.clone();
        let vfs = self.state.vfs.clone();
        std::thread::spawn(move || loop {
            let next = {
                let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                let next = q.0.pop_front();
                if next.is_none() {
                    q.1 = false;
                }
                next
            };
            let Some((key, path, px)) = next else {
                break;
            };
            let thumb = picture_of(&vfs, &path, px);
            crate::app::later(move |app| {
                let img = thumb.map(|t| {
                    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        &t.rgba, t.width, t.height,
                    );
                    slint::Image::from_rgba8(buf)
                });
                app.pictures.finished(key, img);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cols: usize, rows: usize) -> Grid {
        Grid {
            cols,
            rows,
            tile_w: 100.0,
            tile_h: 120.0,
            picture: 80.0,
        }
    }

    #[test]
    fn grid_fits_the_list() {
        let g = Grid::new(450.0, 400.0, 13.0, 19.0, 78.0);
        assert_eq!((g.tile_w, g.picture), (111.0, 78.0));
        assert_eq!(g.cols, 4);
        assert_eq!(g.rows, 3);
        assert_eq!(Grid::new(10.0, 10.0, 13.0, 19.0, 78.0).page(), 1);
        // A large picture widens the tile; a small one keeps the name's width.
        let big = Grid::new(450.0, 400.0, 13.0, 19.0, 192.0);
        assert_eq!(
            (big.tile_w, big.tile_h, big.cols, big.rows),
            (225.0, 221.0, 2, 1)
        );
        assert_eq!(Grid::new(450.0, 400.0, 13.0, 19.0, 32.0).tile_w, 111.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pictures_come_out_of_archives_and_the_copy_goes() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("p.png");
        std::fs::write(&png, fxfm_backend::icons::icon_png("dir").unwrap()).unwrap();
        let ok = std::process::Command::new("zip")
            .current_dir(dir.path())
            .args(["-q", "a.zip", "p.png"])
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "zip made the test archive");
        let temp = dir.path().join("temp");
        std::fs::create_dir(&temp).unwrap();
        let vfs = fxfm_core::vfs::Ctx::new(temp.clone());
        let loc = format!("{}/a.zip/p.png", dir.path().display());
        let t = picture_of(&vfs, &loc, 128).expect("a picture from the zip");
        assert!(t.width > 0 && t.width <= 128);
        assert_eq!(
            std::fs::read_dir(&temp).unwrap().count(),
            0,
            "the copy is removed"
        );
        assert!(picture_of(
            &vfs,
            &format!("{}/a.zip/none.png", dir.path().display()),
            128
        )
        .is_none());
    }

    #[test]
    fn picture_pixels_follow_the_tile() {
        assert_eq!(picture_px(78.0), 156);
        assert_eq!(picture_px(32.0), 128);
        assert_eq!(picture_px(256.0), 512);
        assert_eq!(picture_px(400.0), 512);
    }

    #[test]
    fn keys_move_in_the_grid() {
        let g = grid(4, 2);
        assert_eq!(g.key(PanelKey::Right, 0, 10), 1);
        assert_eq!(g.key(PanelKey::Left, 0, 10), 0);
        assert_eq!(g.key(PanelKey::Down, 1, 10), 5);
        assert_eq!(g.key(PanelKey::Up, 5, 10), 1);
        assert_eq!(g.key(PanelKey::Up, 2, 10), 2);
        // Down into the short last row lands on its last tile; on the last row it stays.
        assert_eq!(g.key(PanelKey::Down, 7, 10), 9);
        assert_eq!(g.key(PanelKey::Down, 9, 10), 9);
        assert_eq!(g.key(PanelKey::PageDown, 0, 10), 8);
        assert_eq!(g.key(PanelKey::End, 0, 10), 9);
        assert_eq!(g.key(PanelKey::Home, 9, 10), 0);
        assert_eq!(g.key(PanelKey::Down, 0, 0), 0);
    }

    #[test]
    fn scroll_keeps_the_cursor_shown() {
        let g = grid(4, 2);
        assert_eq!(g.scroll(0, 3, 20), 0);
        assert_eq!(g.scroll(0, 9, 20), 4);
        assert_eq!(g.scroll(12, 1, 20), 0);
        // Never past the last screen; an unaligned top snaps to its row.
        assert_eq!(g.scroll(16, 17, 20), 12);
        assert_eq!(g.scroll(6, 6, 20), 4);
    }

    #[test]
    fn cache_drops_the_oldest() {
        let mut p = Pictures::default();
        let img = || {
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(1024, 1024);
            Some(slint::Image::from_rgba8(buf))
        };
        p.pending.insert("a".into());
        p.finished("a".into(), img());
        assert!(p.pending.is_empty());
        for k in 0..12 {
            p.finished(format!("k{k}"), img());
        }
        assert!(p.bytes <= CACHE_BYTES);
        assert!(p.get("a").is_none(), "the oldest went first");
        assert!(p.get("k11").is_some());
        p.finished("none".into(), None);
        assert_eq!(p.get("none"), Some(&None));
    }

    #[test]
    fn pictures_on_screen_stay_cached() {
        let mut p = Pictures::default();
        let img = || {
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(1024, 1024);
            Some(slint::Image::from_rgba8(buf))
        };
        // More on screen than the budget holds: none of them is pushed out.
        p.shown[0] = (0..16).map(|k| format!("s{k}")).collect();
        for k in 0..16 {
            p.finished(format!("s{k}"), img());
        }
        assert!((0..16).all(|k| p.get(&format!("s{k}")).is_some()));
        // Off-screen ones go first once there are any.
        p.finished("off".into(), img());
        assert!(p.get("off").is_none());
    }

    #[test]
    fn hit_finds_the_tile() {
        let g = grid(4, 2);
        assert_eq!(g.hit(150.0, 10.0, 8), Some(1));
        assert_eq!(g.hit(50.0, 130.0, 8), Some(4));
        assert_eq!(g.hit(50.0, 130.0, 3), None);
        assert_eq!(g.hit(450.0, 10.0, 8), None);
    }
}
