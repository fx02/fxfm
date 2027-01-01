//! Questions and prompts: one modal dialog at a time, the rest wait in order (as the webview's
//! `dialog()`). A dialog's answer goes to the continuation it was opened with.
//!
//! Keys (TC): Enter presses the focused button (else the default one), Escape cancels, Tab
//! moves between the field and the buttons, Left/Right walk the buttons, a button's own key
//! (F2 Queue) presses it.

use crate::app::App;
use crate::keys::{self, SlintMods};
use crate::{DialogInfo, DlgButton, TableRow};
use slint::{ModelRc, SharedString, VecModel};

pub struct Btn {
    pub label: String,
    /// What the continuation gets; None: the cancel button.
    pub value: Option<&'static str>,
    /// A key that presses it ("F2").
    pub key: Option<&'static str>,
}

impl Btn {
    pub fn new(label: &str, value: Option<&'static str>) -> Btn {
        Btn {
            label: label.into(),
            value,
            key: None,
        }
    }
}

pub struct Spec {
    pub title: String,
    pub lines: Vec<String>,
    /// A text field with this text.
    pub input: Option<String>,
    /// Selected part of the field (byte offsets); None: all of it.
    pub select: Option<(usize, usize)>,
    pub buttons: Vec<Btn>,
    /// The button Enter presses.
    pub default: usize,
    pub danger: bool,
    /// The job this question belongs to (closed when the job ends).
    pub job: Option<u64>,
    /// A table under the lines (Up/Down/PgUp/PgDn scroll it).
    pub table: Option<Table>,
    /// The field holds a password (shown as dots).
    pub secret: bool,
    /// A list to pick from: every button but the last is a row of a vertical list (Up/Down
    /// move), the last (Cancel) stays at the bottom.
    pub choice: bool,
}

impl Spec {
    pub fn new(title: &str, lines: Vec<String>, buttons: Vec<Btn>) -> Spec {
        Spec {
            title: title.into(),
            lines,
            input: None,
            select: None,
            buttons,
            default: 0,
            danger: false,
            job: None,
            table: None,
            secret: false,
            choice: false,
        }
    }
}

/// A dialog's table: column heads, widths in em (0: takes the rest), rows.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub head: Vec<String>,
    pub widths: Vec<f32>,
    pub rows: Vec<Vec<String>>,
}

/// The button pressed (None: cancelled) and the field's text.
pub struct Answer {
    pub value: Option<&'static str>,
    pub text: String,
}

pub type Then = Box<dyn FnOnce(&mut App, Answer)>;

/// Button values for the rows of a choice list (`Spec::choice`), at most 64 rows.
pub const ROWS: [&str; 64] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31", "32",
    "33", "34", "35", "36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46", "47", "48",
    "49", "50", "51", "52", "53", "54", "55", "56", "57", "58", "59", "60", "61", "62", "63",
];

