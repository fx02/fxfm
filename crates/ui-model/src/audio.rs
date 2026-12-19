//! Ported from `ui/lib.mjs`.
//! F3 audio: which files play, the player strip, the output device list, seeking. The state
//! types mirror the backend player's `audio://state` payload (same serde names); this crate
//! does not depend on the backend.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Extensions F3 plays instead of opening the viewer.
pub const AUDIO_EXTENSIONS: [&str; 12] = [
    "wav", "mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "aif", "aiff", "au", "gsm",
];

/// Player state of an `audio://state` event.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlayState {
    Loading,
    Playing,
    Paused,
    Ended,
    Stopped,
    Error,
}

/// Codec, rate and channels of a stream (`audio_play` result fields).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Payload of `audio://state`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StateEvent {
    /// The request (F3 press or stop) the event belongs to; ids only grow.
    pub id: u64,
    pub path: String,
    pub state: PlayState,
    pub position: f64,
    pub duration: Option<f64>,
    /// Error text; in `playing` events a note for the strip's codec line.
    pub message: Option<String>,
    pub info: Option<AudioInfo>,
}

/// What `audio_play` returns: the request id and the stream's info.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Started {
    pub id: u64,
    #[serde(flatten)]
    pub info: AudioInfo,
}

/// An output device (`audio_outputs` item): its name and stable id.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub name: String,
    pub id: Option<String>,
}

/// The UI's player state (the strip's source).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Player {
    pub state: Option<PlayState>,
    pub path: Option<String>,
    pub name: String,
    pub position: f64,
    pub duration: Option<f64>,
    pub message: Option<String>,
    pub info: Option<AudioInfo>,
    /// Events of requests older than this are late leftovers.
    pub min_id: Option<u64>,
}

/// The player strip: its texts and the progress (0..1).
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub paused: bool,
    pub text: String,
    pub clock: String,
    pub codec: String,
    pub progress: Option<f64>,
    pub error: bool,
}

/// One entry of the Options output device list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputOption {
    pub value: String,
    pub label: String,
}

/// True when F3 plays `name` (by extension, any case; `.wav` alone is a hidden file, not audio).
pub fn is_audio_name(name: &str) -> bool {
    match name.rfind('.') {
        Some(dot) if dot > 0 => {
            let ext = name[dot + 1..].to_lowercase();
            AUDIO_EXTENSIONS.contains(&ext.as_str())
        }
        _ => false,
    }
}

/// Seconds as `m:ss` (whole seconds, minutes not wrapped).
pub fn format_clock(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    format!("{}:{:02}", s / 60, s % 60)
}

/// `GSM 6.10, 8000 Hz, mono` from the stream info.
pub fn codec_summary(info: Option<&AudioInfo>) -> String {
    let Some(info) = info else {
        return String::new();
    };
    let ch = match info.channels {
        1 => "mono".to_string(),
        2 => "stereo".to_string(),
        n => format!("{n} channels"),
    };
    format!("{}, {} Hz, {ch}", info.codec, info.sample_rate)
}

/// True when an `audio://state` event may update the strip: request ids only grow, and events
/// of requests older than the newest F3 (`player.min_id`) are late leftovers. UI-made states
/// (no id) always pass.
pub fn accept_audio_event(player: &Player, event_id: Option<u64>) -> bool {
    event_id.is_none_or(|id| id >= player.min_id.unwrap_or(0))
}

/// Loading or playing: F3 on that file again, or Escape, stops it.
pub fn audio_active(player: &Player) -> bool {
    matches!(
        player.state,
        Some(PlayState::Loading | PlayState::Playing | PlayState::Paused)
    )
}

/// What F3 on `path` does: "stop" when that file is the one loading or playing, else "play".
pub fn audio_f3_action(player: &Player, path: &str) -> &'static str {
    if audio_active(player) && player.path.as_deref() == Some(path) {
        "stop"
    } else {
        "play"
    }
}

/// True when Escape in the panels stops playback: something plays and Escape has no other
/// job there (no key binding on it, no text in the command line).
pub fn escape_stops_audio(player: &Player, escape_bound: bool, command_text: &str) -> bool {
    audio_active(player) && !escape_bound && command_text.trim().is_empty()
}

