//! Cameras in scene files: `camera NAME` blocks, `blend` lines and the
//! `mouse` line (the format is in the module doc of `scene_file`). This file owns
//! one camera line's values (read, each checked against its range, and
//! written back), which lines each mode uses, and [`super::Rig`]: a camera with
//! every default filled in, which the running game moves (`game::cameras`).

use super::rules::Selves;
use super::values::{bad, degrees, limit, number, Bad, MAX_DISTANCE};
use super::write::{degrees as degrees_text, number as number_text};
use super::{Notes, Placed};
use crate::camera::{Projection, Viewport};
use crate::control::command::{CameraValue, FilmValue, RigValue, Value};
use crate::math::Vec3;

/// One `camera NAME` block.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileCamera {
    pub name: String,
    pub line: usize,
    pub notes: Notes,
    /// In file order; written back in [`CameraProp::rank`] order.
    pub properties: Vec<Placed<CameraProp>>,
}

/// How a camera places itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    /// At the player's eyes.
    FirstPerson,
    /// Behind its target, turned by the player, `shoulder` to the side.
    Orbit,
    /// Standing at `at`, looking at a point or an object.
    Fixed,
    /// An orbit looking down at a pitch the player can't change.
    TopDown,
}

impl CameraMode {
    pub const ALL: [CameraMode; 4] =
        [CameraMode::FirstPerson, CameraMode::Orbit, CameraMode::Fixed, CameraMode::TopDown];

    pub fn name(self) -> &'static str {
        ["first-person", "orbit", "fixed", "top-down"][self as usize]
    }

    /// The player turns this camera (fixed cameras look where their file says).
    pub fn follows_turns(self) -> bool {
        self != CameraMode::Fixed
    }
}

/// One line inside a camera block.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraProp {
    Mode(CameraMode),
    /// `player` or an object's name.
    Target(String),
    /// The offset and rotation turn with the target's heading.
    TurnWith(bool),
    At(Vec3),
    Look(Vec3),
    LookAt(String),
    Distance(f32),
    Height(f32),
    Shoulder(f32),
    /// Metres from the target: right, up, back (the general form of shoulder and height).
    Offset(Vec3),
    /// Radians the view turns from where it faces: yaw, pitch, roll.
    Rotate(Vec3),
    /// Radians: the pitch it sets on going live (if given), the lowest and the highest.
    Pitch {
        start: Option<f32>,
        min: f32,
        max: f32,
    },
    /// Vertical field of view, radians.
    Fov(f32),
    /// Half-lives of following the target: right, up, back (one number written: all three).
    Smooth(Vec3),
    Collide(f32),
    EaseOut(f32),
    Hold(f32),
    FadeNear(f32),
    Priority(i32),
    Projection(Projection),
    /// The world height an orthographic camera shows, metres.
    OrthoSize(f32),
    /// The nearest and farthest distance drawn, metres.
    Near(f32),
    Far(f32),
    /// Where in the window it draws (fractions from the top-left).
    Viewport(Viewport),
    /// Drawn every frame in its viewport, live or not.
    Show(bool),
    /// Which drawn camera goes over which: higher on top (ties: the live one, then file order).
    Order(i32),
    /// Layer names it doesn't draw, as written.
    Hide(Vec<String>),
    /// Exposure, tone curve, white balance, auto exposure or bloom, as written (`control::film_value`).
    Film(FilmValue, Value),
    /// A building block of how it moves, frames, shakes and sees, as written (`control::rig_value`).
    Rig(RigValue, Value),
}

/// Steepest pitch a camera may have, in radians (the camera's own limit).
const MAX_PITCH: f32 = 1.5;

impl CameraProp {
    /// Every keyword, in the order a saved camera lists them.
    pub const KEYWORDS: [&'static str; 86] = [
        "mode",
        "target",
        "turn-with",
        "at",
        "look",
        "look-at",
        "distance",
        "height",
        "shoulder",
        "offset",
        "rotate",
        "pitch",
        "fov",
        "smooth",
        "collide",
        "ease-out",
        "hold",
        "fade-near",
        "priority",
        "projection",
        "ortho-size",
        "near",
        "far",
        "viewport",
        "show",
        "order",
        "hide",
        // The film lines, in `FilmValue::ALL` order (a test holds them to it).
        "exposure",
        "tonemap",
        "white-balance",
        "tint",
        "auto-exposure",
        "exposure-min",
        "exposure-max",
        "adapt-up",
        "adapt-down",
        "meter-target",
        "bloom",
        "bloom-radius",
        "cdl-slope",
        "cdl-offset",
        "cdl-power",
        "contrast",
        "lift",
        "gamma",
        "gain",
        "shadows-tint",
        "midtones-tint",
        "highlights-tint",
        "shadows-end",
        "highlights-start",
        "split-shadows",
        "split-highlights",
        "split-balance",
        "saturation",
        "dither",
        "vignette",
        "vignette-smoothness",
        "vignette-roundness",
        "vignette-center",
        "natural-vignette",
        "chromatic-aberration",
        "grain",
        "grain-response",
        "grain-size",
        "distortion",
        "distortion-tangential",
        "distortion-scale",
        "panini",
        "panini-squeeze",
        "anti-aliasing",
        "taa-feedback",
        "taa-sharpen",
        "depth-of-field",
        "f-stop",
        "focus-distance",
        "autofocus",
        "autofocus-point",
        "aperture-blades",
        "blade-rotation",
        "max-blur",
        "dof-rings",
        "shutter-angle",
        "blur-samples",
        "blur-max-length",
        "blur-source",
    ];

