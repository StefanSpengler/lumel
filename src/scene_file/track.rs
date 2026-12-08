//! Tracks in scene files: `track NAME` blocks of keyframes that move the
//! number properties of a camera or of an object over time (the format is
//! in the module doc of `scene_file`). This file owns one track line's values,
//! the checks on a track (what it moves, keys in time order) and
//! [`TrackRig`], a track ready to play: `game::camera_set` plays camera
//! tracks, `game::tracks` object tracks, both from the world's step count.
//!
//! ```text
//! track sweep
//!   camera intro                 the camera it moves (or `moves NAME`: an object; one, required)
//!   loop                         start again at the end (else it plays once and stops)
//!   playing                      plays from the start of the scene (else play-track starts it)
//!   key 0 at 0 6 12              at 0 seconds, at is 0 6 12
//!   key 3 at 8 4 0 smooth        reaching the next key: linear (default) or smooth (eased)
//!   key 0 fov 70
//!   key 3 fov 45
//! ```
//!
//! An object track names its object with `moves NAME`, not `object NAME`:
//! an `object` line starts an object block, and the lines after a track
//! are where objects begin. Its keys take the object table's number
//! properties (`at`, `turn`, `color`...), checked as `set object` checks
//! them, so `moves` comes above its keys.

use super::values::{bad, Bad};
use super::write::number as number_text;
use super::{Notes, Placed};
use crate::control::command::{CameraValue, Numbers, ObjectValue, Value};

/// The lines a track block has, in their save order (`camera` and `moves` share the first place).
pub const KEYWORDS: [&str; 5] = ["camera", "moves", "loop", "playing", "key"];

/// Longest a key may be from a track's start, in seconds (one hour).
pub const MAX_KEY_SECONDS: f32 = 3600.0;

/// One `track NAME` block.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileTrack {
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
    /// The object it moves.
    Moves(String),
    Loop,
    Playing,
    Key(Key),
}

/// What a key sets: a camera's property or an object's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackProp {
    Camera(CameraValue),
    Object(ObjectValue),
}

impl TrackProp {
    pub fn name(self) -> &'static str {
        match self {
            TrackProp::Camera(p) => p.name(),
            TrackProp::Object(p) => p.name(),
        }
    }

    fn text(self, value: &Value) -> String {
        match self {
            TrackProp::Camera(p) => p.text(value),
            TrackProp::Object(p) => p.text(value),
        }
    }
}

/// A keyframe: at `seconds`, `prop` is `value`; `smooth` eases the way into it.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub seconds: f32,
    pub prop: TrackProp,
    pub value: Numbers,
    pub smooth: bool,
}

impl TrackLine {
    /// Where it goes in a saved track.
    pub fn rank(&self) -> usize {
        match self {
            TrackLine::Camera(_) | TrackLine::Moves(_) => 0,
            TrackLine::Loop => 1,
            TrackLine::Playing => 2,
            TrackLine::Key(_) => 3,
        }
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            TrackLine::Camera(_) => "camera",
            TrackLine::Moves(_) => "moves",
            TrackLine::Loop => "loop",
            TrackLine::Playing => "playing",
            TrackLine::Key(_) => "key",
        }
    }

    pub fn text(&self) -> String {
        match self {
            TrackLine::Camera(name) => format!("camera {name}"),
            TrackLine::Moves(name) => format!("moves {name}"),
            TrackLine::Loop | TrackLine::Playing => self.keyword().into(),
            TrackLine::Key(k) => {
                let value = k.prop.text(&Value::Numbers(k.value));
                let ease = if k.smooth { " smooth" } else { "" };
                format!("key {} {} {value}{ease}", number_text(k.seconds), k.prop.name())
            }
        }
    }
}

