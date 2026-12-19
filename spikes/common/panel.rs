//! Shared by both prototypes: a panel of fake entries with a TC cursor, and the measurements.

use std::time::Instant;

pub struct Entry {
    pub name: String,
    pub size: String,
    pub date: String,
    pub dir: bool,
}

pub struct Panel {
    pub path: String,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    pub top: usize,
    pub marked: Vec<bool>,
}

pub enum Nav {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Mark,
    Wheel(i64),
}

impl Panel {
    /// `n` entries (SPIKE_ROWS overrides it, to measure the toolkit without the data).
    pub fn fake(path: &str, n: usize, seed: u64) -> Panel {
        let n = std::env::var("SPIKE_ROWS").ok().and_then(|s| s.parse().ok()).unwrap_or(n);
        let mut x = seed;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let words = ["report", "photo", "invoice", "notes", "backup", "build", "draft", "music", "video", "data"];
        let exts = ["txt", "jpg", "pdf", "md", "zip", "rs", "docx", "mp3", "mkv", "json"];
        let entries = (0..n)
            .map(|i| {
                let dir = i < n / 20;
                let w = words[(rnd() % 10) as usize];
                let r = rnd();
                Entry {
                    name: if dir {
                        format!("{w}_{i:06}")
                    } else {
                        format!("{w}_{i:06}.{}", exts[(r % 10) as usize])
                    },
                    size: if dir { "<DIR>".into() } else { group(r % 50_000_000) },
                    date: format!("{:02}.{:02}.2026 {:02}:{:02}", r % 28 + 1, r % 12 + 1, r % 24, r % 60),
                    dir,
                }
            })
            .collect();
        Panel { path: path.into(), entries, cursor: 0, top: 0, marked: vec![false; n] }
    }

    /// Moves the cursor; `rows` = rows that fit in the list.
    pub fn nav(&mut self, nav: Nav, rows: usize) {
        let rows = rows.max(1);
        let last = self.entries.len().saturating_sub(1);
        match nav {
            Nav::Up => self.cursor = self.cursor.saturating_sub(1),
            Nav::Down => self.cursor = (self.cursor + 1).min(last),
            Nav::PageUp => self.cursor = self.cursor.saturating_sub(rows - 1),
            Nav::PageDown => self.cursor = (self.cursor + rows - 1).min(last),
            Nav::Home => self.cursor = 0,
            Nav::End => self.cursor = last,
            Nav::Mark => {
                self.marked[self.cursor] = !self.marked[self.cursor];
                self.cursor = (self.cursor + 1).min(last);
            }
            Nav::Wheel(d) => {
                let top = (self.top as i64 + d).clamp(0, (self.entries.len().saturating_sub(rows)) as i64);
                self.top = top as usize;
                self.cursor = self.cursor.clamp(self.top, (self.top + rows - 1).min(last));
                return;
            }
        }
        self.fit(rows);
    }

    /// Keeps the cursor visible.
    pub fn fit(&mut self, rows: usize) {
        let rows = rows.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + rows {
            self.top = self.cursor + 1 - rows;
        }
    }
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// SPIKE_AUTOSCROLL=<seconds>: move the cursor down every frame for that long, then report.
pub struct Bench {
    pub start: Instant,
    pub first_frame: Option<f64>,
    pub autoscroll: Option<f64>,
    pub frames: u64,
    pub done: bool,
}

impl Bench {
    pub fn new(start: Instant) -> Bench {
        let autoscroll = std::env::var("SPIKE_AUTOSCROLL").ok().and_then(|s| s.parse().ok());
        Bench { start, first_frame: None, autoscroll, frames: 0, done: false }
    }

    pub fn frame(&mut self) {
        if self.first_frame.is_none() {
            let t = self.start.elapsed().as_secs_f64();
            self.first_frame = Some(t);
            eprintln!("spike: first frame after {:.0} ms", t * 1000.0);
        }
        self.frames += 1;
    }

    /// True while autoscrolling (after the first second, so start-up is measured apart).
    pub fn scrolling(&mut self) -> bool {
        let (Some(secs), Some(first)) = (self.autoscroll, self.first_frame) else {
            return false;
        };
        let t = self.start.elapsed().as_secs_f64() - first - 1.0;
        if t < 0.0 {
            return false;
        }
        if t > secs {
            if !self.done {
                self.done = true;
                eprintln!("spike: autoscroll done, {} frames", self.frames);
            }
            return false;
        }
        true
    }
}