    /// Where this line goes in a saved camera (its place in [`CameraProp::KEYWORDS`]).
    pub fn rank(&self) -> usize {
        use CameraProp::*;
        match self {
            Mode(_) => 0,
            Target(_) => 1,
            TurnWith(_) => 2,
            At(_) => 3,
            Look(_) => 4,
            LookAt(_) => 5,
            Distance(_) => 6,
            Height(_) => 7,
            Shoulder(_) => 8,
            Offset(_) => 9,
            Rotate(_) => 10,
            Pitch { .. } => 11,
            Fov(_) => 12,
            Smooth(_) => 13,
            Collide(_) => 14,
            EaseOut(_) => 15,
            Hold(_) => 16,
            FadeNear(_) => 17,
            Priority(_) => 18,
            Projection(_) => 19,
            OrthoSize(_) => 20,
            Near(_) => 21,
            Far(_) => 22,
            Viewport(_) => 23,
            Show(_) => 24,
            Order(_) => 25,
            Hide(_) => 26,
            Film(f, _) => 27 + f.index(),
            Rig(r, _) => CameraProp::KEYWORDS.len() + r.index(),
        }
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            CameraProp::Rig(r, _) => r.name(),
            _ => CameraProp::KEYWORDS[self.rank()],
        }
    }

    /// Every keyword a camera block reads: [`CameraProp::KEYWORDS`], then the building blocks'.
    pub fn every_keyword() -> impl Iterator<Item = &'static str> {
        CameraProp::KEYWORDS.into_iter().chain(RigValue::ALL.into_iter().map(RigValue::name))
    }

    /// The keyword most like `word` (a typo or two away, or a word people
    /// use for it, such as `zoom` for fov); `None` if nothing is close.
    pub fn closest(word: &str) -> Option<&'static str> {
        let word = word.to_ascii_lowercase();
        let also: &[(&str, &str)] =
            &[("zoom", "fov"), ("damping", "smooth"), ("lag", "smooth"), ("follow", "target"), ("clip", "near")];
        let words = CameraProp::every_keyword()
            .map(|k| (k, k))
            .chain(also.iter().copied())
            .chain(RigValue::ALL.into_iter().flat_map(|r| r.also().iter().map(move |a| (*a, r.name()))));
        let (best, cost) =
            words.map(|(w, k)| (k, crate::control::object_value::edits(&word, w))).min_by_key(|c| c.1)?;
        (cost <= 2.min(word.len().saturating_sub(1))).then_some(best)
    }

    /// The object this line names, if any (`player` is the player, not an object).
    pub fn names(&self) -> Option<&str> {
        match self {
            CameraProp::Target(name) if !name.eq_ignore_ascii_case("player") => Some(name),
            CameraProp::LookAt(name) => Some(name),
            CameraProp::Rig(RigValue::Confine, Value::Name(name)) if !name.eq_ignore_ascii_case("none") => Some(name),
            _ => None,
        }
    }

    /// Whether a camera of `mode` uses this line.
    pub fn used_by(&self, mode: CameraMode) -> bool {
        let k = self.keyword();
        if super::views::KEYWORDS.contains(&k) || matches!(self, CameraProp::Film(..)) {
            return true; // how and where it draws, and its film: every mode
        }
        if let CameraProp::Rig(r, _) = self {
            return r.used_by(mode);
        }
        match mode {
            CameraMode::FirstPerson => {
                matches!(k, "mode" | "pitch" | "fov" | "fade-near" | "priority" | "offset" | "rotate")
            }
            CameraMode::Fixed => !matches!(k, "distance" | "height" | "shoulder" | "pitch"),
            CameraMode::Orbit | CameraMode::TopDown => !matches!(k, "at" | "look" | "look-at"),
        }
    }

    /// The line after its keyword, as `to_text` writes it.
    pub fn text(&self) -> String {
        let v = |v: Vec3| format!("{} {} {}", number_text(v.x), number_text(v.y), number_text(v.z));
        use CameraProp::*;
        let rest = match self {
            Mode(m) => m.name().to_string(),
            Target(s) | LookAt(s) => s.clone(),
            At(p) | Look(p) | Offset(p) => v(*p),
            Rotate(r) => format!("{} {} {}", degrees_text(r.x), degrees_text(r.y), degrees_text(r.z)),
            TurnWith(on) => (if *on { "on" } else { "off" }).to_string(),
            Distance(n) | Height(n) | Shoulder(n) | Collide(n) | EaseOut(n) | Hold(n) | FadeNear(n) => number_text(*n),
            Smooth(s) if s.x == s.y && s.y == s.z => number_text(s.x),
            Smooth(s) => v(*s),
            Pitch { start, min, max } => {
                let start = start.map(|s| format!("{} ", degrees_text(s))).unwrap_or_default();
                format!("{start}{} {}", degrees_text(*min), degrees_text(*max))
            }
            Fov(f) => degrees_text(*f),
            Priority(p) | Order(p) => p.to_string(),
            Projection(p) => p.name().to_string(),
            OrthoSize(n) | Near(n) | Far(n) => number_text(*n),
            Viewport(v) => [v.x, v.y, v.width, v.height].map(number_text).join(" "),
            Show(on) => (if *on { "on" } else { "off" }).to_string(),
            Hide(names) => names.join(" "),
            Film(f, value) => CameraValue::Film(*f).text(value),
            Rig(r, value) => r.text(value),
        };
        format!("{} {rest}", self.keyword())
    }
}