/// The player strip for a state: None when hidden, else its texts and the progress.
pub fn player_strip(player: &Player) -> Option<Strip> {
    let blank = |text: String, error: bool| Strip {
        paused: false,
        text,
        clock: String::new(),
        codec: String::new(),
        progress: None,
        error,
    };
    match player.state? {
        PlayState::Loading => Some(blank(format!("Loading {}…", player.name), false)),
        PlayState::Error => Some(blank(player.message.clone().unwrap_or_default(), true)),
        PlayState::Playing | PlayState::Paused => {
            let total = player.duration;
            let position = player.position;
            // A note from the player (the chosen output device is missing) takes the codec's place.
            let codec = match player.message.as_deref() {
                Some(m) if !m.is_empty() => m.to_string(),
                _ => codec_summary(player.info.as_ref()),
            };
            Some(Strip {
                paused: player.state == Some(PlayState::Paused),
                text: player.name.clone(),
                clock: format!(
                    "{} / {}",
                    format_clock(position),
                    total.map_or("-:--".to_string(), format_clock)
                ),
                codec,
                progress: total
                    .filter(|t| *t != 0.0 && !t.is_nan())
                    .map(|t| (position / t).clamp(0.0, 1.0)),
                error: false,
            })
        }
        _ => None,
    }
}

/// Options → Audio → Output device: `System default` (value "") first, then each device in the
/// system's order. A device with a unique name is saved by name; devices that share a name are
/// saved by id and labeled `<name> (1)`, `<name> (2)`… A saved device that is not connected
/// stays as `<name> (not connected)`.
pub fn output_options(devices: &[OutputDevice], saved: Option<&str>) -> Vec<OutputOption> {
    let opt = |value: &str, label: String| OutputOption {
        value: value.to_string(),
        label,
    };
    let list: Vec<&OutputDevice> = devices.iter().filter(|d| !d.name.is_empty()).collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for d in &list {
        *count.entry(d.name.as_str()).or_insert(0) += 1;
    }
    let mut out = vec![opt("", "System default".to_string())];
    let mut seen: HashSet<String> = HashSet::from([String::new()]);
    let mut nth: HashMap<&str, usize> = HashMap::new();
    for d in &list {
        let id = d.id.as_deref().filter(|i| !i.is_empty());
        let shared = count[d.name.as_str()] > 1 && id.is_some();
        let value = if shared {
            id.unwrap_or_default()
        } else {
            d.name.as_str()
        };
        if !seen.insert(value.to_string()) {
            continue;
        }
        let k = nth.get(d.name.as_str()).copied().unwrap_or(0) + 1;
        nth.insert(d.name.as_str(), k);
        let label = if shared {
            format!("{} ({k})", d.name)
        } else {
            d.name.clone()
        };
        out.push(opt(value, label));
    }
    if let Some(saved) = saved.filter(|s| !s.is_empty() && !seen.contains(*s)) {
        // A name saved before its twin connected: the first device of that name.
        if list.iter().any(|d| d.name == saved) {
            out.push(opt(saved, format!("{saved} (first)")));
        } else {
            out.push(opt(saved, format!("{saved} (not connected)")));
        }
    }
    out
}

