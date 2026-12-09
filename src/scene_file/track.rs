//! Tracks in scene files: `track NAME` blocks of keyframes that move the
//! properties of a camera, an object or the scene itself over time
//! (the format is in the module doc of `scene_file`). This file owns one track line's values,
//! the checks on a track (what it moves, keys in time order) and
//! [`TrackRig`], a track ready to play: `game::camera_set` plays camera
//! tracks, `game::tracks` object and scene tracks, all from the world's step count.
//!
//! ```text
//! track sweep
//!   camera intro                 the camera it moves (or `moves NAME`: an object, or
//!                                `scene`: the scene's sun, ambient, sky and fog; one, required)
//!   loop                         start again at the end (else it plays once and stops)
//!   playing                      plays from the start of the scene (else play-track starts it)
//!   key 0 at 0 6 12              at 0 seconds, at is 0 6 12
//!   key 3 at 8 4 0 in-out        reaching it: an ease (linear, the default, in, out, in-out)
//!   key 0 fov 70
//!   key 3 fov 45
//! ```
//!
//! An object track names its object with `moves NAME`, not `object NAME`:
//! an `object` line starts an object block, and the lines after a track
//! are where objects begin. Its keys take any property `set object` sets
//! (`at`, `color`, and switches and names: `shine off`, `light spot`),
//! checked as `set object` checks them, so `moves` comes above its keys. A
//! `scene` track's keys take the scene's properties the same way. Numbers
//! blend into a key with its ease (the one ease list, `control::command::Ease`);
//! a switch or a name changes when its key's time comes, and takes no ease.
//! `smooth`, the old word, is an error naming `in-out` (the same curve).

use super::values::{bad, Bad};
use super::write::number as number_text;
use super::{Notes, Placed};
use crate::control::command::{CameraValue, Ease, Numbers, ObjectValue, SceneValue, Value};

/// The lines a track block has, in their save order (`camera`, `moves` and `scene` share the first place).
pub const KEYWORDS: [&str; 6] = ["camera", "moves", "scene", "loop", "playing", "key"];

/// Whose properties a track's keys name (from its `moves` or `scene` line above them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    Camera,
    Object,
    Scene,
}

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
    /// It moves the scene's own properties.
    Scene,
    Loop,
    Playing,
    Key(Key),
}

/// What a key sets: a camera's property or an object's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackProp {
    Camera(CameraValue),
    Object(ObjectValue),
    Scene(SceneValue),
}

impl TrackProp {
    pub fn name(self) -> &'static str {
        match self {
            TrackProp::Camera(p) => p.name(),
            TrackProp::Object(p) => p.name(),
            TrackProp::Scene(p) => p.name(),
        }
    }

    fn text(self, value: &Value) -> String {
        match self {
            TrackProp::Camera(p) => p.text(value),
            TrackProp::Object(p) => p.text(value),
            TrackProp::Scene(p) => p.text(value),
        }
    }
}

/// A keyframe: at `seconds`, `prop` is `value`; `ease` shapes the way into it (numbers only).
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub seconds: f32,
    pub prop: TrackProp,
    pub value: Value,
    pub ease: Ease,
}

impl TrackLine {
    /// Where it goes in a saved track.
    pub fn rank(&self) -> usize {
        match self {
            TrackLine::Camera(_) | TrackLine::Moves(_) | TrackLine::Scene => 0,
            TrackLine::Loop => 1,
            TrackLine::Playing => 2,
            TrackLine::Key(_) => 3,
        }
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            TrackLine::Camera(_) => "camera",
            TrackLine::Moves(_) => "moves",
            TrackLine::Scene => "scene",
            TrackLine::Loop => "loop",
            TrackLine::Playing => "playing",
            TrackLine::Key(_) => "key",
        }
    }

    pub fn text(&self) -> String {
        match self {
            TrackLine::Camera(name) => format!("camera {name}"),
            TrackLine::Moves(name) => format!("moves {name}"),
            TrackLine::Scene | TrackLine::Loop | TrackLine::Playing => self.keyword().into(),
            TrackLine::Key(k) => {
                let value = k.prop.text(&k.value);
                let ease = if k.ease == Ease::Linear { String::new() } else { format!(" {}", k.ease.name()) };
                format!("key {} {} {value}{ease}", number_text(k.seconds), k.prop.name())
            }
        }
    }
}

