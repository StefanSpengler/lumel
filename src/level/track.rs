//! Tracks in level files: `track NAME` blocks of keyframes that move a
//! camera's number properties over time (the format is in the module doc of
//! `level`). This file owns one track line's values, the checks on a track
//! (its camera, keys in time order) and [`TrackRig`], a track ready to play
//! (`game::camera_set` plays it from the world's step count).
//!
//! ```text
//! track sweep
//!   camera intro                 the camera it moves (one, required)
//!   loop                         start again at the end (else it plays once and stops)
//!   playing                      plays from the start of the level (else play-track starts it)
//!   key 0 at 0 6 12              at 0 seconds, at is 0 6 12
//!   key 3 at 8 4 0 smooth        reaching the next key: linear (default) or smooth (eased)
//!   key 0 fov 70
//!   key 3 fov 45
//! ```

use super::values::{bad, Bad};
use super::write::number as number_text;
use super::{Notes, Placed};
use crate::control::command::{CameraValue, Numbers, Value};

/// The lines a track block has, in their save order.
pub const KEYWORDS: [&str; 4] = ["camera", "loop", "playing", "key"];

/// Longest a key may be from a track's start, in seconds (one hour).
pub const MAX_KEY_SECONDS: f32 = 3600.0;

/// One `track NAME` block.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelTrack {
    pub name: String,
    pub line: usize,
    pub notes: Notes,
    /// In file order; saved with `camera`, `loop`, `playing` first, then the keys in file order.
    pub lines: Vec<Placed<TrackLine>>,
}

/// One line inside a track block.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackLine {
    Camera(String),
    Loop,
    Playing,
    Key(Key),
}

/// A keyframe: at `seconds`, `prop` is `value`; `smooth` eases the way into it.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub seconds: f32,
    pub prop: CameraValue,
    pub value: Numbers,
    pub smooth: bool,
}

impl TrackLine {
    /// Where it goes in a saved track.
    pub fn rank(&self) -> usize {
        match self {
            TrackLine::Camera(_) => 0,
            TrackLine::Loop => 1,
            TrackLine::Playing => 2,
            TrackLine::Key(_) => 3,
        }
    }

    pub fn keyword(&self) -> &'static str {
        KEYWORDS[self.rank()]
    }

    pub fn text(&self) -> String {
        match self {
            TrackLine::Camera(name) => format!("camera {name}"),
            TrackLine::Loop | TrackLine::Playing => self.keyword().into(),
            TrackLine::Key(k) => {
                let value = k.prop.text(&Value::Numbers(k.value));
                let ease = if k.smooth { " smooth" } else { "" };
                format!("key {} {} {value}{ease}", number_text(k.seconds), k.prop.name())
            }
        }
    }
}

/// A line inside a track block: its lowercase keyword and the words after it.
pub(super) fn track_line(keyword: &str, args: &[&str]) -> Result<TrackLine, Bad> {
    let alone = |line: TrackLine| match args {
        [] => Ok(line),
        _ => Err(bad("syntax", format!("{keyword} takes nothing after it"), format!("write {keyword} alone"))),
    };
    match keyword {
        "camera" => match args {
            [name] => Ok(TrackLine::Camera(name.to_string())),
            _ => Err(bad("syntax", "camera needs one camera name", "write it as camera NAME")),
        },
        "loop" => alone(TrackLine::Loop),
        "playing" => alone(TrackLine::Playing),
        "key" => {
            let usage = "write it as key SECONDS PROPERTY VALUE... [linear|smooth]";
            let [seconds, prop, rest @ ..] = args else {
                return Err(bad("syntax", "this key line doesn't read", usage));
            };
            let seconds =
                seconds.parse::<f32>().ok().filter(|s| (0.0..=MAX_KEY_SECONDS).contains(s)).ok_or_else(|| {
                    bad("out_of_range", format!("'{seconds}' is not a time in the track"), "use 0 to 3600 seconds")
                })?;
            let names: Vec<&str> = CameraValue::ALL.iter().filter(|p| p.count() > 0).map(|p| p.name()).collect();
            let prop = CameraValue::from_name(prop).filter(|p| p.count() > 0).ok_or_else(|| {
                let what = format!("a track can't move '{prop}'");
                bad("unknown_property", what, format!("use a number property: {}", names.join(", ")))
            })?;
            let (rest, smooth) = match rest {
                [v @ .., e] if e.eq_ignore_ascii_case("smooth") => (v, true),
                [v @ .., e] if e.eq_ignore_ascii_case("linear") => (v, false),
                v => (v, false),
            };
            let Value::Numbers(value) = prop.read(rest)? else { unreachable!("number properties read numbers") };
            Ok(TrackLine::Key(Key { seconds, prop, value, smooth }))
        }
        other => {
            let what = format!("unknown track line '{other}'");
            Err(bad("unknown_property", what, "use camera, loop, playing or key"))
        }
    }
}

