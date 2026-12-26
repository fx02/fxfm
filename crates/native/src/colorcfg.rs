//! Options > Colors (TC Configuration > Color) and the TC "Define colors by file type" dialog,
//! as `ui/colors.js`. Nothing here saves: the Options dialog's OK does. Rules are reordered by
//! the keys, the buttons or by dragging a rule with the mouse.

use crate::app::App;
use crate::keys::{self, SlintMods};
use crate::{ColorInfo, ColorWell, ExRow, RuleInfo, TypeInfo, TypeRow};
use fxfm_core::config::{Colors, TypeRule};
use fxfm_core::listing::Entry;
use fxfm_ui_model::keys::combo_from_event;
use fxfm_ui_model::listing::{compile_type_rules, row_style, Outline, PanelEntry, RowState};
use slint::{ModelRc, VecModel};

/// The color wells: (key, label).
const FIELDS: [(&str, &str); 6] = [
    ("font", "Font color"),
    ("background", "Background"),
    ("background2", "Background 2"),
    ("mark", "Mark color"),
    ("cursor", "Cursor color"),
    ("cursorFont", "Cursor font"),
];

/// The Example box rows: (label, marked, cursor).
const EXAMPLE: [(&str, bool, bool); 4] = [
    ("Selected", true, false),
    ("Text", false, false),
    ("Cursor", false, true),
    ("Selected+Cursor", true, true),
];

fn field_mut<'a>(c: &'a mut Colors, key: &str) -> Option<&'a mut String> {
    Some(match key {
        "font" => &mut c.font,
        "background" => &mut c.background,
        "background2" => &mut c.background2,
        "mark" => &mut c.mark,
        "cursor" => &mut c.cursor,
        "cursorFont" => &mut c.cursor_font,
        _ => return None,
    })
}

fn field(c: &Colors, key: &str) -> String {
    let mut c = c.clone();
    field_mut(&mut c, key)
        .map(|s| s.clone())
        .unwrap_or_default()
}

/// What a well shows: the color, or the default when it is empty (cursor font "use the
/// file's color").
fn well_color(c: &Colors, key: &str) -> String {
    let v = field(c, key);
    if v.is_empty() {
        field(&Colors::default(), key)
    } else {
        v
    }
}

/// "Define colors by file type" while open.
pub struct TypeEdit {
    rules: Vec<TypeRule>,
    sel: Option<usize>,
}

/// Add… / Edit… a rule while open: which rule (None: a new one) and its color.
pub struct RuleEdit {
    index: Option<usize>,
    color: String,
}

/// Moves rule `i` by `delta`; returns where it is now.
fn move_rule(rules: &mut [TypeRule], i: usize, delta: isize) -> usize {
    let j = i as isize + delta;
    if j < 0 || j as usize >= rules.len() {
        return i;
    }
    rules.swap(i, j as usize);
    j as usize
}

impl App {
    fn colors_mut(&mut self) -> Option<&mut Colors> {
        self.optcfg.as_mut().map(|o| {
            o.dirty = true;
            &mut o.work.colors
        })
    }

    /// A Colors control: "pick:<key>", "own", "inverted", "bytype", "types", "reset".
    pub fn color_set(&mut self, id: &str, on: bool) {
        if let Some(key) = id.strip_prefix("pick:") {
            let Some(o) = &self.optcfg else {
                return;
            };
            if key == "cursorFont" && o.work.colors.cursor_font.is_empty() {
                return;
            }
            let key = key.to_string();
            let now = well_color(&o.work.colors, &key);
            crate::pickers::color(
                &now,
                Box::new(move |app, c| {
                    if let Some(f) = app.colors_mut().and_then(|cs| field_mut(cs, &key)) {
                        *f = c;
                    }
                }),
            );
            return;
        }
        let Some(c) = self.colors_mut() else {
            return;
        };
        match id {
            "own" => {
                c.cursor_font = if on {
                    String::new()
                } else {
                    Colors::default().cursor_font
                }
            }
            "inverted" => c.inverted_cursor = on,
            "bytype" => c.by_type = on,
            "reset" => *c = Colors::default(),
            "types" => {
                let rules = c.type_rules.clone();
                let sel = (!rules.is_empty()).then_some(0);
                crate::pickers::close_color();
                if let Some(o) = &mut self.optcfg {
                    o.types = Some(TypeEdit { rules, sel });
                }
                self.focus_changed = true;
            }
            _ => {}
        }
    }

    fn types_close(&mut self, keep: bool) {
        let Some(o) = &mut self.optcfg else {
            return;
        };
        if let Some(t) = o.types.take() {
            if keep {
                o.work.colors.type_rules = t.rules;
            }
        }
        o.dirty = true;
        self.focus_changed = true;
    }

    fn types_mut(&mut self) -> Option<&mut TypeEdit> {
        self.optcfg.as_mut().and_then(|o| {
            o.dirty = true;
            o.types.as_mut()
        })
    }

