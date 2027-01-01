//! F3 on audio files (phase 8), as the webview's `ui/app.js`: the file plays in place (the
//! panel keeps the focus) and the strip above the F-keys shows it: pause, name, clock, codec,
//! a progress bar to click for seeking, the volume, and × to stop. F3 on the playing file
//! again, or Escape in the panels, stops it.

use crate::app::{later, App};
use crate::{MainWindow, PlayerInfo};
use fxfm_backend::api;
use fxfm_ui_model::audio::{
    accept_audio_event, audio_active, audio_f3_action, escape_stops_audio, is_audio_name,
    player_strip, PlayState, Player, StateEvent,
};
use fxfm_ui_model::location::{join_location, last_component};

/// An error stays on the strip this long.
const ERROR_MS: u64 = 5000;

/// The player's UI state.
#[derive(Default)]
pub struct PlayerUi {
    pub(crate) player: Player,
    /// The newest request id seen.
    last_id: u64,
    hide_timer: slint::Timer,
    /// The output devices for the strip's list, read when playback starts.
    outputs: Vec<fxfm_ui_model::audio::OutputOption>,
    /// Their labels for the strip, one model kept across renders so an open list is not rebuilt.
    output_labels: std::rc::Rc<slint::VecModel<slint::SharedString>>,
}

impl App {
    /// F3: audio files play, anything else opens the viewer. Folders and [..] do nothing.
    pub(crate) fn view_or_play(&mut self) {
        let p = self.panel_ref(self.active);
        let Some(e) = p.cursor_entry().filter(|e| !e.up && !e.entry.is_dir) else {
            return;
        };
        let name = vec![e.entry.name.clone()];
        if self.refused_in_results(self.active, &name, fxfm_ui_model::results::ResultOp::View) {
            return;
        }
        let p = self.panel_ref(self.active);
        let Some(e) = p.cursor_entry() else {
            return;
        };
        let path = e
            .path
            .clone()
            .unwrap_or_else(|| join_location(&p.location, &e.entry.name));
        let name = last_component(&path);
        if is_audio_name(&name) {
            self.play(path, name);
        } else {
            self.open_viewer(path);
        }
    }

    pub(crate) fn play(&mut self, path: String, name: String) {
        if audio_f3_action(&self.audio.player, &path) == "stop" {
            self.state.audio.stop();
            return;
        }
        // Ticks of the file playing until now may still be on their way: ignore them.
        let p = &mut self.audio.player;
        p.path = Some(path.clone());
        p.name = name.clone();
        p.info = None;
        p.min_id = Some(self.audio.last_id + 1);
        self.load_outputs();
        let state = self.state.clone();
        std::thread::spawn(move || {
            let r = fxfm_backend::audio::audio_play(&state, &path);
            if std::env::var_os("FXFM_KEYLOG").is_some() {
                eprintln!("fxfm-native: audio_play {:?}", r.as_ref().map(|s| s.id));
            }
            later(move |app| match r {
                Ok(started) => {
                    let a = &mut app.audio;
                    a.player.min_id = Some(a.player.min_id.unwrap_or(0).max(started.id));
                    a.last_id = a.last_id.max(started.id);
                    if a.player.path.as_deref() != Some(path.as_str()) {
                        return;
                    }
                    if a.player.info.is_none() {
                        a.player.info = serde_json::to_value(&started.info)
                            .ok()
                            .and_then(|v| serde_json::from_value(v).ok());
                    }
                }
                Err(e) => {
                    let again = (path.clone(), name.clone());
                    if app.ask_password(&e, move |app, ok| {
                        if ok {
                            app.play(again.0, again.1);
                        }
                    }) {
                        return;
                    }
                    // The player reported the failure on the strip already; a newer F3
                    // needs nothing.
                    if e == "superseded" || app.audio.player.path.as_deref() != Some(path.as_str())
                    {
                        return;
                    }
                    if app.audio.player.state == Some(PlayState::Error) {
                        return;
                    }
                    let message = if e.starts_with("Cannot play") || e.starts_with("Stopped") {
                        e
                    } else {
                        format!("Cannot play {name}: {e}")
                    };
                    app.set_player(Some(PlayState::Error), None, Some(message), 0.0, None, None);
                }
            });
        });
    }

    /// An `audio://state` event.
    pub(crate) fn audio_event(&mut self, payload: serde_json::Value) {
        if std::env::var_os("FXFM_KEYLOG").is_some() {
            eprintln!("fxfm-native: audio {payload}");
        }
        let Ok(ev) = serde_json::from_value::<StateEvent>(payload) else {
            return;
        };
        if !accept_audio_event(&self.audio.player, Some(ev.id)) {
            return;
        }
        self.audio.last_id = self.audio.last_id.max(ev.id);
        let info = ev.info.clone();
        self.set_player(
            Some(ev.state),
            Some(ev.path),
            ev.message,
            ev.position,
            ev.duration,
            info,
        );
    }