/// A line inside a track block: its lowercase keyword and the words after
/// it; `object` when the track has a `moves` line above (its keys are an object's).
pub(super) fn track_line(keyword: &str, args: &[&str], object: bool) -> Result<TrackLine, Bad> {
    let alone = |line: TrackLine| match args {
        [] => Ok(line),
        _ => Err(bad("syntax", format!("{keyword} takes nothing after it"), format!("write {keyword} alone"))),
    };
    match keyword {
        "camera" => match args {
            [name] => Ok(TrackLine::Camera(name.to_string())),
            _ => Err(bad("syntax", "camera needs one camera name", "write it as camera NAME")),
        },
        "moves" => match args {
            [] => Err(bad("syntax", "moves needs the name of an object", "write it as moves NAME")),
            name => Ok(TrackLine::Moves(name.join(" "))),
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
            let (rest, smooth) = match rest {
                [v @ .., e] if e.eq_ignore_ascii_case("smooth") => (v, true),
                [v @ .., e] if e.eq_ignore_ascii_case("linear") => (v, false),
                v => (v, false),
            };
            let (prop, value) = if object {
                let movable = |p: &ObjectValue| p.count() > 0 && p.settable();
                let names: Vec<&str> = ObjectValue::ALL.iter().filter(|p| movable(p)).map(|p| p.name()).collect();
                let p = ObjectValue::from_name(prop).filter(movable).ok_or_else(|| {
                    let what = format!("a track can't move an object's '{prop}'");
                    bad("unknown_property", what, format!("use a number property: {}", names.join(", ")))
                })?;
                (TrackProp::Object(p), p.read(rest)?)
            } else {
                let names: Vec<&str> = CameraValue::ALL.iter().filter(|p| p.count() > 0).map(|p| p.name()).collect();
                let p = CameraValue::from_name(prop).filter(|p| p.count() > 0).ok_or_else(|| {
                    let what = format!("a track can't move '{prop}'");
                    let fix = format!(
                        "use a camera's number property: {} (an object's track has a moves line above its keys)",
                        names.join(", ")
                    );
                    bad("unknown_property", what, fix)
                })?;
                (TrackProp::Camera(p), p.read(rest)?)
            };
            let Value::Numbers(value) = value else { unreachable!("number properties read numbers") };
            Ok(TrackLine::Key(Key { seconds, prop, value, smooth }))
        }
        other => {
            let what = format!("unknown track line '{other}'");
            Err(bad("unknown_property", what, "use camera, moves, loop, playing or key"))
        }
    }
}

/// The checks on tracks: names, a camera each, keys, every key of a
/// property later than the one before. (line, problem, error).
pub(super) fn problems(scene_file: &super::SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, t) in scene_file.tracks.iter().enumerate() {
        if let Some(first) = scene_file.tracks[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&t.name)) {
            let what = format!("two tracks are called '{}' (the other is on line {})", t.name, first.line);
            found.push((t.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
        let target = t.lines.iter().find(|l| matches!(l.value, TrackLine::Camera(_) | TrackLine::Moves(_)));
        match target.map(|l| (l.line, &l.value)) {
            None => {
                let what = format!("track '{}' has no camera or moves line", t.name);
                let fix = "add 'camera NAME' (the camera it moves) or 'moves NAME' (the object), above the keys";
                found.push((t.line, bad("syntax", what, fix), true));
            }
            Some((line, TrackLine::Camera(name)))
                if !scene_file.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(name)) =>
            {
                let what = format!("there is no camera called '{name}' in this file");
                found.push((line, bad("missing_camera", what, "write the name of a camera line in this file"), true));
            }
            Some((line, TrackLine::Moves(name))) => {
                if scene_file.find(name).is_none() {
                    let what = format!("there is no object called '{name}' in this file");
                    found.push((line, bad("missing_object", what, "write the name of an object in this file"), true));
                }
                let first_key = t.lines.iter().find(|l| matches!(l.value, TrackLine::Key(_))).map(|l| l.line);
                if first_key.is_some_and(|k| k < line) {
                    let what =
                        format!("track '{}' has keys above its moves line, so they were read as a camera's", t.name);
                    found.push((line, bad("syntax", what, "move the moves line above the keys"), true));
                }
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
    pub prop: TrackProp,
    /// In time order: (seconds, value, smooth into it).
    pub keys: Vec<(f32, Numbers, bool)>,
}

/// A track ready to play: its camera or object (by name), its curves, its length.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRig {
    pub name: String,
    /// The camera it moves ("" for an object's track).
    pub camera: String,
    /// The object it moves (`moves NAME`), if it is an object's track.
    pub object: Option<String>,
    pub looping: bool,
    pub playing: bool,
    pub curves: Vec<Curve>,
    /// The last key's time, seconds.
    pub length: f32,
}

impl SceneFileTrack {
    pub fn rig(&self) -> TrackRig {
        let mut curves: Vec<Curve> = Vec::new();
        let mut camera = String::new();
        let mut object = None;
        let (mut looping, mut playing) = (false, false);
        for l in &self.lines {
            match &l.value {
                TrackLine::Camera(c) => camera = c.clone(),
                TrackLine::Moves(o) => object = Some(o.clone()),
                TrackLine::Loop => looping = true,
                TrackLine::Playing => playing = true,
                TrackLine::Key(k) => match curves.iter_mut().find(|c| c.prop == k.prop) {
                    Some(c) => c.keys.push((k.seconds, k.value, k.smooth)),
                    None => curves.push(Curve { prop: k.prop, keys: vec![(k.seconds, k.value, k.smooth)] }),
                },
            }
        }
        let length = curves.iter().flat_map(|c| c.keys.iter().map(|k| k.0)).fold(0.0, f32::max);
        TrackRig { name: self.name.clone(), camera, object, looping, playing, curves, length }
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
