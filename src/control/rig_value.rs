//! A camera's building blocks for how it moves, frames and sees (shake is a
//! `noise` block on its `rotate` or `offset`: `control::noise_command`),
//! as [`RigValue`]s inside [`CameraValue::Rig`]. This is the one list of
//! them: a camera block's lines (`smooth-turn 0.2`), `set camera` and `add
//! camera` with their blends, a track's camera keys, `expect camera`,
//! scripts' `get_camera` and `set_camera`, `check` (with "did you mean")
//! and `lumel help scene` all read it. Each is a plain property every game
//! can combine; none is one game's feature. Values are written as the files
//! write them (seconds, metres, degrees, fractions of the screen).
//!
//! # How to add a camera building block
//!
//! A field in [`Tuning`] (`scene_file/tuning.rs`, its default with its
//! reason), what the camera step does with it (`game/cameras.rs` or a file
//! beside it), then a variant here, its row in `INFO` (same order as
//! [`RigValue::ALL`]) and its arms in [`RigValue::get`] and [`RigValue::put`].
//! The default must change nothing: every scene, replay and picture stays
//! the same bits.
//!
//! [`CameraValue::Rig`]: super::command::CameraValue::Rig
//! [`Tuning`]: crate::scene_file::Tuning

use super::command::{CameraValue, Shape, Value, Wrong};
use crate::math::Vec3;
use crate::scene_file::tuning::{degrees, radians};
use crate::scene_file::{CameraMode, Rig};

/// One of a camera's building blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigValue {
    SmoothTurn,
    LagMax,
    SmoothLead,
    Screen,
    DeadZone,
    SoftZone,
    LookOffset,
    Yaw,
    Recenter,
    BlendExp,
    BlendSpace,
    FovScale,
    Path,
    PathAt,
    PathFollow,
    PathSpeed,
    Group,
    GroupWeights,
    FramingSize,
    FramingAdjust,
    DollyRange,
    FovRange,
    FovFit,
    LensShift,
    FocalLength,
    Sensor,
    Lookahead,
    LookaheadSmooth,
    Confine,
    OccludeTime,
    CollidesWith,
}

/// What a property takes and means, for `lumel help scene` and `check`.
struct Info {
    name: &'static str,
    shape: Shape,
    form: &'static str,
    meaning: &'static str,
    example: &'static str,
    /// Words people try for it (only for "did you mean").
    also: &'static [&'static str],
}

const fn n(count: usize, lo: f32, hi: f32) -> Shape {
    Shape::Numbers { count, lo, hi }
}

