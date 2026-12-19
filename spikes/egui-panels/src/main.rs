//! Phase 1 prototype (throwaway): two TC panels of 100,000 rows in egui.

#[path = "../../common/panel.rs"]
mod panel;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Key, Pos2, Rect, Sense, Vec2};
use panel::{Bench, Nav, Panel};
use std::time::Instant;

const ROW_H: f32 = 20.0;
const FONT: f32 = 15.0;

struct App {
    panels: [Panel; 2],
    active: usize,
    rows: usize,
    bench: Bench,
}

fn hex(s: u32) -> Color32 {
    Color32::from_rgb((s >> 16) as u8, (s >> 8) as u8, s as u8)
}

impl App {
    fn draw_panel(&mut self, ui: &mut egui::Ui, i: usize, rect: Rect) {
        let p = ui.painter_at(rect);
        let font = FontId::monospace(FONT);
        let active = self.active == i;
        p.rect_filled(rect, 0.0, Color32::BLACK);
        let head = Rect::from_min_size(rect.min, Vec2::new(rect.width(), ROW_H + 4.0));
        p.rect_filled(head, 0.0, if active { hex(0x2a5bd7) } else { hex(0x333333) });
        p.text(head.left_center() + Vec2::new(6.0, 0.0), egui::Align2::LEFT_CENTER, &self.panels[i].path, font.clone(), Color32::WHITE);
        let list_top = head.max.y;
        let rows = ((rect.max.y - list_top) / ROW_H).floor().max(1.0) as usize;
        self.rows = rows;
        let pan = &mut self.panels[i];
        pan.fit(rows);
        let w = rect.width();
        for (k, e) in pan.entries.iter().enumerate().skip(pan.top).take(rows) {
            let y = list_top + (k - pan.top) as f32 * ROW_H;
            let r = Rect::from_min_size(Pos2::new(rect.min.x, y), Vec2::new(w, ROW_H));
            let cur = active && k == pan.cursor;
            if cur {
                p.rect_filled(r, 0.0, hex(0x555555));
            }
            let color = if pan.marked[k] {
                hex(0xff3b30)
            } else if cur {
                hex(0xffff4d)
            } else if e.dir {
                Color32::WHITE
            } else {
                hex(0xc8c8c8)
            };
            let name = if e.dir { format!("[{}]", e.name) } else { e.name.clone() };
            p.text(Pos2::new(r.min.x + 6.0, r.center().y), egui::Align2::LEFT_CENTER, name, font.clone(), color);
            p.text(Pos2::new(r.min.x + w * 0.62, r.center().y), egui::Align2::RIGHT_CENTER, &e.size, font.clone(), color);
            p.text(Pos2::new(r.min.x + w * 0.65, r.center().y), egui::Align2::LEFT_CENTER, &e.date, font.clone(), color);
        }
        let resp = ui.interact(rect, egui::Id::new(("panel", i)), Sense::click());
        if resp.clicked() {
            self.active = i;
        }
        if resp.hovered() {
            let dy = ui.input(|inp| inp.smooth_scroll_delta.y);
            if dy.abs() > 0.5 {
                self.panels[i].nav(Nav::Wheel((-dy / ROW_H).round() as i64), rows);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.bench.frame();
        let rows = self.rows;
        let a = self.active;
        ctx.input(|i| {
            let p = &mut self.panels[a];
            if i.key_pressed(Key::ArrowUp) { p.nav(Nav::Up, rows) }
            if i.key_pressed(Key::ArrowDown) { p.nav(Nav::Down, rows) }
            if i.key_pressed(Key::PageUp) { p.nav(Nav::PageUp, rows) }
            if i.key_pressed(Key::PageDown) { p.nav(Nav::PageDown, rows) }
            if i.key_pressed(Key::Home) { p.nav(Nav::Home, rows) }
            if i.key_pressed(Key::End) { p.nav(Nav::End, rows) }
            if i.key_pressed(Key::Insert) || i.key_pressed(Key::Space) { p.nav(Nav::Mark, rows) }
        });
        if ctx.input(|i| i.key_pressed(Key::Tab)) {
            self.active = 1 - self.active;
        }
        if self.bench.scrolling() {
            self.panels[self.active].nav(Nav::Down, rows);
            ctx.request_repaint();
        } else if self.bench.autoscroll.is_some() && !self.bench.done {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        {
            let full = ui.max_rect();
            let half = full.width() / 2.0;
            let l = Rect::from_min_size(full.min, Vec2::new(half - 1.0, full.height()));
            let r = Rect::from_min_size(Pos2::new(full.min.x + half + 1.0, full.min.y), Vec2::new(half - 1.0, full.height()));
            self.draw_panel(ui, 0, l);
            self.draw_panel(ui, 1, r);
        }
    }
}

fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    for path in ["/System/Library/Fonts/Menlo.ttc", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "C:\\Windows\\Fonts\\consola.ttf"] {
        if let Ok(bytes) = std::fs::read(path) {
            f.font_data.insert("mono".into(), FontData::from_owned(bytes).into());
            f.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "mono".into());
            break;
        }
    }
    f
}

fn main() -> eframe::Result {
    let start = Instant::now();
    let panels = [Panel::fake("/Users/demo/left/*.*", 100_000, 7), Panel::fake("/Users/demo/right/*.*", 100_000, 11)];
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_title("egui panels"),
        ..Default::default()
    };
    eframe::run_native(
        "egui panels",
        opts,
        Box::new(move |cc| {
            cc.egui_ctx.set_fonts(fonts());
            Ok(Box::new(App { panels, active: 0, rows: 40, bench: Bench::new(start) }))
        }),
    )
}