fn usage(keyword: &str) -> &'static str {
    match keyword {
        "mode" => "mode first-person, mode orbit, mode fixed or mode top-down",
        "target" => "target player or target NAME",
        "at" => "at X Y Z",
        "look" => "look X Y Z",
        "look-at" => "look-at NAME",
        "turn-with" => "turn-with on or turn-with off",
        "offset" => "offset RIGHT UP BACK (metres, each within 100)",
        "rotate" => "rotate YAW PITCH ROLL (degrees, each within 360)",
        "pitch" => "pitch MIN MAX or pitch START MIN MAX (degrees, within 85)",
        "fov" => "fov DEGREES (vertical, 1 to 170)",
        "priority" => "priority N (a whole number)",
        "order" => "order N (a whole number; higher draws on top)",
        "projection" => "projection perspective or projection orthographic",
        "viewport" => "viewport X Y WIDTH HEIGHT (fractions of the window, 0 to 1, from the top-left)",
        "show" => "show on or show off",
        "hide" => "hide LAYER... (one or more layer names)",
        _ => "the keyword and one number",
    }
}

fn wrong(keyword: &str) -> Bad {
    bad("syntax", format!("this camera {keyword} line doesn't read"), format!("write it as {}", usage(keyword)))
}

/// A line inside a camera block: its lowercase keyword and the words after it.
pub(super) fn camera_prop(keyword: &str, args: &[&str]) -> Result<CameraProp, Bad> {
    // A line that is gone says what replaced it.
    if ["recenter", "recentre", "recentering", "auto-center", "auto-centre"].contains(&keyword) {
        let what = "recenter is no longer a camera line: a game turns the view back itself";
        let fix = "add the scene line 'script scripts/recenter.script' (it waits for idle_time(), then runs \
                   set player turn YAW PITCH SECONDS EASE); see scenes/camera-motion.scene";
        return Err(bad("old_line", what, fix));
    }
    let one = || match args {
        [n] => number(n),
        _ => Err(wrong(keyword)),
    };
    let within =
        |lo: f32, hi: f32| one().and_then(|v| limit(v, (lo..=hi).contains(&v), keyword, &format!("from {lo} to {hi}")));
    let point = || {
        let [x, y, z] = args else { return Err(wrong(keyword)) };
        let n = |s: &str| number(s).and_then(|v| limit(v, v.abs() <= MAX_DISTANCE, keyword, "from -100000 to 100000"));
        Ok(Vec3::new(n(x)?, n(y)?, n(z)?))
    };
    let name = || if args.is_empty() { Err(wrong(keyword)) } else { Ok(args.join(" ")) };
    Ok(match keyword {
        "mode" => {
            let [m] = args else { return Err(wrong(keyword)) };
            let mode = CameraMode::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(m));
            CameraProp::Mode(mode.ok_or_else(|| wrong(keyword))?)
        }
        "target" => CameraProp::Target(name()?),
        "look-at" => CameraProp::LookAt(name()?),
        "at" => CameraProp::At(point()?),
        "look" => CameraProp::Look(point()?),
        "distance" => CameraProp::Distance(within(0.0, 1000.0)?),
        "height" => CameraProp::Height(within(-100.0, 100.0)?),
        "shoulder" => CameraProp::Shoulder(within(-100.0, 100.0)?),
        "offset" => {
            let [x, y, z] = args else { return Err(wrong(keyword)) };
            let n = |s: &str| number(s).and_then(|v| limit(v, v.abs() <= 100.0, keyword, "from -100 to 100"));
            CameraProp::Offset(Vec3::new(n(x)?, n(y)?, n(z)?))
        }
        "rotate" => {
            let [x, y, z] = args else { return Err(wrong(keyword)) };
            let full = 360f32.to_radians();
            let n = |s: &str| degrees(s).and_then(|v| limit(v, v.abs() <= full, keyword, "within 360 degrees"));
            CameraProp::Rotate(Vec3::new(n(x)?, n(y)?, n(z)?))
        }
        "turn-with" => match args {
            [on] if on.eq_ignore_ascii_case("on") => CameraProp::TurnWith(true),
            [off] if off.eq_ignore_ascii_case("off") => CameraProp::TurnWith(false),
            _ => return Err(wrong(keyword)),
        },
        "pitch" => {
            let angles = args.iter().map(|s| degrees(s)).collect::<Result<Vec<f32>, Bad>>()?;
            let steep = |a: f32| limit(a, a.abs() <= MAX_PITCH, "a camera's pitch", "within 85 degrees");
            let (start, min, max) = match angles[..] {
                [min, max] => (None, min, max),
                [start, min, max] => (Some(steep(start)?), min, max),
                _ => return Err(wrong(keyword)),
            };
            let (min, max) = (steep(min)?, steep(max)?);
            if min > max {
                return Err(bad("out_of_range", "the lowest pitch is above the highest", "write MIN before MAX"));
            }
            if start.is_some_and(|s| s < min || s > max) {
                return Err(bad("out_of_range", "the start pitch is outside MIN to MAX", "start between them"));
            }
            CameraProp::Pitch { start, min, max }
        }
        "fov" => {
            let [d] = args else { return Err(wrong(keyword)) };
            let fov = degrees(d)?;
            if !(1f32.to_radians()..=170f32.to_radians()).contains(&fov) {
                return Err(bad(
                    "out_of_range",
                    format!("fov is {d}, but it must be 1 to 170"),
                    "use 1 to 170 degrees",
                ));
            }
            CameraProp::Fov(fov)
        }
        "smooth" => {
            let Value::Numbers(v) = CameraValue::Smooth.read(args)? else { return Err(wrong(keyword)) };
            CameraProp::Smooth(Vec3::new(v[0], v[1], v[2]))
        }
        "collide" => CameraProp::Collide(within(0.0, 10.0)?),
        "ease-out" => CameraProp::EaseOut(within(0.0, 60.0)?),
        "hold" => CameraProp::Hold(within(0.0, 60.0)?),
        "fade-near" => CameraProp::FadeNear(within(0.0, 100.0)?),
        "priority" => {
            let [p] = args else { return Err(wrong(keyword)) };
            let p = p.parse::<i32>().map_err(|_| wrong(keyword))?;
            CameraProp::Priority(limit(p, p.abs() <= 1_000_000, "priority", "from -1000000 to 1000000")?)
        }
        "order" => {
            let [p] = args else { return Err(wrong(keyword)) };
            let p = p.parse::<i32>().map_err(|_| wrong(keyword))?;
            CameraProp::Order(limit(p, p.abs() <= 1_000_000, "order", "from -1000000 to 1000000")?)
        }
        "projection" => {
            let [p] = args else { return Err(wrong(keyword)) };
            let p = Projection::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(p));
            CameraProp::Projection(p.ok_or_else(|| wrong(keyword))?)
        }
        "ortho-size" => CameraProp::OrthoSize(within(0.01, MAX_DISTANCE)?),
        "near" => CameraProp::Near(within(0.001, 1000.0)?),
        "far" => CameraProp::Far(within(0.01, MAX_DISTANCE)?),
        "viewport" => {
            let [x, y, w, h] = args else { return Err(wrong(keyword)) };
            let n = |s: &str| number(s).and_then(|v| limit(v, (0.0..=1.0).contains(&v), keyword, "from 0 to 1"));
            let v = Viewport { x: n(x)?, y: n(y)?, width: n(w)?, height: n(h)? };
            if v.width <= 0.0 || v.height <= 0.0 {
                return Err(bad("out_of_range", "the viewport has no area", "give it a WIDTH and HEIGHT above 0"));
            }
            if v.x + v.width > 1.0 + 1e-6 || v.y + v.height > 1.0 + 1e-6 {
                let what = "the viewport goes past the window's edge";
                return Err(bad("out_of_range", what, "keep X + WIDTH and Y + HEIGHT at most 1"));
            }
            CameraProp::Viewport(v)
        }
        "show" => match args {
            [on] if on.eq_ignore_ascii_case("on") => CameraProp::Show(true),
            [off] if off.eq_ignore_ascii_case("off") => CameraProp::Show(false),
            _ => return Err(wrong(keyword)),
        },
        "hide" if !args.is_empty() => CameraProp::Hide(args.iter().map(|s| s.to_string()).collect()),
        "hide" => return Err(wrong(keyword)),
        film if FilmValue::from_name(film).is_some() => {
            let f = FilmValue::from_name(film).expect("matched above");
            CameraProp::Film(f, CameraValue::Film(f).read(args)?)
        }
        block if RigValue::from_name(block).is_some() => {
            let r = RigValue::from_name(block).expect("matched above");
            CameraProp::Rig(r, r.read_line(args)?)
        }
        other => {
            let what = format!("unknown camera line '{other}'");
            let every = CameraProp::every_keyword().collect::<Vec<_>>().join(", ");
            let fix = match CameraProp::closest(other) {
                Some(k) => format!("did you mean {k}? (lines: {every})"),
                None => format!("use one of: {every}"),
            };
            return Err(bad("unknown_property", what, fix));
        }
    })
}