const INFO: [Info; RigValue::ALL.len()] = [
    Info {
        name: "smooth-turn",
        shape: n(1, 0.0, 10.0),
        form: "smooth-turn SECONDS",
        meaning: "half-life of the view turning after where it should face (rotation lag), 0 to 10 (default 0: \
                  turns at once)",
        example: "smooth-turn 0.15",
        also: &["rotation-lag", "turn-lag", "rotation-smoothing"],
    },
    Info {
        name: "lag-max",
        shape: n(1, 0.0, 1000.0),
        form: "lag-max METRES",
        meaning: "the farthest smoothing lets the camera trail its target, 0 to 1000 (default 0: no limit)",
        example: "lag-max 1.5",
        also: &["max-lag", "lag-distance"],
    },
    Info {
        name: "smooth-lead",
        shape: n(1, 0.0, 1.0),
        form: "smooth-lead 0..1",
        meaning: "how much smoothing aims ahead by the target's speed, 0 to 1 (default 0); 1 removes the steady \
                  trail of a target moving at an even speed, keeping the ease when it starts and stops",
        example: "smooth-lead 1",
        also: &["lead", "goal-velocity", "predict"],
    },
    Info {
        name: "screen",
        shape: n(2, -0.5, 0.5),
        form: "screen X Y",
        meaning: "where on the picture the view keeps its look point (plus look-offset), in picture heights from \
                  the centre, -0.5 to 0.5 each, +X right, +Y up (default 0 0: the centre)",
        example: "screen -0.15 0.05",
        also: &["screen-position", "composition", "framing", "tracked-object-offset"],
    },
    Info {
        name: "dead-zone",
        shape: n(2, 0.0, 1.0),
        form: "dead-zone W H",
        meaning: "a box around the screen point, in picture heights, 0 to 1 each, the look point moves in without \
                  the view turning (default 0 0)",
        example: "dead-zone 0.2 0.1",
        also: &["deadzone", "dead-band"],
    },
    Info {
        name: "soft-zone",
        shape: n(2, 0.0, 1.0),
        form: "soft-zone W H",
        meaning: "a box around the screen point, in picture heights, 0 to 1 each, the look point never leaves; \
                  between it and the dead zone the view turns back with the smooth-turn half-life (default 1 1)",
        example: "soft-zone 0.6 0.4",
        also: &["softzone", "hard-limits"],
    },
    Info {
        name: "look-offset",
        shape: n(3, -100.0, 100.0),
        form: "look-offset RIGHT UP BACK",
        meaning: "metres from the look point (an orbit's pivot, a fixed camera's look point) to what the view \
                  frames, along the view's right, up and back, each within 100 (default 0 0 0)",
        example: "look-offset 0 0.4 0",
        also: &["aim-offset", "target-offset"],
    },
    Info {
        name: "yaw",
        shape: n(2, -180.0, 180.0),
        form: "yaw [START] MIN MAX",
        meaning: "the lowest and highest yaw the player can turn to, degrees, -180 to 180, MIN at most MAX \
                  (default -180 180: anywhere); relative to the target's heading with turn-with on, else to the \
                  world (0 looks down -Z); START is set on going live and is where recenter turns back to; set \
                  camera takes MIN MAX",
        example: "yaw 0 -60 60",
        also: &["yaw-limits", "yaw-range", "horizontal-limits", "clamp-yaw"],
    },
    Info {
        name: "recenter",
        shape: n(2, 0.0, 60.0),
        form: "recenter WAIT HALF-LIFE",
        meaning: "once the player hasn't turned for WAIT seconds, the yaw turns back to the yaw line's START (or \
                  0), closing half the gap every HALF-LIFE seconds (0: at once), 0 to 60 each (default 0 0: off)",
        example: "recenter 1.5 0.4",
        also: &["recentre", "recentering", "auto-center", "auto-centre"],
    },
    Info {
        name: "blend-exp",
        shape: n(1, 1.0, 8.0),
        form: "blend-exp N",
        meaning: "the power of an in, out or in-out blend into this camera (blend lines), 1 to 8 (default 2); \
                  higher starts or ends more slowly",
        example: "blend-exp 3",
        also: &["blend-exponent", "ease-power"],
    },
    Info {
        name: "blend-space",
        shape: Shape::Word(&crate::scene_file::BlendSpace::WORDS),
        form: "blend-space orbit|straight|cylinder",
        meaning: "what a blend into this camera moves through: orbit swings around the pivots and keeps to their \
                  side of walls (default), straight goes along the line between the cameras, cylinder swings \
                  round level, keeping height apart from distance",
        example: "blend-space straight",
        also: &["blend-mode", "blend-path"],
    },
    Info {
        name: "fov-scale",
        shape: n(1, 0.0, 1.0),
        form: "fov-scale 0..1",
        meaning: "how much the mouse slows as this camera's fov narrows below its file's fov, 0 to 1 (default 0: \
                  not at all); 1 turns the view the same share of the picture per count at any fov (tan of half \
                  the fov over tan of half the file's)",
        example: "fov-scale 1",
        also: &["zoom-sensitivity", "aim-sensitivity", "ads-sensitivity", "fov-sensitivity"],
    },
    Info {
        name: "path",
        shape: Shape::Name { many: false },
        form: "path NAME",
        meaning: "a fixed camera rides the path block NAME (above the cameras: path NAME, then point X Y Z [ROLL] \
                  lines; a smooth curve through every point, rolled by ROLL degrees there) instead of standing at \
                  its at line, looking where its look lines say; none takes it off (default none)",
        example: "path rail",
        also: &["spline", "dolly", "track-path", "rail"],
    },
    Info {
        name: "path-at",
        shape: n(1, 0.0, 100_000.0),
        form: "path-at METRES",
        meaning: "where on its path the camera is, metres from the first point along the curve, kept within the \
                  path; set, tracks and scripts move it, and path-follow writes it back each step (default 0)",
        example: "path-at 12.5",
        also: &["path-position", "path-distance", "dolly-position"],
    },
    Info {
        name: "path-follow",
        shape: Shape::Word(&crate::scene_file::PathFollow::WORDS),
        form: "path-follow none|speed|nearest",
        meaning: "what moves the camera along its path: none, only what sets path-at (default); speed, path-speed \
                  metres a second, stopping at the ends; nearest, the place on the path closest to what it looks \
                  at (it can jump where the path curves around that point)",
        example: "path-follow nearest",
        also: &["auto-dolly", "path-mode"],
    },
    Info {
        name: "path-speed",
        shape: n(1, -1000.0, 1000.0),
        form: "path-speed METRES",
        meaning: "metres a second along the path with path-follow speed, -1000 to 1000, below 0 backwards \
                  (default 1)",
        example: "path-speed 4",
        also: &["dolly-speed"],
    },
    Info {
        name: "group",
        shape: Shape::Name { many: false },
        form: "group NAME, NAME...",
        meaning: "objects the camera frames together, names split by commas: their weighted centre stands in for \
                  its target (an orbit's pivot, a fixed camera's look point) and framing keeps them all in the \
                  picture; none ends it (default none)",
        example: "group cart, statue",
        also: &["target-group", "targets", "group-framing"],
    },
    Info {
        name: "group-weights",
        shape: n(4, 0.0, 100.0),
        form: "group-weights A B C D",
        meaning: "how much each of the group's first four members pulls its centre, 0 to 100 each; the rest weigh \
                  1 (default 1 1 1 1)",
        example: "group-weights 2 1 1 1",
        also: &["weights", "weight"],
    },
    Info {
        name: "framing-size",
        shape: n(1, 0.05, 1.0),
        form: "framing-size 0.05..1",
        meaning: "the share of the picture's height (its width with fov-fit horizontal) the group's bounding \
                  sphere fills (default 0.8)",
        example: "framing-size 0.6",
        also: &["group-size", "frame-size"],
    },
    Info {
        name: "framing-adjust",
        shape: Shape::Word(&crate::scene_file::FramingAdjust::WORDS),
        form: "framing-adjust dolly|fov|dolly-fov",
        meaning: "how it keeps the group at framing-size: dolly moves in and out along its view (default), fov \
                  narrows and widens the fov, dolly-fov moves within dolly-range and the fov makes up the rest",
        example: "framing-adjust dolly-fov",
        also: &["framing-mode", "adjustment-mode"],
    },
    Info {
        name: "dolly-range",
        shape: n(2, 0.0, 10_000.0),
        form: "dolly-range MIN MAX",
        meaning: "the nearest and farthest, metres, a group camera's dolly puts it from the group's centre, MIN at \
                  most MAX (default 1 100)",
        example: "dolly-range 4 30",
        also: &["distance-range"],
    },
    Info {
        name: "fov-range",
        shape: n(2, 1.0, 179.0),
        form: "fov-range MIN MAX",
        meaning: "the narrowest and widest fov, degrees, framing uses, 1 to 179, MIN at most MAX (default 10 90)",
        example: "fov-range 30 70",
        also: &["zoom-range"],
    },
    Info {
        name: "fov-fit",
        shape: Shape::Word(&["vertical", "horizontal"]),
        form: "fov-fit vertical|horizontal",
        meaning: "which of the picture's sides the fov (and a focal-length's sensor side) spans: vertical, its \
                  height (default); horizontal, its width, so a wider window shows less up and down instead of \
                  more to the sides",
        example: "fov-fit horizontal",
        also: &["gate-fit", "fov-axis", "sensor-fit"],
    },
    Info {
        name: "lens-shift",
        shape: n(2, -1.0, 1.0),
        form: "lens-shift X Y",
        meaning: "moves the picture's middle right and up by these shares of its width and height, -1 to 1 each, \
                  without turning the camera: verticals stay straight looking up at a tower (default 0 0)",
        example: "lens-shift 0 0.2",
        also: &["shift", "off-axis", "tilt-shift"],
    },
    Info {
        name: "focal-length",
        shape: n(1, 0.0, 10_000.0),
        form: "focal-length MM",
        meaning: "sets the fov as a real lens on the sensor would: 2 atan(sensor / (2 focal-length)), millimetres \
                  (default 0: the fov line decides)",
        example: "focal-length 35",
        also: &["focal", "lens", "mm"],
    },
    Info {
        name: "sensor",
        shape: n(2, 0.1, 1000.0),
        form: "sensor W H",
        meaning: "the sensor's width and height a focal-length is measured on, millimetres, 0.1 to 1000 each \
                  (default 36 24, full frame)",
        example: "sensor 24.9 18.7",
        also: &["sensor-size", "film-back", "gate"],
    },
    Info {
        name: "lookahead",
        shape: n(1, 0.0, 2.0),
        form: "lookahead SECONDS",
        meaning: "aims ahead of a moving target (or look point) by its velocity times SECONDS, 0 to 2 (default 0: \
                  at it)",
        example: "lookahead 0.3",
        also: &["look-ahead", "predict", "anticipation"],
    },
    Info {
        name: "lookahead-smooth",
        shape: n(1, 0.0, 5.0),
        form: "lookahead-smooth SECONDS",
        meaning: "half-life smoothing the velocity lookahead uses, 0 to 5 (default 0.3): higher steadies the aim \
                  when the target jitters or stops",
        example: "lookahead-smooth 0.5",
        also: &["lookahead-smoothing", "predict-smooth"],
    },
    Info {
        name: "confine",
        shape: Shape::Name { many: false },
        form: "confine NAME",
        meaning: "an object whose box the camera stays inside: past a side it slides along it, still facing the \
                  same way (give the object visible off and solid off); none ends it (default none)",
        example: "confine yard",
        also: &["confiner", "bounds", "bounding-box", "clamp"],
    },
    Info {
        name: "occlude-time",
        shape: n(1, 0.0, 2.0),
        form: "occlude-time SECONDS",
        meaning: "how long something must block the way to the camera before it pulls in, 0 to 2 (default 0: at \
                  once): a post or passer-by crossing quickly doesn't jolt it",
        example: "occlude-time 0.3",
        also: &["min-occlusion", "occlusion-time", "occlusion-delay"],
    },
    Info {
        name: "collides-with",
        shape: Shape::Name { many: true },
        form: "collides-with LAYER...|all|none",
        meaning: "the layers whose solid objects pull the camera in and hide its target (object layer lines; \
                  default all): leave a layer out and the camera looks through it, as through a hedge or glass",
        example: "collides-with default",
        also: &["see-through", "collision-mask", "collide-layers", "ignore-layers"],
    },
];