/// The checks on tracks: names, a camera each, keys, every key of a
/// property later than the one before. (line, problem, error).
pub(super) fn problems(level: &super::Level) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, t) in level.tracks.iter().enumerate() {
        if let Some(first) = level.tracks[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&t.name)) {
            let what = format!("two tracks are called '{}' (the other is on line {})", t.name, first.line);
            found.push((t.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
        match t.lines.iter().find_map(|l| if let TrackLine::Camera(c) = &l.value { Some((l.line, c)) } else { None }) {
            None => {
                let what = format!("track '{}' has no camera line", t.name);
                found.push((t.line, bad("syntax", what, "add 'camera NAME' (the camera it moves)"), true));
            }
            Some((line, name)) if !level.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(name)) => {
                let what = format!("there is no camera called '{name}' in this file");
                found.push((line, bad("missing_camera", what, "write the name of a camera line in this file"), true));
            }
            Some(_) => {}
        }
        let keys: Vec<(usize, &Key)> = t
            .lines
            .iter()
            .filter_map(|l| if let TrackLine::Key(k) = &l.value { Some((l.line, k)) } else { None })
            .collect();
        if keys.is_empty() {
            let what = format!("track '{}' has no key lines, so it moves nothing", t.name);
            found.push((t.line, bad("syntax", what, "add 'key SECONDS PROPERTY VALUE...' lines"), true));
        }
        for (n, (line, k)) in keys.iter().enumerate() {
            if let Some((_, before)) = keys[..n].iter().rev().find(|(_, b)| b.prop == k.prop) {
                if k.seconds <= before.seconds {
                    let what = format!(
                        "this {} key at {} s is not after the one before ({} s)",
                        k.prop.name(),
                        k.seconds,
                        before.seconds
                    );
                    found.push((*line, bad("out_of_range", what, "list each property's keys in time order"), true));
                }
            }
        }
    }
    found
}

/// One property's keys in a playing track.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub prop: CameraValue,
    /// In time order: (seconds, value, smooth into it).
    pub keys: Vec<(f32, Numbers, bool)>,
}

/// A track ready to play: its camera (by name), its curves, its length.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRig {
    pub name: String,
    pub camera: String,
    pub looping: bool,
    pub playing: bool,
    pub curves: Vec<Curve>,
    /// The last key's time, seconds.
    pub length: f32,
}

impl LevelTrack {
    pub(super) fn rig(&self) -> TrackRig {
        let mut curves: Vec<Curve> = Vec::new();
        let mut camera = String::new();
        let (mut looping, mut playing) = (false, false);
        for l in &self.lines {
            match &l.value {
                TrackLine::Camera(c) => camera = c.clone(),
                TrackLine::Loop => looping = true,
                TrackLine::Playing => playing = true,
                TrackLine::Key(k) => match curves.iter_mut().find(|c| c.prop == k.prop) {
                    Some(c) => c.keys.push((k.seconds, k.value, k.smooth)),
                    None => curves.push(Curve { prop: k.prop, keys: vec![(k.seconds, k.value, k.smooth)] }),
                },
            }
        }
        let length = curves.iter().flat_map(|c| c.keys.iter().map(|k| k.0)).fold(0.0, f32::max);
        TrackRig { name: self.name.clone(), camera, looping, playing, curves, length }
    }
}

impl Curve {
    /// Its value `seconds` into the track: the first key's before it, the
    /// last one's after it, and between two keys linear or eased (smoothstep)
    /// as the later key says.
    pub fn at(&self, seconds: f32) -> Numbers {
        let first = self.keys[0];
        if seconds <= first.0 {
            return first.1;
        }
        for pair in self.keys.windows(2) {
            let ((t0, a, _), (t1, b, smooth)) = (pair[0], pair[1]);
            if seconds < t1 {
                let mut u = (seconds - t0) / (t1 - t0);
                if smooth {
                    u = u * u * (3.0 - 2.0 * u);
                }
                return std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u);
            }
        }
        self.keys[self.keys.len() - 1].1
    }
}