/// What is wrong with a camera's `path NAME` (or a command's), if anything:
/// no path block of that name (with the nearest one's name to try).
pub(super) fn path_problem(scene_file: &super::SceneFile, name: &str) -> Option<Bad> {
    let names: Vec<&str> = scene_file.paths.iter().map(|p| p.name.as_str()).collect();
    if name.eq_ignore_ascii_case("none") || names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return None;
    }
    let what = format!("there is no path called '{name}' in this file");
    let near = names
        .iter()
        .filter(|n| crate::control::object_value::edits(n, name) <= 2)
        .min_by_key(|n| crate::control::object_value::edits(n, name));
    let fix = match near {
        Some(n) => format!("did you mean {n}? (a path block above the cameras: path NAME, then point lines)"),
        None => "add a path block above the cameras: path NAME, then point X Y Z lines".to_string(),
    };
    Some(bad("missing_path", what, fix))
}

/// The members of a `group` line (or a command's) that name no object.
pub(super) fn group_problems(scene_file: &super::SceneFile, value: &Value) -> Vec<Bad> {
    let Value::Name(text) = value else { return Vec::new() };
    let named = super::tuning::members_of(text).filter(|n| !n.eq_ignore_ascii_case("none"));
    let missing = named.filter(|n| !scene_file.knows(n));
    let what = |n: &str| format!("group names '{n}', but no object in this file has that name");
    let fix = "write the names of objects in this file, split by commas: group cart, post 1";
    missing.map(|n| bad("missing_object", what(n), fix)).collect()
}

