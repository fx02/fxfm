//! Phase 1 prototype (throwaway): two TC panels of 100,000 rows in Slint.
//! Renderer: SLINT_BACKEND=winit-software (no GPU) or winit-femtovg (OpenGL).

#[path = "../../common/panel.rs"]
mod panel;

use panel::{Bench, Nav, Panel};
use slint::{Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

slint::slint! {
    import { AboutSlint } from "std-widgets.slint";
    export struct Row { name: string, size: string, date: string, dir: bool, cursor: bool, marked: bool }

    component PanelView inherits Rectangle {
        in property <[Row]> rows;
        in property <bool> active;
        in property <string> path;
        in property <length> row-h;
        callback clicked();
        callback wheel(length);
        background: black;
        VerticalLayout {
            Rectangle {
                height: root.row-h + 4px;
                background: root.active ? #2a5bd7 : #333333;
                Text { x: 6px; text: root.path; color: white; font-family: "Menlo"; font-size: 15px; vertical-alignment: center; }
            }
            Rectangle {
                for r[i] in root.rows: Rectangle {
                    y: i * root.row-h;
                    height: root.row-h;
                    background: r.cursor && root.active ? #555555 : transparent;
                    property <color> fg: r.marked ? #ff3b30 : (r.cursor && root.active ? #ffff4d : (r.dir ? white : #c8c8c8));
                    Text { x: 6px; text: r.dir ? "[" + r.name + "]" : r.name; color: parent.fg; font-family: "Menlo"; font-size: 15px; vertical-alignment: center; }
                    Text { x: parent.width * 0.42; width: parent.width * 0.2; horizontal-alignment: right; text: r.size; color: parent.fg; font-family: "Menlo"; font-size: 15px; vertical-alignment: center; }
                    Text { x: parent.width * 0.65; text: r.date; color: parent.fg; font-family: "Menlo"; font-size: 15px; vertical-alignment: center; }
                }
                TouchArea {
                    clicked => { root.clicked(); }
                    scroll-event(e) => { root.wheel(e.delta-y); accept }
                }
            }
        }
    }

    export component MainWindow inherits Window {
        title: "Slint panels";
        preferred-width: 1400px;
        preferred-height: 900px;
        background: #222;
        in property <[Row]> left;
        in property <[Row]> right;
        in property <string> left-path;
        in property <string> right-path;
        in property <int> active;
        out property <length> list-height: self.height - 24px;
        property <length> row-h: 20px;
        // The royalty-free license asks for this widget in an "About" screen (F1 here).
        in-out property <bool> about;
        callback key(int);
        callback tab();
        callback activate(int);
        callback wheel(int, length);
        callback resized();
        changed height => { root.resized(); }
        fs := FocusScope {
            key-pressed(event) => {
                if (event.text == Key.F1 || (root.about && event.text == Key.Escape)) { root.about = !root.about; return accept; }
                if (event.text == Key.Tab) { root.tab(); return accept; }
                if (event.text == Key.UpArrow) { root.key(0); return accept; }
                if (event.text == Key.DownArrow) { root.key(1); return accept; }
                if (event.text == Key.PageUp) { root.key(2); return accept; }
                if (event.text == Key.PageDown) { root.key(3); return accept; }
                if (event.text == Key.Home) { root.key(4); return accept; }
                if (event.text == Key.End) { root.key(5); return accept; }
                if (event.text == Key.Insert || event.text == " ") { root.key(6); return accept; }
                reject
            }
            HorizontalLayout {
                spacing: 2px;
                PanelView { rows: root.left; active: root.active == 0; path: root.left-path; row-h: root.row-h;
                    clicked => { root.activate(0); fs.focus(); } wheel(d) => { root.wheel(0, d); } }
                PanelView { rows: root.right; active: root.active == 1; path: root.right-path; row-h: root.row-h;
                    clicked => { root.activate(1); fs.focus(); } wheel(d) => { root.wheel(1, d); } }
            }
        }
        if root.about: Rectangle {
            x: (root.width - self.width) / 2; y: (root.height - self.height) / 2;
            width: 360px; height: 260px;
            background: #f0f0f0; border-color: #888; border-width: 1px;
            VerticalLayout {
                padding: 12px; spacing: 8px;
                Text { text: "fxfm"; color: #222; font-size: 20px; horizontal-alignment: center; }
                AboutSlint { }
            }
        }
    }
}

const ROW_H: f32 = 20.0;

struct State {
    panels: [Panel; 2],
    models: [Rc<VecModel<Row>>; 2],
    active: usize,
    bench: Bench,
}

impl State {
    fn rows(ui: &MainWindow) -> usize {
        (ui.get_list_height() / ROW_H).floor().max(1.0) as usize
    }

    /// Puts the visible rows of panel `i` into its model (only changed rows are set).
    fn sync(&mut self, i: usize, rows: usize) {
        let p = &mut self.panels[i];
        p.fit(rows);
        let m = &self.models[i];
        let want: Vec<Row> = p
            .entries
            .iter()
            .enumerate()
            .skip(p.top)
            .take(rows)
            .map(|(k, e)| Row {
                name: SharedString::from(e.name.as_str()),
                size: SharedString::from(e.size.as_str()),
                date: SharedString::from(e.date.as_str()),
                dir: e.dir,
                cursor: k == p.cursor,
                marked: p.marked[k],
            })
            .collect();
        if m.row_count() != want.len() {
            m.set_vec(want);
        } else {
            for (k, r) in want.into_iter().enumerate() {
                if m.row_data(k).as_ref() != Some(&r) {
                    m.set_row_data(k, r);
                }
            }
        }
    }
}

fn main() {
    let start = Instant::now();
    let ui = MainWindow::new().unwrap();
    ui.set_about(std::env::var_os("SPIKE_ABOUT").is_some());
    let st = Rc::new(RefCell::new(State {
        panels: [Panel::fake("/Users/demo/left/*.*", 100_000, 7), Panel::fake("/Users/demo/right/*.*", 100_000, 11)],
        models: [Rc::new(VecModel::default()), Rc::new(VecModel::default())],
        active: 0,
        bench: Bench::new(start),
    }));
    {
        let s = st.borrow();
        ui.set_left(ModelRc::from(s.models[0].clone()));
        ui.set_right(ModelRc::from(s.models[1].clone()));
        ui.set_left_path(s.panels[0].path.as_str().into());
        ui.set_right_path(s.panels[1].path.as_str().into());
    }
    let refresh = {
        let st = st.clone();
        let w = ui.as_weak();
        move || {
            let ui = w.unwrap();
            let rows = State::rows(&ui);
            let mut s = st.borrow_mut();
            s.sync(0, rows);
            s.sync(1, rows);
            ui.set_active(s.active as i32);
        }
    };
    refresh();
    {
        let (st, w, r) = (st.clone(), ui.as_weak(), refresh.clone());
        ui.on_key(move |k| {
            let rows = State::rows(&w.unwrap());
            {
                let mut s = st.borrow_mut();
                let a = s.active;
                let nav = [Nav::Up, Nav::Down, Nav::PageUp, Nav::PageDown, Nav::Home, Nav::End, Nav::Mark];
                if let Some(n) = nav.into_iter().nth(k as usize) {
                    s.panels[a].nav(n, rows);
                }
            }
            r();
        });
    }
    {
        let (st, r) = (st.clone(), refresh.clone());
        ui.on_tab(move || {
            {
                let mut s = st.borrow_mut();
                s.active = 1 - s.active;
            }
            r();
        });
    }
    {
        let (st, r) = (st.clone(), refresh.clone());
        ui.on_activate(move |i| {
            st.borrow_mut().active = i as usize;
            r();
        });
    }
    {
        let (st, w, r) = (st.clone(), ui.as_weak(), refresh.clone());
        ui.on_wheel(move |i, d| {
            let rows = State::rows(&w.unwrap());
            st.borrow_mut().panels[i as usize].nav(Nav::Wheel((-d / ROW_H).round() as i64), rows);
            r();
        });
    }
    {
        let r = refresh.clone();
        ui.on_resized(move || r());
    }
    // First frame and autoscroll: a 16 ms timer only while measuring.
    {
        let (st, w, r) = (st.clone(), ui.as_weak(), refresh.clone());
        let autoscroll = st.borrow().bench.autoscroll.is_some();
        slint::Timer::single_shot(Duration::from_millis(0), {
            let st = st.clone();
            move || st.borrow_mut().bench.frame()
        });
        if autoscroll {
            let t = Rc::new(slint::Timer::default());
            let stop = Rc::downgrade(&t);
            // Kept alive for the whole run.
            std::mem::forget(t.clone());
            t.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
                let rows = State::rows(&w.unwrap());
                let go = {
                    let mut s = st.borrow_mut();
                    s.bench.frames += 1;
                    let go = s.bench.scrolling();
                    if go {
                        let a = s.active;
                        s.panels[a].nav(Nav::Down, rows);
                    }
                    go
                };
                if go {
                    r();
                } else if st.borrow().bench.done {
                    // Measured: idle from now on.
                    if let Some(t) = stop.upgrade() {
                        t.stop();
                    }
                }
            });
        }
    }
    ui.run().unwrap();
}