/// Seek target for a click at `x` on a bar spanning `left..left+width`.
pub fn seek_seconds(x: f64, left: f64, width: f64, duration: Option<f64>) -> Option<f64> {
    let d = duration.filter(|d| *d != 0.0 && !d.is_nan())?;
    if width.is_nan() || width <= 0.0 {
        return None;
    }
    Some(((x - left) / width).clamp(0.0, 1.0) * d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(state: Option<PlayState>) -> Player {
        Player {
            state,
            ..Player::default()
        }
    }

    fn info(codec: &str, rate: u32, ch: u16) -> AudioInfo {
        AudioInfo {
            codec: codec.into(),
            sample_rate: rate,
            channels: ch,
        }
    }

    fn names(v: &[&str]) -> Vec<OutputDevice> {
        v.iter()
            .map(|n| OutputDevice {
                name: n.to_string(),
                id: None,
            })
            .collect()
    }

    fn dev(n: &str, id: &str) -> OutputDevice {
        OutputDevice {
            name: n.into(),
            id: Some(id.into()),
        }
    }

    fn o(v: &str, l: &str) -> OutputOption {
        OutputOption {
            value: v.into(),
            label: l.into(),
        }
    }

    #[test]
    fn is_audio_name_by_extension_any_case() {
        for n in [
            "a.wav", "CALL.WAV", "x.Mp3", "r.flac", "v.ogg", "v.oga", "o.opus", "m.m4a", "m.aac",
            "s.aif", "s.AIFF", "s.au", "t.gsm", "a.b.wav",
        ] {
            assert!(is_audio_name(n), "{n}");
        }
        for n in ["wav", "noext", "a.wav.txt", "a.wma", ".wav", "", "a."] {
            assert!(!is_audio_name(n), "{n}");
        }
    }

    #[test]
    fn format_clock_is_m_ss() {
        assert_eq!(format_clock(0.0), "0:00");
        assert_eq!(format_clock(59.4), "0:59");
        assert_eq!(format_clock(61.0), "1:01");
        assert_eq!(format_clock(3600.0), "60:00");
        assert_eq!(format_clock(f64::NAN), "0:00");
        assert_eq!(format_clock(-3.0), "0:00");
    }

    #[test]
    fn codec_summary_texts() {
        assert_eq!(
            codec_summary(Some(&info("GSM 6.10", 8000, 1))),
            "GSM 6.10, 8000 Hz, mono"
        );
        assert_eq!(
            codec_summary(Some(&info("MP3", 44100, 2))),
            "MP3, 44100 Hz, stereo"
        );
        assert_eq!(
            codec_summary(Some(&info("FLAC", 48000, 6))),
            "FLAC, 48000 Hz, 6 channels"
        );
        assert_eq!(codec_summary(None), "");
    }

    #[test]
    fn f3_on_the_playing_file_stops_on_another_file_plays() {
        let at = |s, path: &str| Player {
            state: s,
            path: Some(path.into()),
            ..Player::default()
        };
        let playing = at(Some(PlayState::Playing), "/r/a.wav");
        assert_eq!(audio_f3_action(&playing, "/r/a.wav"), "stop");
        assert_eq!(audio_f3_action(&playing, "/r/b.wav"), "play");
        assert_eq!(
            audio_f3_action(&at(Some(PlayState::Loading), "/r/a.wav"), "/r/a.wav"),
            "stop"
        );
        assert_eq!(
            audio_f3_action(&at(Some(PlayState::Error), "/r/a.wav"), "/r/a.wav"),
            "play"
        );
        assert_eq!(audio_f3_action(&p(None), "/r/a.wav"), "play");
    }

    #[test]
    fn escape_stops_audio_only_when_nothing_else_uses_it() {
        let player = p(Some(PlayState::Playing));
        assert!(escape_stops_audio(&player, false, ""));
        assert!(!escape_stops_audio(&player, false, "ls -l"));
        assert!(!escape_stops_audio(&player, true, ""));
        assert!(!escape_stops_audio(&p(Some(PlayState::Ended)), false, ""));
        assert!(escape_stops_audio(
            &p(Some(PlayState::Loading)),
            false,
            "  "
        ));
    }

    #[test]
    fn player_strip_texts() {
        assert_eq!(player_strip(&p(None)), None);
        assert_eq!(player_strip(&p(Some(PlayState::Ended))), None);
        let loading = Player {
            name: "x.wav".into(),
            ..p(Some(PlayState::Loading))
        };
        assert_eq!(player_strip(&loading).unwrap().text, "Loading x.wav…");
        let err = Player {
            message: Some("Cannot play: no audio output device".into()),
            ..p(Some(PlayState::Error))
        };
        let e = player_strip(&err).unwrap();
        assert_eq!(e.text, "Cannot play: no audio output device");
        assert!(e.error);
        let playing = Player {
            name: "c.wav".into(),
            position: 61.5,
            duration: Some(123.0),
            info: Some(info("GSM 6.10", 8000, 1)),
            ..p(Some(PlayState::Playing))
        };
        assert_eq!(
            player_strip(&playing).unwrap(),
            Strip {
                paused: false,
                text: "c.wav".into(),
                clock: "1:01 / 2:03".into(),
                codec: "GSM 6.10, 8000 Hz, mono".into(),
                progress: Some(0.5),
                error: false,
            }
        );
        let open = Player {
            name: "s".into(),
            position: 3.0,
            ..p(Some(PlayState::Playing))
        };
        assert_eq!(player_strip(&open).unwrap().clock, "0:03 / -:--");
    }

    #[test]
    fn seek_seconds_clamps_to_the_bar() {
        assert_eq!(seek_seconds(150.0, 100.0, 200.0, Some(60.0)), Some(15.0));
        assert_eq!(seek_seconds(50.0, 100.0, 200.0, Some(60.0)), Some(0.0));
        assert_eq!(seek_seconds(400.0, 100.0, 200.0, Some(60.0)), Some(60.0));
        assert_eq!(seek_seconds(150.0, 100.0, 200.0, None), None);
    }

    #[test]
    fn late_events_of_an_older_request_are_dropped() {
        let player = Player {
            min_id: Some(7),
            ..Player::default()
        };
        assert!(!accept_audio_event(&player, Some(6)));
        assert!(accept_audio_event(&player, Some(7)));
        assert!(accept_audio_event(&player, Some(9)));
        assert!(accept_audio_event(&player, None));
        assert!(accept_audio_event(&Player::default(), Some(1)));
    }

    #[test]
    fn output_options_system_default_first_then_the_devices_in_order() {
        let def = o("", "System default");
        assert_eq!(output_options(&[], None), vec![def.clone()]);
        assert_eq!(output_options(&[], Some("")), vec![def.clone()]);
        assert_eq!(
            output_options(&names(&["Speakers", "USB DAC"]), Some("USB DAC")),
            vec![
                def.clone(),
                o("Speakers", "Speakers"),
                o("USB DAC", "USB DAC")
            ]
        );
        // Saved empty = system default, nothing extra.
        assert_eq!(
            output_options(&names(&["Speakers"]), Some("")),
            vec![def, o("Speakers", "Speakers")]
        );
    }

    #[test]
    fn output_options_tells_devices_with_one_name_apart_by_id() {
        let devs = [
            dev("DAC", "coreaudio:a"),
            dev("Speakers", "coreaudio:s"),
            dev("DAC", "coreaudio:b"),
        ];
        assert_eq!(
            output_options(&devs, Some("coreaudio:b")),
            vec![
                o("", "System default"),
                o("coreaudio:a", "DAC (1)"),
                o("Speakers", "Speakers"),
                o("coreaudio:b", "DAC (2)"),
            ]
        );
        // Saved by name before the second one connected: kept, it means the first.
        assert_eq!(
            output_options(&devs, Some("DAC")).last().unwrap(),
            &o("DAC", "DAC (first)")
        );
    }

    #[test]
    fn output_options_keeps_a_saved_device_that_is_not_connected() {
        assert_eq!(
            output_options(&names(&["Speakers"]), Some("Headphones")),
            vec![
                o("", "System default"),
                o("Speakers", "Speakers"),
                o("Headphones", "Headphones (not connected)"),
            ]
        );
        assert_eq!(
            output_options(&[], Some("Headphones")),
            vec![
                o("", "System default"),
                o("Headphones", "Headphones (not connected)")
            ]
        );
    }

    #[test]
    fn output_options_lists_a_name_once_and_never_an_empty_one() {
        assert_eq!(
            output_options(&names(&["DAC", "Speakers", "DAC", ""]), Some("DAC")),
            vec![
                o("", "System default"),
                o("DAC", "DAC"),
                o("Speakers", "Speakers")
            ]
        );
    }

    #[test]
    fn player_strip_shows_a_playing_note_in_the_codec_line() {
        let note = "Output: Headphones is not connected, using the system default";
        let s = Player {
            name: "a.wav".into(),
            position: 1.0,
            duration: Some(10.0),
            message: Some(note.into()),
            info: Some(info("PCM 16-bit", 8000, 1)),
            ..p(Some(PlayState::Playing))
        };
        assert_eq!(player_strip(&s).unwrap().codec, note);
    }

    #[test]
    fn paused_is_active_and_shows_in_the_strip() {
        assert!(audio_active(&p(Some(PlayState::Paused))));
        let v = player_strip(&Player {
            name: "s.mp3".into(),
            position: 3.0,
            duration: Some(10.0),
            ..p(Some(PlayState::Paused))
        })
        .unwrap();
        assert!(v.paused);
        assert_eq!(v.text, "s.mp3");
        let v = player_strip(&Player {
            name: "s".into(),
            duration: Some(1.0),
            ..p(Some(PlayState::Playing))
        })
        .unwrap();
        assert!(!v.paused);
    }

    #[test]
    fn state_event_serde_matches_the_backend() {
        let ev: StateEvent = serde_json::from_str(
            r#"{"id":3,"path":"/a.wav","state":"playing","position":1.5,"duration":null,"message":null,"info":{"codec":"MP3","sampleRate":44100,"channels":2}}"#,
        )
        .unwrap();
        assert_eq!(ev.state, PlayState::Playing);
        assert_eq!(ev.info.unwrap().sample_rate, 44100);
    }
}