/// A line inside a track block: its lowercase keyword and the words after
/// it; `keys` says whose properties its keys name (a `moves` or `scene` line above).
pub(super) fn track_line(keyword: &str, args: &[&str], keys: Keys) -> Result<TrackLine, Bad> {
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
        "scene" => alone(TrackLine::Scene),
        "loop" => alone(TrackLine::Loop),
        "playing" => alone(TrackLine::Playing),
        "key" => {
            let usage = "write it as key SECONDS PROPERTY VALUE... [linear|in|out|in-out]";
            let [seconds, prop, rest @ ..] = args else {
                return Err(bad("syntax", "this key line doesn't read", usage));
            };
            let seconds =
                seconds.parse::<f32>().ok().filter(|s| (0.0..=MAX_KEY_SECONDS).contains(s)).ok_or_else(|| {
                    bad("out_of_range", format!("'{seconds}' is not a time in the track"), "use 0 to 3600 seconds")
                })?;
            if rest.last().is_some_and(|e| e.eq_ignore_ascii_case("smooth")) {
                let what = "smooth is now called in-out (the same curve), one of the eases every animation takes";
                return Err(bad("syntax", what, "write in-out (or linear, in, out)"));
            }
            // An ease ends a number key; a switch or a name changes at its key and takes none.
            let eased = |blends: bool| match rest {
                [v @ .., e] if blends => match Ease::from_name(e) {
                    Some(ease) => (v, ease),
                    None => (rest, Ease::Linear),
                },
                v => (v, Ease::Linear),
            };
            let (prop, value, ease) = if keys == Keys::Scene {
                let p = SceneValue::from_name(prop).ok_or_else(|| {
                    let names: Vec<&str> = SceneValue::ALL.iter().map(|p| p.name()).collect();
                    let what = format!("a track can't move the scene's '{prop}'");
                    bad("unknown_property", what, format!("use a scene property: {}", names.join(", ")))
                })?;
                let (rest, ease) = eased(p.blends());
                (TrackProp::Scene(p), p.read(rest)?, ease)
            } else if keys == Keys::Object {
                let p = ObjectValue::from_name(prop).filter(|p| p.settable()).ok_or_else(|| {
                    let what = format!("a track can't move an object's '{prop}'");
                    bad("unknown_property", what, "use a property set object can set (lumel help scene)")
                })?;
                let (rest, ease) = eased(p.blends());
                (TrackProp::Object(p), p.read(rest)?, ease)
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
                let (rest, ease) = eased(true);
                (TrackProp::Camera(p), p.read(rest)?, ease)
            };
            Ok(TrackLine::Key(Key { seconds, prop, value, ease }))
        }
        other => {
            let what = format!("unknown track line '{other}'");
            Err(bad("unknown_property", what, "use camera, moves, scene, loop, playing or key"))
        }
    }
}