/// The checks across cameras and objects: names, modes, what each camera
/// and trigger names, lines a mode doesn't use. (line, problem, error).
pub(super) fn problems(scene_file: &super::SceneFile, names: &super::Names) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    let camera = |name: &str| scene_file.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(name));
    let missing = |name: &str| {
        let what = format!("there is no camera called '{name}' in this file");
        bad("missing_camera", what, "write the name of a camera line in this file, or add that camera")
    };
    for (i, c) in scene_file.cameras.iter().enumerate() {
        if let Some(first) = scene_file.cameras[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&c.name)) {
            let what = format!("two cameras are called '{}' (the other is on line {})", c.name, first.line);
            found.push((c.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
        let has = |k: &str| c.properties.iter().any(|p| p.value.keyword() == k);
        let Some(mode) = c.properties.iter().find_map(|p| match p.value {
            CameraProp::Mode(m) => Some(m),
            _ => None,
        }) else {
            let what = format!("camera '{}' has no mode line", c.name);
            found.push((c.line, bad("syntax", what, "add 'mode orbit' (or first-person, fixed, top-down)"), true));
            continue;
        };
        // A fixed camera with a target and no at line rides on it (offset, turn-with) and may
        // look where it faces; with an at line it stands there and the target does nothing.
        let rides = mode == CameraMode::Fixed && has("target") && !has("at") && !has("path");
        let placed = has("at") || has("path");
        if mode == CameraMode::Fixed && !rides && (!placed || !(has("look") || has("look-at"))) {
            let what = format!("fixed camera '{}' needs an at (or path) line and a look or look-at line", c.name);
            let fix = "add 'at X Y Z' (or 'path NAME') and 'look X Y Z' (or 'look-at NAME'), or 'target NAME' to ride \
                       on an object";
            found.push((c.line, bad("syntax", what, fix), true));
        }
        if let Some(p) =
            c.properties.iter().find(|p| mode == CameraMode::Fixed && !rides && p.value.keyword() == "target")
        {
            let what = format!("a fixed camera with an at or path line doesn't use its target line ('{}')", c.name);
            let fix = "drop the target line, or the at (or path) line to ride on the target";
            found.push((p.line, bad("unused_camera_line", what, fix), false));
        }
        let film = |f: FilmValue| {
            c.properties.iter().find_map(|p| match &p.value {
                CameraProp::Film(k, Value::Numbers(v)) if *k == f => Some((p.line, v[0])),
                _ => None,
            })
        };
        // The range auto exposure keeps to, written or default, must not cross.
        let (min, max) = (film(FilmValue::ExposureMin), film(FilmValue::ExposureMax));
        let defaults = crate::render::Auto::default();
        let (lo, hi) = (min.map_or(defaults.min, |m| m.1), max.map_or(defaults.max, |m| m.1));
        if let Some((line, _)) = max.or(min).filter(|_| lo > hi) {
            let what = format!("camera '{}' has exposure-min {lo} above exposure-max {hi}", c.name);
            found.push((line, bad("out_of_range", what, "make exposure-min at most exposure-max"), true));
        }
        for p in &c.properties {
            if let CameraProp::Rig(RigValue::Path, Value::Name(name)) = &p.value {
                if let Some(problem) = path_problem(scene_file, name) {
                    found.push((p.line, problem, true));
                }
            }
            if let CameraProp::Rig(RigValue::Group, value) = &p.value {
                found.extend(group_problems(scene_file, value).into_iter().map(|b| (p.line, b, true)));
            }
            if let Some(name) = p.value.names().filter(|name| !names.knows(scene_file, name)) {
                let what = format!("{} names '{name}', but no object in this file has that name", p.value.keyword());
                found.push((p.line, bad("missing_object", what, "write the name of an object in this file"), true));
            }
            if !p.value.used_by(mode) {
                let (k, m) = (p.value.keyword(), mode.name());
                let what = format!("a {m} camera doesn't use its {k} line ('{}')", c.name);
                found.push((p.line, bad("unused_camera_line", what, format!("drop the {k} line")), false));
            }
        }
    }
    for b in &scene_file.blends {
        for name in [&b.value.from, &b.value.to].into_iter().flatten().filter(|n| !camera(n)) {
            found.push((b.line, missing(name), true));
        }
    }
    for p in scene_file.objects.iter().flat_map(|o| &o.properties) {
        if let super::Property::Trigger { action: super::Action::Camera, target } = &p.value {
            if !camera(target) {
                found.push((p.line, missing(target), true));
            }
        }
        if let super::Property::Do(command) = &p.value {
            let selves = Selves { this: true, other: false };
            let named = command_problems(scene_file, names, command, selves);
            found.extend(named.into_iter().map(|(b, error)| (p.line, b, error)));
        }
    }
    use crate::control::bind::BindAction;
    for b in &scene_file.binds {
        match &b.value.action {
            BindAction::Command(command) => {
                let selves = Selves { this: false, other: false };
                let named = command_problems(scene_file, names, command, selves);
                found.extend(named.into_iter().map(|(p, error)| (b.line, p, error)));
            }
            BindAction::Camera(name) if !camera(name) => found.push((b.line, missing(name), true)),
            BindAction::Camera(_) => {}
            // The UI files read the action itself (`check` lists its problems here); without one it does nothing.
            BindAction::Ui(words) if scene_file.ui.is_empty() => {
                let what = format!("'{}' is a UI action, but this scene has no ui line", words.join(" "));
                let fix = "add 'ui FILE.ui' above, or bind a command (set, add, play-track) or camera NAME";
                found.push((b.line, bad("unused_bind", what, fix), false));
            }
            BindAction::Ui(_) | BindAction::Move(_) | BindAction::None => {}
        }
    }
    found
}

/// What a command names that the scene doesn't have: its camera, its
/// track, the objects it names (errors; `self` and `other` only where
/// `selves` says they mean something), a layer it hides (a warning, as on
/// a camera's hide line). (problem, error).
pub(super) fn command_problems(
    scene_file: &super::SceneFile,
    names: &super::Names,
    command: &crate::control::command::Command,
    selves: Selves,
) -> Vec<(Bad, bool)> {
    use crate::control::command::{CameraValue, Command, Value};
    let mut found = Vec::new();
    let camera = command.camera().or(match command {
        Command::UseCamera(name) => Some(name.as_str()),
        _ => None,
    });
    if let Some(name) = camera.filter(|n| !scene_file.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(n))) {
        let what = format!("there is no camera called '{name}' in this file");
        let fix = "write the name of a camera line in this file, or add that camera";
        found.push((bad("missing_camera", what, fix), true));
    }
    if let Some(name) = command.track().filter(|n| !scene_file.tracks.iter().any(|t| t.name.eq_ignore_ascii_case(n))) {
        let what = format!("there is no track called '{name}' in this file");
        let fix = "write the name of a track block in this file, or add that track";
        found.push((bad("missing_track", what, fix), true));
    }
    // A camera's target or look-at is a plain name; an object command's may be self or other.
    let plain = matches!(command, Command::Set { .. } | Command::Add { .. });
    // A piece file to spawn is not an object: `expand` checks it is there.
    let piece = match command {
        Command::Spawn { template, .. } if super::parse_piece::is_piece(template) => Some(template.as_str()),
        _ => None,
    };
    for name in command.objects().into_iter().filter(|n| Some(*n) != piece) {
        if !plain && Selves::is_one(name) {
            found.extend(selves.problem(name, command).map(|b| (b, true)));
        } else if !names.knows(scene_file, name) {
            let what = format!("{command} names '{name}', but no object in this file has that name");
            found.push((bad("missing_object", what, "write the name of an object in this file"), true));
        }
    }
    if let Command::Set { prop: CameraValue::Rig(RigValue::Path), value: Value::Name(name), .. } = command {
        found.extend(path_problem(scene_file, name).map(|b| (b, true)));
    }
    if let Command::SetNoise { name, .. } | Command::AddNoise { name, .. } = command {
        if !scene_file.noises.iter().any(|n| n.name.eq_ignore_ascii_case(name)) {
            let what = format!("there is no noise called '{name}' in this file");
            let near = scene_file
                .noises
                .iter()
                .map(|n| n.name.as_str())
                .filter(|n| crate::control::object_value::edits(n, name) <= 2)
                .min_by_key(|n| crate::control::object_value::edits(n, name));
            let fix = match near {
                Some(n) => format!("did you mean {n}?"),
                None => "add a noise block above the objects: noise NAME, then a drives line".to_string(),
            };
            found.push((bad("missing_noise", what, fix), true));
        }
    }
    if let Command::Set { prop: CameraValue::Rig(RigValue::Group), value, .. } = command {
        found.extend(group_problems(scene_file, value).into_iter().map(|b| (b, true)));
    }
    if let Command::Set { prop: CameraValue::Hide, value: Value::Name(names), .. } = command {
        let layers = scene_file.layer_names();
        for n in names.split_whitespace().filter(|n| super::views::layer_bits(&layers, &[n.to_string()]) == 0) {
            let what = format!("{command} hides layer '{n}', but no object has that layer");
            found.push((bad("unknown_layer", what, "give an object 'layer NAME', or fix the name"), false));
        }
    }
    if let Command::Set { prop: CameraValue::Rig(RigValue::CollidesWith), name, value: Value::Name(words), .. } =
        command
    {
        let layers = super::views::names_inside(scene_file);
        for n in words.split_whitespace().filter(|n| super::views::unknown_layer(&layers, n, true)) {
            found.push((super::views::unknown_mask_layer(name, n, &layers), false));
        }
    }
    found
}