    fn set_player(
        &mut self,
        state: Option<PlayState>,
        path: Option<String>,
        message: Option<String>,
        position: f64,
        duration: Option<f64>,
        info: Option<fxfm_ui_model::audio::AudioInfo>,
    ) {
        let p = &mut self.audio.player;
        if let Some(path) = path {
            if p.path.as_deref() != Some(path.as_str()) {
                p.name = last_component(&path);
                p.path = Some(path);
                p.info = None;
            }
        }
        if info.is_some() {
            p.info = info;
        }
        p.state = state;
        p.position = position;
        p.duration = duration;
        p.message = message;
        self.audio.hide_timer.stop();
        if state == Some(PlayState::Error) {
            self.audio.hide_timer.start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_millis(ERROR_MS),
                || {
                    crate::app::with(|app| {
                        if app.audio.player.state == Some(PlayState::Error) {
                            app.set_player(None, None, None, 0.0, None, None);
                        }
                    });
                },
            );
        }
    }

    /// Escape in the panels: stops the playback when Escape has no other job there.
    pub(crate) fn escape_stops_audio(&mut self, cmd_text: &str) -> bool {
        let bound = self.keymap.contains_key("Escape");
        if escape_stops_audio(&self.audio.player, bound, cmd_text) {
            self.state.audio.stop();
            return true;
        }
        false
    }

    pub(crate) fn player_pause(&mut self) {
        match self.audio.player.state {
            Some(PlayState::Playing) => self.state.audio.pause(true),
            Some(PlayState::Paused) => self.state.audio.pause(false),
            _ => {}
        }
    }

    pub(crate) fn player_close(&mut self) {
        if audio_active(&self.audio.player) {
            self.state.audio.stop();
        } else {
            self.set_player(None, None, None, 0.0, None, None);
        }
    }

    pub(crate) fn player_seek(&mut self, ratio: f32) {
        let p = &self.audio.player;
        if !matches!(p.state, Some(PlayState::Playing | PlayState::Paused)) {
            return;
        }
        if let Some(d) = p.duration.filter(|d| *d > 0.0 && d.is_finite()) {
            self.state.audio.seek(f64::from(ratio.clamp(0.0, 1.0)) * d);
        }
    }

    /// The volume slider: live while dragging, saved when let go.
    pub(crate) fn player_volume(&mut self, v: f32, done: bool) {
        let v = f64::from(v.clamp(0.0, 1.0));
        self.state.audio.set_volume(v);
        self.settings.audio_volume = v;
        if done {
            if let Err(e) = api::save_settings(&self.state, self.settings.clone()) {
                self.show_error(format!("Volume: {e}"));
            }
        }
    }

    /// Reads the output devices off the UI thread (Core Audio can take a moment).
    fn load_outputs(&self) {
        std::thread::spawn(|| {
            let devices: Vec<fxfm_ui_model::audio::OutputDevice> =
                fxfm_backend::audio::audio_outputs()
                    .into_iter()
                    .map(|d| fxfm_ui_model::audio::OutputDevice {
                        name: d.name,
                        id: d.id,
                    })
                    .collect();
            crate::app::later(move |app| {
                app.audio.outputs = fxfm_ui_model::audio::output_options(
                    &devices,
                    app.settings.audio_output.as_deref(),
                );
                app.audio.output_labels.set_vec(
                    app.audio
                        .outputs
                        .iter()
                        .map(|o| slint::SharedString::from(o.label.as_str()))
                        .collect::<Vec<_>>(),
                );
            });
        });
    }

    /// The strip's output list: plays on at once through the chosen device, and saves it.
    pub(crate) fn player_output(&mut self, i: i32) {
        let Some(o) = usize::try_from(i).ok().and_then(|i| self.audio.outputs.get(i)) else {
            return;
        };
        let wanted = (!o.value.is_empty()).then(|| o.value.clone());
        if wanted == self.settings.audio_output {
            return;
        }
        self.settings.audio_output = wanted.clone();
        self.state.audio.set_output(wanted);
        if let Err(e) = api::save_settings(&self.state, self.settings.clone()) {
            self.show_error(format!("Output: {e}"));
        }
    }

    pub(crate) fn render_player(&self, ui: &MainWindow) {
        let p = &self.audio.player;
        let info = match player_strip(p) {
            None => PlayerInfo::default(),
            Some(s) => PlayerInfo {
                open: true,
                error: s.error,
                paused: s.paused,
                can_pause: matches!(p.state, Some(PlayState::Playing | PlayState::Paused)),
                text: s.text.into(),
                clock: s.clock.into(),
                codec: s.codec.into(),
                progress: s.progress.map_or(-1.0, |x| x as f32),
                volume: self.settings.audio_volume.clamp(0.0, 1.0) as f32,
                outputs: self.audio.output_labels.clone().into(),
                output: self
                    .audio
                    .outputs
                    .iter()
                    .position(|o| {
                        o.value == self.settings.audio_output.as_deref().unwrap_or_default()
                    })
                    .map_or(0, |i| i as i32),
            },
        };
        ui.set_player(info);
    }
}
