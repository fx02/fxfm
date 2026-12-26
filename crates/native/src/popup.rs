//! Small menus in the window (the webview's `popupMenu` and the hotlist's cascading menu): the
//! drive menu, the folder history, the right-click menu, Open with and the hotlist. One menu
//! at a time; it takes the keys while open. A line can open a submenu to its right.
//!
//! Keys: Up/Down (around the ends), Home/End, Enter picks (or opens a submenu), Right opens a
//! submenu, Left closes one, Escape closes one level (the last closes the menu), Tab closes,
//! a line's accelerator letter picks it. The mouse: hovering highlights, a click picks; a
//! press outside closes the menu.

use crate::app::App;
use crate::keys::{self, SlintMods};
use crate::{PopItem, PopLevel, PopupInfo};
use slint::{Model, ModelRc, VecModel};

/// One line of a menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub label: String,
    pub sep: bool,
    /// The char index in `label` of the accelerator letter (shown underlined).
    pub accel: Option<usize>,
    /// The lines of the submenu this line opens.
    pub sub: Option<Vec<Line>>,
    /// The hover tip (empty: none).
    pub tip: String,
}

impl Line {
    pub fn item(label: impl Into<String>) -> Line {
        Line {
            label: label.into(),
            ..Line::default()
        }
    }

    /// The line with a hover tip.
    pub fn tip(mut self, tip: impl Into<String>) -> Line {
        self.tip = tip.into();
        self
    }

    pub fn sep() -> Line {
        Line {
            sep: true,
            ..Line::default()
        }
    }

    fn accel_char(&self) -> Option<char> {
        self.accel
            .and_then(|i| self.label.chars().nth(i))
            .map(|c| c.to_lowercase().next().unwrap_or(c))
    }
}

/// Some(label) as a line, None as a separator.
pub fn lines(v: Vec<Option<String>>) -> Vec<Line> {
    v.into_iter()
        .map(|l| l.map_or_else(Line::sep, Line::item))
        .collect()
}

pub type Pick = Box<dyn FnOnce(&mut App, &[usize])>;

struct Level {
    lines: Vec<Line>,
    /// The highlighted line (never a separator).
    sel: usize,
}

pub struct Popup {
    /// The main menu, then each open submenu.
    levels: Vec<Level>,
    at: (f32, f32),
    /// Gets the index of the picked line at each level.
    pick: Pick,
    /// Main-menu lines that Delete acts on: the mounted SMB share to disconnect.
    delete: Vec<Option<String>>,
}

#[derive(Default)]
pub struct Popups {
    open: Option<Popup>,
    /// The lines changed (not only the highlight): the window needs them again.
    dirty: bool,
}

impl Popups {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// The next selectable line from `from` going `dir` (wrapping), if any.
fn step(lines: &[Line], from: usize, dir: isize) -> Option<usize> {
    let n = lines.len() as isize;
    (1..=n)
        .map(|k| (from as isize + dir * k).rem_euclid(n) as usize)
        .find(|&i| !lines[i].sep)
}

fn first(lines: &[Line]) -> Option<usize> {
    lines.iter().position(|l| !l.sep)
}

impl Popup {
    fn top(&mut self) -> &mut Level {
        self.levels.last_mut().expect("a menu has a level")
    }

    fn path(&self) -> Vec<usize> {
        self.levels.iter().map(|l| l.sel).collect()
    }
}

impl App {
    /// Opens a menu at `at` (window coordinates) with line `sel` highlighted; `pick` gets the
    /// chosen line's index at each level. Nothing opens without a selectable line.
    pub fn popup(
        &mut self,
        at: (f32, f32),
        lines: Vec<Line>,
        sel: usize,
        pick: impl FnOnce(&mut App, &[usize]) + 'static,
    ) {
        let Some(f) = first(&lines) else {
            return;
        };
        let sel = if lines.get(sel).is_some_and(|l| !l.sep) {
            sel
        } else {
            f
        };
        self.popups.open = Some(Popup {
            levels: vec![Level { lines, sel }],
            at,
            pick: Box::new(pick),
            delete: Vec::new(),
        });
        self.popups.dirty = true;
    }

    /// For the open menu: the share Delete disconnects on each main-menu line.
    pub fn popup_delete(&mut self, names: Vec<Option<String>>) {
        if let Some(p) = &mut self.popups.open {
            p.delete = names;
        }
    }

    pub fn popup_close(&mut self) {
        if self.popups.open.take().is_some() {
            self.popups.dirty = true;
        }
    }

    /// Picks the highlighted line of the deepest level: opens its submenu, or runs the pick.
    fn popup_run(&mut self) {
        let Some(p) = &mut self.popups.open else {
            return;
        };
        let lv = p.top();
        let line = &lv.lines[lv.sel];
        if let Some(sub) = &line.sub {
            if let Some(f) = first(sub) {
                let sub = sub.clone();
                p.levels.push(Level { lines: sub, sel: f });
                self.popups.dirty = true;
            }
            return;
        }
        let p = self.popups.open.take().expect("checked above");
        self.popups.dirty = true;
        let path = p.path();
        (p.pick)(self, &path);
    }

    /// A click on line `i` of level `level`.
    pub fn popup_pick(&mut self, level: usize, i: usize) {
        self.popup_hover(level, i);
        let ok = self
            .popups
            .open
            .as_ref()
            .is_some_and(|p| p.levels.len() == level + 1 && p.levels[level].sel == i);
        if ok {
            self.popup_run();
        }
    }