/// A `blend` line: how long going from one camera to another takes. No
/// names (`blend SECONDS`) is the scene's default; `*` stands for any camera.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    pub from: Option<String>,
    pub to: Option<String>,
    pub seconds: f32,
    /// How it moves over its time (`game::blend_curve`).
    pub curve: BlendCurve,
}

/// How a switch between cameras moves over its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendCurve {
    /// At once, whatever the seconds.
    Cut,
    Linear,
    /// Starts slowly (the arriving camera's `blend-exp` is the power).
    In,
    /// Ends slowly.
    Out,
    /// Starts and ends slowly.
    InOut,
    /// Smoothstep: what blends always did, and the default.
    Smooth,
}

impl BlendCurve {
    pub const ALL: [BlendCurve; 6] =
        [BlendCurve::Cut, BlendCurve::Linear, BlendCurve::In, BlendCurve::Out, BlendCurve::InOut, BlendCurve::Smooth];

    pub fn name(self) -> &'static str {
        ["cut", "linear", "in", "out", "in-out", "smooth"][self as usize]
    }

    pub fn from_name(word: &str) -> Option<BlendCurve> {
        BlendCurve::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(word))
    }
}

/// What a switch into a camera blends: see `game::blend_curve`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendSpace {
    /// Around the pivots (yaw, pitch, distance): what blends always did, and the default.
    Orbit,
    /// Along the line between the two cameras.
    Straight,
    /// Round the pivots, level: height and distance apart.
    Cylinder,
}