impl RigValue {
    pub const ALL: [RigValue; 31] = [
        RigValue::SmoothTurn,
        RigValue::LagMax,
        RigValue::SmoothLead,
        RigValue::Screen,
        RigValue::DeadZone,
        RigValue::SoftZone,
        RigValue::LookOffset,
        RigValue::Yaw,
        RigValue::Recenter,
        RigValue::BlendExp,
        RigValue::BlendSpace,
        RigValue::FovScale,
        RigValue::Path,
        RigValue::PathAt,
        RigValue::PathFollow,
        RigValue::PathSpeed,
        RigValue::Group,
        RigValue::GroupWeights,
        RigValue::FramingSize,
        RigValue::FramingAdjust,
        RigValue::DollyRange,
        RigValue::FovRange,
        RigValue::FovFit,
        RigValue::LensShift,
        RigValue::FocalLength,
        RigValue::Sensor,
        RigValue::Lookahead,
        RigValue::LookaheadSmooth,
        RigValue::Confine,
        RigValue::OccludeTime,
        RigValue::CollidesWith,
    ];

    fn info(self) -> &'static Info {
        &INFO[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<RigValue> {
        RigValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    pub const fn shape(self) -> Shape {
        INFO[self as usize].shape
    }

    /// How its line is written.
    pub fn form(self) -> &'static str {
        self.info().form
    }

    /// How its line is written, what it means and an example, for `lumel help scene`.
    pub fn help(self) -> (&'static str, &'static str, &'static str) {
        let i = self.info();
        (i.form, i.meaning, i.example)
    }

    /// Other words people use for it.
    pub fn also(self) -> &'static [&'static str] {
        self.info().also
    }