    /// A button of the file type dialog: "add", "edit", "delete", "up", "down", "ok",
    /// "cancel".
    pub fn types_button(&mut self, id: &str) {
        let font = self
            .optcfg
            .as_ref()
            .map(|o| o.work.colors.font.clone())
            .unwrap_or_default();
        let Some(t) = self.types_mut() else {
            return;
        };
        match id {
            "up" | "down" => {
                if let Some(i) = t.sel {
                    t.sel = Some(move_rule(&mut t.rules, i, if id == "up" { -1 } else { 1 }));
                }
            }
            "add" => {
                let color = if font.is_empty() {
                    "#ffffff".into()
                } else {
                    font
                };
                self.rule_open(None, "", color);
            }
            "edit" => {
                if let Some(r) = t.sel.and_then(|i| t.rules.get(i)).cloned() {
                    let i = t.sel;
                    self.rule_open(i, &r.masks, r.color);
                }
            }
            "delete" => {
                let Some((i, masks)) = t
                    .sel
                    .and_then(|i| t.rules.get(i).map(|r| (i, r.masks.clone())))
                else {
                    return;
                };
                let mut spec = crate::dialog::Spec::new(
                    "Delete",
                    vec![format!("Delete the rule for {masks}?")],
                    crate::dialog::yes_no(),
                );
                spec.default = 0;
                self.ask(spec, move |app, a| {
                    if a.value.is_none() {
                        return;
                    }
                    if let Some(t) = app.types_mut() {
                        if i < t.rules.len() {
                            t.rules.remove(i);
                        }
                        t.sel = (!t.rules.is_empty()).then(|| i.min(t.rules.len() - 1));
                    }
                });
            }
            "ok" => self.types_close(true),
            "cancel" => self.types_close(false),
            _ => {}
        }
    }

    /// Rule `from` dragged onto rule `to`: it takes that rule's place.
    pub fn types_drop(&mut self, from: usize, to: usize) {
        if let Some(t) = self.types_mut() {
            if from < t.rules.len() && to < t.rules.len() {
                let r = t.rules.remove(from);
                t.rules.insert(to, r);
                t.sel = Some(to);
            }
        }
    }

    pub fn types_select(&mut self, i: usize) {
        if let Some(t) = self.types_mut() {
            if i < t.rules.len() {
                t.sel = Some(i);
            }
        }
    }