impl BlendSpace {
    pub const ALL: [BlendSpace; 3] = [BlendSpace::Orbit, BlendSpace::Straight, BlendSpace::Cylinder];
    /// The words, in [`BlendSpace::ALL`] order.
    pub const WORDS: [&'static str; 3] = ["orbit", "straight", "cylinder"];

    pub fn name(self) -> &'static str {
        BlendSpace::WORDS[self as usize]
    }

    pub fn from_name(word: &str) -> Option<BlendSpace> {
        BlendSpace::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(word))
    }
}

impl Blend {
    pub fn text(&self) -> String {
        let name = |n: &Option<String>| n.clone().unwrap_or_else(|| "*".into());
        let curve = match self.curve {
            BlendCurve::Smooth => String::new(),
            c => format!(" {}", c.name()),
        };
        match (&self.from, &self.to) {
            (None, None) => format!("blend {}{curve}", number_text(self.seconds)),
            _ => format!("blend {} {} {}{curve}", name(&self.from), name(&self.to), number_text(self.seconds)),
        }
    }
}

/// The words after `blend`.
pub(super) fn blend(args: &[&str]) -> Result<Blend, Bad> {
    let usage = || {
        let fix = "write it as blend SECONDS [CURVE] or blend FROM TO SECONDS [CURVE] (CURVE: cut, linear, in, out, \
                   in-out or smooth)";
        bad("syntax", "this blend line doesn't read", fix)
    };
    let seconds =
        |s: &str| number(s).and_then(|v| limit(v, (0.0..=60.0).contains(&v), "a blend", "from 0 to 60 seconds"));
    let name = |s: &str| (s != "*").then(|| s.to_string());
    let (args, curve) = match args {
        [rest @ .., c] if BlendCurve::from_name(c).is_some() => (rest, BlendCurve::from_name(c).expect("matched")),
        _ => (args, BlendCurve::Smooth),
    };
    match args {
        [s] => Ok(Blend { from: None, to: None, seconds: seconds(s)?, curve }),
        [from, to, s] => Ok(Blend { from: name(from), to: name(to), seconds: seconds(s)?, curve }),
        _ => Err(usage()),
    }
}