    /// Its place in [`RigValue::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether a camera of `mode` uses its line (`check` warns about the rest).
    pub fn used_by(self, mode: CameraMode) -> bool {
        use RigValue::*;
        match self {
            // First person looks from its own look point: there is nothing to place on the picture.
            Screen | DeadZone | SoftZone | LookOffset => mode != CameraMode::FirstPerson,
            // A fixed camera looks where its file says: the player doesn't turn it.
            Yaw | Recenter => mode.follows_turns(),
            // Only a fixed camera stands somewhere a path can replace.
            Path | PathAt | PathFollow | PathSpeed => mode == CameraMode::Fixed,
            // First person looks from the eyes: nothing to frame.
            Group | GroupWeights | FramingSize | FramingAdjust | DollyRange | FovRange => {
                mode != CameraMode::FirstPerson
            }
            // First person is at the eyes: no target to aim ahead of, no line to the camera to block.
            Lookahead | LookaheadSmooth | OccludeTime | CollidesWith => mode != CameraMode::FirstPerson,
            _ => true,
        }
    }

    /// Reads its camera line's words (a scene file's line).
    pub fn read_line(self, words: &[&str]) -> Result<Value, Wrong> {
        // `yaw START MIN MAX`: START rides along as numbers 3 and 4 (4 is 1: there is one).
        let (start, rest) = match (self, words) {
            (RigValue::Yaw, [start, rest @ ..]) if rest.len() == 2 => (Some(*start), rest),
            _ => (None, words),
        };
        let Value::Numbers(mut v) = CameraValue::Rig(self).read(rest)? else {
            return CameraValue::Rig(self).read(rest);
        };
        if self == RigValue::Yaw {
            let out = |what: &str, fix: &str| Err(("out_of_range", what.to_string(), fix.to_string()));
            if v[0] > v[1] {
                return out("the lowest yaw is above the highest", "write MIN before MAX");
            }
            if let Some(start) = start {
                let Ok(s) = start.parse::<f32>() else {
                    return Err(("syntax", "this yaw line doesn't read".into(), format!("write {}", self.form())));
                };
                if !(v[0]..=v[1]).contains(&s) {
                    return out("the start yaw is outside MIN to MAX", "start between them");
                }
                (v[2], v[3]) = (s, 1.0);
            }
        }
        Ok(Value::Numbers(v))
    }