/// The checks on tracks: names, a camera each, keys, every key of a
/// property later than the one before. (line, problem, error).
pub(super) fn problems(scene_file: &super::SceneFile, names: &super::Names) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, t) in scene_file.tracks.iter().enumerate() {
        if let Some(first) = scene_file.tracks[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&t.name)) {
            let what = format!("two tracks are called '{}' (the other is on line {})", t.name, first.line);
            found.push((t.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
        let target = t.lines.iter().find(|l| l.value.rank() == 0);
        let first_key = t.lines.iter().find(|l| matches!(l.value, TrackLine::Key(_))).map(|l| l.line);
        match target.map(|l| (l.line, &l.value)) {
            None => {
                let what = format!("track '{}' has no camera, moves or scene line", t.name);
                let fix = "add 'camera NAME' (the camera it moves), 'moves NAME' (the object) or 'scene' (the \
                           scene's sun, ambient, sky and fog), above the keys";
                found.push((t.line, bad("syntax", what, fix), true));
            }
            Some((line, TrackLine::Camera(name)))
                if !scene_file.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(name)) =>
            {
                let what = format!("there is no camera called '{name}' in this file");
                found.push((line, bad("missing_camera", what, "write the name of a camera line in this file"), true));
            }
            Some((line, TrackLine::Moves(name))) => {
                if !names.knows(scene_file, name) {
                    let what = format!("there is no object called '{name}' in this file");
                    found.push((line, bad("missing_object", what, "write the name of an object in this file"), true));
                }
                if first_key.is_some_and(|k| k < line) {
                    let what =
                        format!("track '{}' has keys above its moves line, so they were read as a camera's", t.name);
                    found.push((line, bad("syntax", what, "move the moves line above the keys"), true));
                }
            }
            Some((line, TrackLine::Scene)) if first_key.is_some_and(|k| k < line) => {
                let what = format!("track '{}' has keys above its scene line, so they were read as a camera's", t.name);
                found.push((line, bad("syntax", what, "move the scene line above the keys"), true));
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
    /// In time order: (seconds, value, the ease into it).
    pub keys: Vec<(f32, Value, Ease)>,
}

/// A track ready to play: its camera or object (by name), its curves, its length.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRig {
    pub name: String,
    /// The camera it moves ("" for an object's track).
    pub camera: String,
    /// The object it moves (`moves NAME`), if it is an object's track.
    pub object: Option<String>,
    /// It moves the scene's own properties (`scene`).
    pub scene: bool,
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
        let (mut looping, mut playing, mut scene) = (false, false, false);
        for l in &self.lines {
            match &l.value {
                TrackLine::Camera(c) => camera = c.clone(),
                TrackLine::Moves(o) => object = Some(o.clone()),
                TrackLine::Scene => scene = true,
                TrackLine::Loop => looping = true,
                TrackLine::Playing => playing = true,
                TrackLine::Key(k) => match curves.iter_mut().find(|c| c.prop == k.prop) {
                    Some(c) => c.keys.push((k.seconds, k.value.clone(), k.ease)),
                    None => curves.push(Curve { prop: k.prop, keys: vec![(k.seconds, k.value.clone(), k.ease)] }),
                },
            }
        }
        let length = curves.iter().flat_map(|c| c.keys.iter().map(|k| k.0)).fold(0.0, f32::max);
        TrackRig { name: self.name.clone(), camera, object, scene, looping, playing, curves, length }
    }
}

impl Curve {
    /// The key whose value holds `seconds` into the track (the last one at
    /// or before it; the first before any): a switch or a name has that key's value.
    pub fn key_at(&self, seconds: f32) -> usize {
        self.keys.partition_point(|k| k.0 <= seconds).saturating_sub(1)
    }

    /// Its value `seconds` into the track: the first key's before it, the
    /// last one's after it, between two number keys blended with the later
    /// key's ease, and a switch or a name the value of [`Curve::key_at`].
    pub fn value_at(&self, seconds: f32) -> Value {
        let i = self.key_at(seconds);
        let (t0, a, _) = &self.keys[i];
        match (self.keys.get(i + 1), a) {
            (Some((t1, Value::Numbers(b), ease)), Value::Numbers(a)) if seconds > *t0 => {
                let u = ease.apply((seconds - t0) / (t1 - t0));
                Value::Numbers(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u))
            }
            _ => a.clone(),
        }
    }

    /// [`Curve::value_at`] for a number curve (a camera's).
    pub fn at(&self, seconds: f32) -> Numbers {
        match self.value_at(seconds) {
            Value::Numbers(n) => n,
            _ => [0.0; 4],
        }
    }
}