/// The `mouse` line: degrees the view turns per mouse count across and up
/// and down, and whether either way is swapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouse {
    pub sensitivity: f32,
    pub sensitivity_y: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

/// About 0.29 degrees a count: the 0.005 radians a pixel the window always turned by.
pub const DEFAULT_SENSITIVITY: f32 = 0.286_478_9;

impl Default for Mouse {
    fn default() -> Self {
        Mouse { sensitivity: DEFAULT_SENSITIVITY, sensitivity_y: DEFAULT_SENSITIVITY, invert_x: false, invert_y: false }
    }
}

impl Mouse {
    pub fn text(&self) -> String {
        let y = if self.sensitivity_y == self.sensitivity {
            String::new()
        } else {
            format!(" {}", number_text(self.sensitivity_y))
        };
        let x_flag = if self.invert_x { " invert-x" } else { "" };
        let y_flag = if self.invert_y { " invert-y" } else { "" };
        format!("mouse {}{y}{x_flag}{y_flag}", number_text(self.sensitivity))
    }

    /// Both ways set to `degrees` across, up and down keeping their share of it.
    pub fn with_sensitivity(self, degrees: f32) -> Mouse {
        let sensitivity_y = self.sensitivity_y * degrees / self.sensitivity;
        Mouse { sensitivity: degrees, sensitivity_y, ..self }
    }

    /// Both ways turned `scale` times as far.
    pub fn scaled(self, scale: f32) -> Mouse {
        Mouse { sensitivity: self.sensitivity * scale, sensitivity_y: self.sensitivity_y * scale, ..self }
    }
}

/// The words after `mouse`: `DEGREES [DEGREES-Y] [invert-x] [invert-y]`.
pub(super) fn mouse(args: &[&str]) -> Result<Mouse, Bad> {
    let usage = || bad("syntax", "this mouse line doesn't read", "write it as mouse X [Y] [invert-x] [invert-y]");
    let degrees = |s: &str| {
        number(s).and_then(|v| limit(v, v > 0.0 && v <= 100.0, "mouse sensitivity", "above 0 and at most 100"))
    };
    let numbers = args.iter().take_while(|w| !w.starts_with(|c: char| c.is_ascii_alphabetic())).count();
    let (sensitivity, sensitivity_y) = match args[..numbers] {
        [x] => (degrees(x)?, degrees(x)?),
        [x, y] => (degrees(x)?, degrees(y)?),
        _ => return Err(usage()),
    };
    let mut m = Mouse { sensitivity, sensitivity_y, ..Mouse::default() };
    for flag in &args[numbers..] {
        match flag.to_ascii_lowercase().as_str() {
            "invert-x" if !m.invert_x => m.invert_x = true,
            "invert-y" if !m.invert_y => m.invert_y = true,
            _ => return Err(usage()),
        }
    }
    Ok(m)
}