    /// Its camera line's words after the keyword, as a saved scene writes them.
    pub fn text(self, value: &Value) -> String {
        match (self, value) {
            (RigValue::Yaw, Value::Numbers(v)) if v[3] == 1.0 => format!("{} {} {}", v[2], v[0], v[1]),
            _ => CameraValue::Rig(self).text(value),
        }
    }

    /// Its value on `rig`, in file units.
    pub fn get(self, rig: &Rig) -> Value {
        let t = &rig.tune;
        let num = |v: f32| Value::numbers(&[v]);
        let v3 = |v: Vec3| Value::numbers(&[v.x, v.y, v.z]);
        use RigValue::*;
        match self {
            SmoothTurn => num(t.smooth_turn),
            LagMax => num(t.lag_max),
            SmoothLead => num(t.lead),
            Screen => Value::numbers(&t.screen),
            DeadZone => Value::numbers(&t.dead_zone),
            SoftZone => Value::numbers(&t.soft_zone),
            LookOffset => v3(t.look_offset),
            Yaw => Value::numbers(&[degrees(t.yaw[0]), degrees(t.yaw[1])]),
            Recenter => Value::numbers(&t.recenter),
            BlendExp => num(t.blend_exp),
            BlendSpace => Value::Name(t.blend_space.name().into()),
            FovScale => num(t.fov_scale),
            Path => Value::Name(t.path.clone().unwrap_or_else(|| "none".into())),
            PathAt => num(t.path_at),
            PathFollow => Value::Name(t.path_follow.name().into()),
            PathSpeed => num(t.path_speed),
            Group => Value::Name(t.group.clone().unwrap_or_else(|| "none".into())),
            GroupWeights => Value::numbers(&t.group_weights),
            FramingSize => num(t.framing_size),
            FramingAdjust => Value::Name(t.framing_adjust.name().into()),
            DollyRange => Value::numbers(&t.dolly_range),
            FovRange => Value::numbers(&t.fov_range.map(degrees)),
            FovFit => Value::Name((if t.fit_width { "horizontal" } else { "vertical" }).into()),
            LensShift => Value::numbers(&t.lens_shift),
            FocalLength => num(t.focal_length),
            Sensor => Value::numbers(&t.sensor),
            Lookahead => num(t.lookahead),
            LookaheadSmooth => num(t.lookahead_smooth),
            Confine => Value::Name(t.confine.clone().unwrap_or_else(|| "none".into())),
            OccludeTime => num(t.occlude_time),
            CollidesWith => Value::Name(t.collides_with.join(" ")),
        }
    }