    /// The pointer over line `i` of level `level`: highlights it and closes deeper levels.
    pub fn popup_hover(&mut self, level: usize, i: usize) {
        let Some(p) = &mut self.popups.open else {
            return;
        };
        let Some(lv) = p.levels.get_mut(level) else {
            return;
        };
        if lv.lines.get(i).is_some_and(|l| !l.sep) {
            lv.sel = i;
            if p.levels.len() > level + 1 {
                p.levels.truncate(level + 1);
                self.popups.dirty = true;
            }
        }
    }

    /// A key while a menu is open; every key is taken.
    pub fn popup_key(&mut self, text: &str, m: SlintMods) -> bool {
        let code = keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        let Some(p) = &mut self.popups.open else {
            return false;
        };
        let depth = p.levels.len();
        let plain = !(m.control || m.alt || m.meta);
        match code.as_deref() {
            Some("Escape") | Some("ArrowLeft") if depth > 1 => {
                p.levels.pop();
                self.popups.dirty = true;
            }
            Some("Escape") | Some("Tab") => self.popup_close(),
            Some("ArrowLeft") => {}
            Some("ArrowDown") => {
                let lv = p.top();
                lv.sel = step(&lv.lines, lv.sel, 1).unwrap_or(lv.sel);
            }
            Some("ArrowUp") => {
                let lv = p.top();
                lv.sel = step(&lv.lines, lv.sel, -1).unwrap_or(lv.sel);
            }
            Some("Home") => {
                let lv = p.top();
                lv.sel = first(&lv.lines).unwrap_or(lv.sel);
            }
            Some("End") => {
                let lv = p.top();
                lv.sel = step(&lv.lines, 0, -1).unwrap_or(lv.sel);
            }
            Some("ArrowRight") => {
                let lv = p.top();
                if lv.lines[lv.sel].sub.is_some() {
                    self.popup_run();
                }
            }
            Some("Enter") => self.popup_run(),
            Some("Delete") if depth == 1 => {
                // The drive menu: disconnect a mounted SMB share without leaving the keyboard.
                if let Some(name) = p.delete.get(p.levels[0].sel).cloned().flatten() {
                    self.popup_close();
                    self.disconnect_share(&name);
                }
            }
            _ if plain => {
                // An accelerator letter picks its line.
                let mut cs = text.chars();
                if let (Some(c), None) = (cs.next(), cs.next()) {
                    let c = c.to_lowercase().next().unwrap_or(c);
                    let lv = p.top();
                    if let Some(i) = lv.lines.iter().position(|l| l.accel_char() == Some(c)) {
                        lv.sel = i;
                        self.popup_run();
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Puts the menu on screen; true while one is open.
    pub(crate) fn render_popup(&mut self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let dirty = std::mem::take(&mut self.popups.dirty);
        let Some(p) = &self.popups.open else {
            if dirty {
                ui.set_popup(PopupInfo::default());
            }
            return false;
        };
        let now = ui.get_popup();
        let levels: Vec<PopLevel> = p
            .levels
            .iter()
            .enumerate()
            .map(|(k, lv)| {
                // Unchanged lines keep their model (rows under the pointer stay put).
                let items = match now.levels.row_data(k) {
                    Some(old) if !dirty => old.items,
                    _ => ModelRc::new(VecModel::from(items_of(&lv.lines))),
                };
                PopLevel {
                    items,
                    sel: lv.sel as i32,
                }
            })
            .collect();
        ui.set_popup(PopupInfo {
            open: true,
            x: p.at.0,
            y: p.at.1,
            levels: ModelRc::new(VecModel::from(levels)),
        });
        true
    }
}

fn items_of(lines: &[Line]) -> Vec<PopItem> {
    let (mut items, mut seps) = (0, 0);
    lines
        .iter()
        .map(|l| {
            let chars: Vec<char> = l.label.chars().collect();
            let (pre, ch, post) = match l.accel.filter(|&i| i < chars.len()) {
                Some(i) => (
                    chars[..i].iter().collect::<String>(),
                    chars[i].to_string(),
                    chars[i + 1..].iter().collect::<String>(),
                ),
                None => (l.label.clone(), String::new(), String::new()),
            };
            // Spaces next to the letter would be dropped at a text's edge: keep them.
            let (pre, post) = (pre.replace(' ', "\u{a0}"), post.replace(' ', "\u{a0}"));
            let it = PopItem {
                pre: pre.into(),
                accel: ch.into(),
                post: post.into(),
                sep: l.sep,
                sub: l.sub.is_some(),
                tip: l.tip.as_str().into(),
                items_before: items,
                seps_before: seps,
            };
            if l.sep {
                seps += 1;
            } else {
                items += 1;
            }
            it
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_skips_separators_and_wraps() {
        let l = lines(vec![
            Some("a".into()),
            None,
            Some("b".into()),
            Some("c".into()),
        ]);
        assert_eq!(step(&l, 0, 1), Some(2));
        assert_eq!(step(&l, 2, -1), Some(0));
        assert_eq!(step(&l, 3, 1), Some(0));
        assert_eq!(step(&l, 0, -1), Some(3));
        let none = lines(vec![None]);
        assert_eq!(step(&none, 0, 1), None);
    }

    #[test]
    fn accelerator_is_split_out() {
        let mut l = Line::item("Add current dir");
        l.accel = Some(4);
        assert_eq!(l.accel_char(), Some('c'));
        let it = &items_of(&[l])[0];
        assert_eq!(
            (it.pre.as_str(), it.accel.as_str(), it.post.as_str()),
            ("Add\u{a0}", "c", "urrent\u{a0}dir")
        );
    }
}