/// A table row as one spoken line: `Head: cell, Head: cell`, empty cells left out.
fn table_row_label(head: &[String], cells: &[String]) -> String {
    cells
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.trim().is_empty())
        .map(|(i, c)| match head.get(i).filter(|h| !h.is_empty()) {
            Some(h) => format!("{h}: {c}"),
            None => c.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn yes_no() -> Vec<Btn> {
    vec![Btn::new("Yes", Some("yes")), Btn::new("No", None)]
}

pub fn ok_cancel() -> Vec<Btn> {
    vec![Btn::new("OK", Some("ok")), Btn::new("Cancel", None)]
}

/// Waiting and open dialogs (the first one is shown) and where its keys go.
#[derive(Default)]
pub struct Dialogs {
    queue: std::collections::VecDeque<(Spec, Then)>,
    /// -1: the field, else a button index.
    focus: i32,
    /// The front dialog was put on screen (its text and focus set).
    shown: bool,
    /// The table's first shown row.
    top: i32,
}

impl Dialogs {
    pub fn is_open(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The dialog on screen, to change what it shows (a live table).
    pub fn front_mut(&mut self) -> Option<&mut Spec> {
        self.queue.front_mut().map(|(s, _)| s)
    }
}

impl App {
    /// Opens `spec` (after the dialogs already waiting); `then` gets the answer.
    pub fn ask(&mut self, spec: Spec, then: impl FnOnce(&mut App, Answer) + 'static) {
        self.dialogs.queue.push_back((spec, Box::new(then)));
    }

    /// A table with an OK button (Help -> Keyboard shortcuts).
    pub fn show_table(&mut self, title: &str, head: [&str; 3], rows: Vec<[String; 3]>) {
        let mut spec = Spec::new(title, vec![], vec![Btn::new("OK", Some("ok"))]);
        spec.table = Some(Table {
            head: head.map(str::to_string).to_vec(),
            widths: vec![9.0, 0.0, 14.0],
            rows: rows.into_iter().map(|r| r.to_vec()).collect(),
        });
        self.ask(spec, |_, _| {});
    }

    pub fn message(&mut self, title: &str, text: &str) {
        let lines = text.lines().map(str::to_string).collect();
        self.ask(
            Spec::new(title, lines, vec![Btn::new("OK", Some("ok"))]),
            |_, _| {},
        );
    }

    /// A one-line prompt; `then` gets the trimmed text, or None (cancelled or empty).
    pub fn prompt(
        &mut self,
        title: &str,
        text: Option<String>,
        input: &str,
        select: Option<(usize, usize)>,
        then: impl FnOnce(&mut App, Option<String>) + 'static,
    ) {
        let mut spec = Spec::new(title, text.into_iter().collect(), ok_cancel());
        spec.input = Some(input.to_string());
        spec.select = select;
        self.ask(spec, move |app, a| {
            let t = a.text.trim().to_string();
            then(app, (a.value.is_some() && !t.is_empty()).then_some(t));
        });
    }

    /// Drops the questions of job `id` (it ended): the open one closes without an answer.
    pub fn close_job_dialogs(&mut self, id: u64) {
        let front_is_job = self
            .dialogs
            .queue
            .front()
            .is_some_and(|(s, _)| s.job == Some(id));
        self.dialogs.queue.retain(|(s, _)| s.job != Some(id));
        if front_is_job {
            self.dialogs.shown = false;
        }
    }

    fn finish_dialog(&mut self, value: Option<&'static str>) {
        let Some((_, then)) = self.dialogs.queue.pop_front() else {
            return;
        };
        let text = self
            .ui
            .upgrade()
            .map(|u| u.get_dialog_text().to_string())
            .unwrap_or_default();
        self.dialogs.shown = false;
        then(self, Answer { value, text });
    }

    fn press(&mut self, i: usize) {
        let Some((spec, _)) = self.dialogs.queue.front() else {
            return;
        };
        let value = spec.buttons.get(i).and_then(|b| b.value);
        self.finish_dialog(value);
    }

    pub fn dialog_button(&mut self, i: usize) {
        self.press(i);
    }

    /// A key while a dialog is open; true when it was used.
    pub fn dialog_key(&mut self, text: &str, m: SlintMods) -> bool {
        let Some((spec, _)) = self.dialogs.queue.front() else {
            return false;
        };
        let code = keys::key_event(text, m, crate::physical::take_code()).map(|e| e.code);
        if std::env::var_os("FXFM_KEYLOG").is_some() {
            eprintln!("fxfm-native: dialog key {code:?}");
        }
        let plain = !(m.control || m.alt || m.meta || m.shift);
        let n = spec.buttons.len() as i32;
        let has_input = spec.input.is_some();
        if let Some(Table { rows, .. }) = &spec.table {
            let page = 15;
            let max = rows.len().saturating_sub(page) as i32;
            let d = match code.as_deref() {
                Some("ArrowDown") => 1,
                Some("ArrowUp") => -1,
                Some("PageDown") => page as i32 - 1,
                Some("PageUp") => 1 - page as i32,
                _ => 0,
            };
            if d != 0 {
                self.dialogs.top = (self.dialogs.top + d).clamp(0, max);
                return true;
            }
        }
        match code.as_deref() {
            // As a macOS alert: Cmd+C (Ctrl+C) copies the title and the message (not from the
            // field, which copies its own selection).
            Some("KeyC")
                if (m.meta || m.control) && !m.alt && !(has_input && self.dialogs.focus < 0) =>
            {
                let text = std::iter::once(spec.title.as_str())
                    .chain(spec.lines.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join("\n");
                let state = self.state.clone();
                std::thread::spawn(move || {
                    fxfm_backend::clipboard::clipboard_write(&state.host, text, &[]);
                });
            }
            Some("Escape") => self.finish_dialog(None),
            Some("Enter") => {
                let i = if self.dialogs.focus >= 0 {
                    self.dialogs.focus as usize
                } else {
                    spec.default
                };
                self.press(i);
            }
            Some("Tab") => {
                // Field → buttons → field (Shift+Tab backwards).
                let lo = if has_input { -1 } else { 0 };
                let mut f = self.dialogs.focus + if m.shift { -1 } else { 1 };
                if f >= n {
                    f = lo;
                } else if f < lo {
                    f = n - 1;
                }
                self.dialogs.focus = f;
                self.focus_changed = true;
            }
            Some(k @ ("ArrowUp" | "ArrowDown")) if spec.choice && n > 0 => {
                let d = if k == "ArrowDown" { 1 } else { n - 1 };
                self.dialogs.focus = (self.dialogs.focus.max(0) + d) % n;
            }
            Some(k @ ("ArrowLeft" | "ArrowRight")) if self.dialogs.focus >= 0 && n > 0 => {
                let d = if k == "ArrowRight" { 1 } else { n - 1 };
                self.dialogs.focus = (self.dialogs.focus + d) % n;
            }
            Some(k) if plain => {
                let Some(i) = spec.buttons.iter().position(|b| b.key == Some(k)) else {
                    return false;
                };
                self.press(i);
            }
            _ => return false,
        }
        true
    }

    /// Puts the front dialog on screen; returns where keys should go (see `focus-target`).
    pub(crate) fn render_dialog(&mut self) -> Option<(i32, (usize, usize))> {
        let ui = self.ui.upgrade()?;
        let Some((spec, _)) = self.dialogs.queue.front() else {
            ui.set_dialog(DialogInfo::default());
            return None;
        };
        let mut sel = (0, 0);
        if !self.dialogs.shown {
            self.dialogs.shown = true;
            self.dialogs.top = 0;
            self.dialogs.focus = if spec.input.is_some() {
                -1
            } else {
                spec.default as i32
            };
            let text = spec.input.clone().unwrap_or_default();
            sel = spec.select.unwrap_or((0, text.len()));
            ui.set_dialog_text(SharedString::from(text));
            self.focus_changed = true;
        }
        let buttons: Vec<DlgButton> = spec
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| DlgButton {
                label: b.label.as_str().into(),
                focused: self.dialogs.focus == i as i32,
            })
            .collect();
        let lines: Vec<SharedString> = spec.lines.iter().map(|l| l.as_str().into()).collect();
        let (head, widths, rows) = match &spec.table {
            Some(t) => (
                t.head
                    .iter()
                    .map(|c| SharedString::from(c.as_str()))
                    .collect(),
                t.widths.clone(),
                t.rows
                    .iter()
                    .map(|r| TableRow {
                        label: table_row_label(&t.head, r).into(),
                        cells: ModelRc::new(VecModel::from(
                            r.iter()
                                .map(|c| SharedString::from(c.as_str()))
                                .collect::<Vec<_>>(),
                        )),
                    })
                    .collect(),
            ),
            None => (vec![], vec![], vec![]),
        };
        ui.set_dialog(DialogInfo {
            open: true,
            title: spec.title.as_str().into(),
            lines: ModelRc::new(VecModel::from(lines)),
            has_input: spec.input.is_some(),
            secret: spec.secret,
            choice: spec.choice,
            buttons: ModelRc::new(VecModel::from(buttons)),
            danger: spec.danger,
            table_head: ModelRc::new(VecModel::from(head)),
            table_widths: ModelRc::new(VecModel::from(widths)),
            table: ModelRc::new(VecModel::from(rows)),
            // A choice list shows its focused row; a table its scrolled top.
            // Cancel (the last button) is not in the list: it keeps the list where it is.
            table_top: if spec.choice {
                let rows = spec.buttons.len() as i32 - 1;
                if self.dialogs.focus < rows {
                    self.dialogs.focus.max(0)
                } else {
                    -1
                }
            } else {
                self.dialogs.top
            },
        });
        let target = if self.dialogs.focus < 0 { 1 } else { 2 };
        Some((target, sel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_read_with_their_heads() {
        let head = ["Name".to_string(), "Size".to_string(), String::new()];
        let row = ["a.txt".to_string(), String::new(), "x".to_string()];
        assert_eq!(table_row_label(&head, &row), "Name: a.txt, x");
        assert_eq!(table_row_label(&[], &row), "a.txt, x");
    }
}