    fn rule_open(&mut self, index: Option<usize>, masks: &str, color: String) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_rule_masks(masks.into());
        }
        if let Some(o) = &mut self.optcfg {
            o.rule = Some(RuleEdit { index, color });
            o.dirty = true;
        }
        self.focus_changed = true;
    }

    /// A button of the rule dialog: "color", "ok", "cancel".
    pub fn rule_button(&mut self, id: &str) {
        match id {
            "color" => {
                let Some(now) = self
                    .optcfg
                    .as_ref()
                    .and_then(|o| o.rule.as_ref())
                    .map(|r| r.color.clone())
                else {
                    return;
                };
                crate::pickers::color(
                    &now,
                    Box::new(|app, c| {
                        if let Some(o) = &mut app.optcfg {
                            if let Some(r) = &mut o.rule {
                                r.color = c;
                                o.dirty = true;
                            }
                        }
                    }),
                );
            }
            "ok" => {
                let masks = self
                    .ui
                    .upgrade()
                    .map(|ui| ui.get_rule_masks().trim().to_string())
                    .unwrap_or_default();
                if masks.is_empty() {
                    return;
                }
                crate::pickers::close_color();
                let Some(o) = &mut self.optcfg else {
                    return;
                };
                let (Some(r), Some(t)) = (o.rule.take(), &mut o.types) else {
                    return;
                };
                let rule = TypeRule {
                    masks,
                    color: r.color,
                };
                match r.index {
                    Some(i) if i < t.rules.len() => t.rules[i] = rule,
                    _ => {
                        let at = t.sel.map_or(t.rules.len(), |s| s + 1).min(t.rules.len());
                        t.rules.insert(at, rule);
                        t.sel = Some(at);
                    }
                }
                o.dirty = true;
                self.focus_changed = true;
            }
            "cancel" => {
                crate::pickers::close_color();
                if let Some(o) = &mut self.optcfg {
                    o.rule = None;
                    o.dirty = true;
                }
                self.focus_changed = true;
            }
            _ => {}
        }
    }

    /// Keys while the file type dialog or a rule is open; None: neither is open.
    pub(crate) fn types_key(&mut self, text: &str, m: SlintMods) -> Option<bool> {
        let o = self.optcfg.as_ref()?;
        let rule = o.rule.is_some();
        if !rule && o.types.is_none() {
            return None;
        }
        let ev = keys::key_event(text, m, crate::physical::take_code());
        let code = ev.as_ref().map(|e| e.code.clone()).unwrap_or_default();
        let combo = ev.and_then(|e| combo_from_event(&e, self.mods, false));
        if rule {
            match code.as_str() {
                "Escape" => self.rule_button("cancel"),
                "Enter" | "NumpadEnter" => self.rule_button("ok"),
                _ => return Some(false),
            }
            return Some(true);
        }
        let len = self
            .optcfg
            .as_ref()
            .and_then(|o| o.types.as_ref())
            .map_or(0, |t| t.rules.len());
        let step = |t: &mut TypeEdit, to: isize| {
            if len > 0 {
                t.sel = Some(to.clamp(0, len as isize - 1) as usize);
            }
        };
        match (code.as_str(), combo.as_deref()) {
            ("Escape", _) => self.types_button("cancel"),
            (_, Some("Alt+Up" | "Ctrl+Up")) => self.types_button("up"),
            (_, Some("Alt+Down" | "Ctrl+Down")) => self.types_button("down"),
            (_, Some("Delete")) => self.types_button("delete"),
            (_, Some("Enter" | "Space")) => self.types_button("edit"),
            (_, Some(k @ ("Up" | "Down" | "Home" | "End"))) => {
                if let Some(t) = self.types_mut() {
                    let at = t.sel.map_or(-1, |s| s as isize);
                    let to = match k {
                        "Up" => at - 1,
                        "Down" => at + 1,
                        "Home" => 0,
                        _ => len as isize - 1,
                    };
                    step(t, to);
                }
            }
            _ => return Some(false),
        }
        Some(true)
    }

    /// The Colors section, the file type dialog and the rule dialog; the focus target when
    /// one of the two dialogs is open.
    pub(crate) fn render_colors(&mut self) -> Option<i32> {
        let ui = self.ui.upgrade()?;
        let o = self.optcfg.as_ref()?;
        let c = &o.work.colors;
        let matcher = compile_type_rules(if c.by_type { &c.type_rules } else { &[] });
        let example: Vec<ExRow> = EXAMPLE
            .iter()
            .enumerate()
            .map(|(index, (label, marked, cursor))| {
                let entry = PanelEntry {
                    entry: Entry {
                        name: label.to_string(),
                        is_dir: false,
                        is_symlink: false,
                        size: 0,
                        mtime: 0,
                        mode: 0,
                        hidden: false,
                    },
                    up: false,
                    path: None,
                };
                let st = row_style(
                    &entry,
                    RowState {
                        marked: *marked,
                        cursor: *cursor,
                        active: true,
                        index,
                    },
                    c,
                    &matcher,
                );
                let frame = match &st.outline {
                    Outline::Solid(f) => Some(f.clone()),
                    _ => None,
                };
                ExRow {
                    text: label.to_string().into(),
                    fg: crate::app::color(&st.color),
                    bg: crate::app::color(&st.background),
                    framed: frame.is_some(),
                    frame: crate::app::color(&frame.unwrap_or_default()),
                }
            })
            .collect();
        ui.set_optcolors(ColorInfo {
            wells: ModelRc::new(VecModel::from(
                FIELDS
                    .iter()
                    .map(|(key, label)| ColorWell {
                        id: (*key).into(),
                        label: (*label).into(),
                        color: crate::app::color(&well_color(c, key)),
                        enabled: *key != "cursorFont" || !c.cursor_font.is_empty(),
                    })
                    .collect::<Vec<_>>(),
            )),
            own: c.cursor_font.is_empty(),
            inverted: c.inverted_cursor,
            by_type: c.by_type,
            example_bg: crate::app::color(&c.background),
            example: ModelRc::new(VecModel::from(example)),
        });
        let types = o.types.as_ref();
        ui.set_typecfg(match types {
            Some(t) => TypeInfo {
                open: true,
                rows: ModelRc::new(VecModel::from(
                    t.rules
                        .iter()
                        .map(|r| TypeRow {
                            text: r.masks.as_str().into(),
                            color: crate::app::color(&r.color),
                        })
                        .collect::<Vec<_>>(),
                )),
                sel: t.sel.map_or(-1, |s| s as i32),
                bg: crate::app::color(&c.background),
                cursor: crate::app::color(&c.cursor),
            },
            None => TypeInfo::default(),
        });
        ui.set_rulecfg(match &o.rule {
            Some(r) => RuleInfo {
                open: true,
                title: if r.index.is_some() { "Edit" } else { "Add" }.into(),
                color: crate::app::color(&r.color),
            },
            None => RuleInfo::default(),
        });
        if o.rule.is_some() {
            Some(12)
        } else if types.is_some() {
            Some(11)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_rule_stays_in_bounds() {
        let r = |m: &str| TypeRule {
            masks: m.into(),
            color: "#fff".into(),
        };
        let mut v = vec![r("a"), r("b"), r("c")];
        assert_eq!(move_rule(&mut v, 0, -1), 0);
        assert_eq!(move_rule(&mut v, 0, 1), 1);
        assert_eq!(v[1].masks, "a");
        assert_eq!(move_rule(&mut v, 2, 1), 2);
    }

    #[test]
    fn an_empty_cursor_font_shows_the_default_in_its_well() {
        let c = Colors {
            cursor_font: String::new(),
            ..Colors::default()
        };
        assert_eq!(well_color(&c, "cursorFont"), Colors::default().cursor_font);
        assert_eq!(well_color(&c, "font"), c.font);
    }
}