    /// Puts `value` (already checked against its range) on `rig`; values of
    /// the wrong kind change nothing.
    pub fn put(self, rig: &mut Rig, value: &Value) {
        let t = &mut rig.tune;
        use RigValue::*;
        match (self, value) {
            (BlendSpace, Value::Name(word)) => {
                t.blend_space = crate::scene_file::BlendSpace::from_name(word).unwrap_or(t.blend_space);
            }
            (Path, Value::Name(word)) => t.path = (!word.eq_ignore_ascii_case("none")).then(|| word.clone()),
            (PathFollow, Value::Name(word)) => {
                t.path_follow = crate::scene_file::PathFollow::from_name(word).unwrap_or(t.path_follow);
            }
            (Group, Value::Name(word)) => t.group = (!word.eq_ignore_ascii_case("none")).then(|| word.clone()),
            (FramingAdjust, Value::Name(word)) => {
                t.framing_adjust = crate::scene_file::FramingAdjust::from_name(word).unwrap_or(t.framing_adjust);
            }
            (FovFit, Value::Name(word)) => t.fit_width = word.eq_ignore_ascii_case("horizontal"),
            (Confine, Value::Name(word)) => t.confine = (!word.eq_ignore_ascii_case("none")).then(|| word.clone()),
            (CollidesWith, Value::Name(words)) => {
                t.collides_with = words.split_whitespace().map(String::from).collect()
            }
            _ => {}
        }
        if let Value::Numbers(v) = value {
            let (two, three) = ([v[0], v[1]], Vec3::new(v[0], v[1], v[2]));
            match self {
                SmoothTurn => t.smooth_turn = v[0],
                LagMax => t.lag_max = v[0],
                SmoothLead => t.lead = v[0],
                Screen => t.screen = two,
                DeadZone => t.dead_zone = two,
                SoftZone => t.soft_zone = two,
                LookOffset => t.look_offset = three,
                // A MIN above MAX stays out (as near and far do); a line's START comes as numbers 3 and 4.
                Yaw if v[0] <= v[1] => {
                    t.yaw = [radians(v[0]), radians(v[1])];
                    if v[3] == 1.0 {
                        t.yaw_start = Some(radians(v[2]));
                    }
                }
                Yaw => {}
                Recenter => t.recenter = two,
                BlendExp => t.blend_exp = v[0],
                BlendSpace => {}
                FovScale => t.fov_scale = v[0],
                PathAt => t.path_at = v[0],
                PathSpeed => t.path_speed = v[0],
                Path | PathFollow | Group | FramingAdjust => {}
                GroupWeights => t.group_weights = [v[0], v[1], v[2], v[3]],
                FramingSize => t.framing_size = v[0],
                // A MIN above MAX stays out, as the yaw's does.
                DollyRange if v[0] <= v[1] => t.dolly_range = two,
                FovRange if v[0] <= v[1] => t.fov_range = [radians(v[0]), radians(v[1])],
                DollyRange | FovRange => {}
                FovFit => {}
                LensShift => t.lens_shift = two,
                FocalLength => t.focal_length = v[0],
                Sensor => t.sensor = two,
                Lookahead => t.lookahead = v[0],
                LookaheadSmooth => t.lookahead_smooth = v[0],
                OccludeTime => t.occlude_time = v[0],
                Confine | CollidesWith => {}
            }
        }
        // A focal length sets the fov from the sensor's side the fov spans.
        if matches!(self, FocalLength | Sensor | FovFit) && rig.tune.focal_length > 0.0 {
            let t = &rig.tune;
            let side = if t.fit_width { t.sensor[0] } else { t.sensor[1] };
            rig.fov = (2.0 * (side as f64 / (2.0 * t.focal_length as f64)).atan()) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::command::CameraValue;

    #[test]
    fn a_focal_length_sets_the_fov_from_the_sensor_side_it_spans() {
        let setup = crate::scene_file::parse("lumel scene 1\ncamera c\n  mode orbit\n  focal-length 35\n")
            .0
            .camera_setup()
            .unwrap();
        let mut rig = setup.rigs[0].clone();
        assert!((rig.fov.to_degrees() - 2.0 * (12f32 / 35.0).atan().to_degrees()).abs() < 1e-4, "24 mm high");
        RigValue::FovFit.put(&mut rig, &Value::Name("horizontal".into()));
        assert!((rig.fov.to_degrees() - 2.0 * (18f32 / 35.0).atan().to_degrees()).abs() < 1e-4, "36 mm wide");
        RigValue::Sensor.put(&mut rig, &Value::numbers(&[24.0, 16.0]));
        assert!((rig.fov.to_degrees() - 2.0 * (12f32 / 35.0).atan().to_degrees()).abs() < 1e-4, "a smaller sensor");
        let camera = rig.lens(crate::camera::Camera::new(crate::math::Vec3::ZERO));
        assert!(camera.fit_width && camera.shift == [0.0; 2]);
    }

    #[test]
    fn every_property_reads_back_what_it_puts_and_defaults_change_nothing() {
        let setup = crate::scene_file::parse("lumel scene 1\ncamera c\n  mode orbit\n").0.camera_setup().unwrap();
        let plain = setup.rigs[0].clone();
        for (i, p) in RigValue::ALL.into_iter().enumerate() {
            assert_eq!(p.index(), i, "ALL and INFO in the same order");
            assert_eq!(RigValue::from_name(&p.name().to_uppercase()), Some(p));
            assert!(p.form().starts_with(p.name()), "{}", p.form());
            assert_eq!(CameraValue::from_name(p.name()), Some(CameraValue::Rig(p)), "a camera property");
            let mut rig = plain.clone();
            let value = match p.shape() {
                Shape::Numbers { count, lo, hi } => {
                    Value::numbers(&(0..count).map(|k| lo + (hi - lo) * (0.25 + 0.1 * k as f32)).collect::<Vec<_>>())
                }
                Shape::Word(words) => Value::Name(words[1].into()),
                Shape::Switch => Value::Switch(true),
                Shape::Name { .. } => Value::Name("thing".into()),
            };
            p.put(&mut rig, &value);
            assert_eq!(p.get(&rig), value, "{}", p.name());
            assert_ne!(rig, plain, "{} changes the rig", p.name());
            // The default reads back as itself and puts back to the same rig.
            let mut again = plain.clone();
            p.put(&mut again, &p.get(&plain));
            assert_eq!(again, plain, "{}", p.name());
        }
    }
}
