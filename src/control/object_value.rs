//! Object properties a command can read or change, beside the cameras'
//! [`CameraValue`](super::command::CameraValue) and in the same shape: a
//! name, the values it takes (each number's range), how a line writes it,
//! and what it means. This is the one list of object properties: `set
//! object` and `add object` commands and their blends, the game's API and
//! its table of how each is read and changed (`game::props`), `inspect`,
//! `expect object` in play scripts, `check` ("did you mean") and `lumel help
//! scene` all read it. Names are the scene file's own words (`at`, `turn`,
//! `size`...), and values are written as there (angles in degrees, colors 0
//! to 1, switches on/off).
//!
//! # How to add a property
//!
//! 1. A variant here, its row in `INFO` (same order as [`ObjectValue::ALL`]).
//! 2. Its row in `game::prop_table` (how it is read and set, and what else
//!    changes with it); a missing row stops the game from compiling.
//! 3. `every_field_is_a_property_or_says_why_not` (`game/rule_tests.rs`)
//!    names every field of an object; list the new field there.

use super::command::{Numbers, Shape, Value, Wrong};

/// An object property commands can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectValue {
    Name,
    At,
    Turn,
    Size,
    Color,
    Shadow,
    Opacity,
    ShadowOpacity,
    Order,
    Visible,
    Solid,
    Spin,
    Collectible,
    Kill,
    Parent,
    Velocity,
    Mass,
    Bounce,
    Friction,
    Asleep,
    Tags,
    Light,
    Shine,
    LightColor,
    Brightness,
    Range,
    Aim,
    Cone,
    LightShadows,
    Volumetric,
    LightShape,
    LightSize,
    LightTwoSided,
    LightRoll,
    Walk,
    Grounded,
    Ground,
    Blocked,
    // The finish properties (`is_material`): their rows are in `material_value.rs`.
    Metallic,
    Roughness,
    Reflectance,
    Emissive,
    EmissiveBrightness,
    NormalScale,
    OcclusionStrength,
    Cutout,
    // The particle properties, last (`is_particle`): their rows are in `particle_value.rs`.
    Particles,
    ParticleRate,
    ParticleBurst,
    ParticleLife,
    ParticleSpeed,
    ParticleDirection,
    ParticleSpread,
    ParticleGravity,
    ParticleDrag,
    ParticleSize,
    ParticleColor,
    ParticleColorEnd,
    ParticleBrightness,
    ParticleLit,
    ParticleOpacity,
    ParticleBlend,
    ParticleArea,
    ParticleAreaShape,
    ParticleSpace,
    ParticleMax,
    ParticleSeed,
    ParticleStretch,
    ParticleSoft,
    ParticleCount,
    // The layer and contact properties, last: their rows are in `collide_value.rs`.
    Layers,
    CollidesWith,
    TouchedBy,
    TouchReach,
    MaxSpeed,
    PushOutSpeed,
}

mod collide_value;
mod material_value;
mod particle_value;
pub use collide_value::{script_name as collide_script_name, takes_layers, COLLIDE_PROPERTIES};
pub use material_value::{script_name as material_script_name, MATERIAL_PROPERTIES};
pub use particle_value::{script_name as particle_script_name, PARTICLE_PROPERTIES, PARTICLE_WORDS};

/// The words `light` takes.
pub const LIGHT_KINDS: &[&str] = &["point", "spot", "none"];
/// The words `light-shape` takes.
pub const LIGHT_SHAPES: &[&str] = &["sphere", "disk", "rect", "tube"];

/// What a property takes and means.
struct Info {
    name: &'static str,
    /// Each number's range (`lo`, `hi`); one entry covers all; none for a name or a switch.
    ranges: &'static [(f32, f32)],
    count: usize,
    /// Numbers must be above `lo`, not equal to it (sizes).
    above: bool,
    settable: bool,
    form: &'static str,
    meaning: &'static str,
    /// Words people try for it (only for "did you mean").
    also: &'static [&'static str],
}

const FAR: f32 = 100_000.0;
const SWITCH: &[(f32, f32)] = &[];

#[allow(clippy::too_many_arguments)]
const fn info(
    name: &'static str,
    count: usize,
    ranges: &'static [(f32, f32)],
    settable: bool,
    form: &'static str,
    meaning: &'static str,
    also: &'static [&'static str],
) -> Info {
    Info { name, ranges, count, above: false, settable, form, meaning, also }
}

const INFO: [Info; 38] = [
    info("name", 0, SWITCH, false, "name", "its name (read-only; copies are \"TEMPLATE #N\")", &["called"]),
    info(
        "at",
        3,
        &[(-FAR, FAR)],
        true,
        "at X Y Z",
        "where its centre is now (a mover's slide moves with it)",
        &["position", "pos", "place", "location", "move"],
    ),
    info(
        "turn",
        3,
        &[(-1.0e6, 1.0e6)],
        true,
        "turn X Y Z",
        "rotation now in degrees about X, Y and Z (a spin goes on from it)",
        &["rotation", "rotate", "angle", "angles", "orientation"],
    ),
    Info {
        above: true,
        ..info(
            "size",
            3,
            &[(0.0, 10_000.0)],
            true,
            "size X Y Z",
            "scale along X, Y and Z (a box is 1 m a side)",
            &["scale", "scaling", "dimensions"],
        )
    },
    info(
        "color",
        3,
        &[(0.0, 1.0)],
        true,
        "color R G B",
        "base color, each 0 to 1 (a checker's first color; multiplies a texture)",
        &["colour", "tint", "rgb"],
    ),
    info("shadow", 0, SWITCH, true, "shadow on|off", "whether it casts a shadow", &["shadows", "casts-shadow"]),
    info(
        "opacity",
        1,
        &[(0.0, 1.0)],
        true,
        "opacity AMOUNT",
        "how much it covers what is behind it, 0 to 1 (default 1); below 1 it is drawn see-through, over \
         what is behind it",
        &["alpha", "transparency", "translucency", "opaque", "fade"],
    ),
    info(
        "shadow-opacity",
        1,
        &[(0.0, 1.0)],
        true,
        "shadow-opacity AMOUNT",
        "how dark its shadow is, 0 (none) to 1 (default: its opacity, following it until set)",
        &["shadowopacity", "shadow-alpha", "shadow-strength", "shadow-darkness"],
    ),
    info(
        "order",
        1,
        &[(-1000.0, 1000.0)],
        true,
        "order N",
        "where it draws among see-through objects, -1000 to 1000: lower first, so higher shows in front; \
         the camera distance only breaks ties (default 0)",
        &["draw-order", "sort", "sorting", "priority"],
    ),
    info(
        "visible",
        0,
        SWITCH,
        true,
        "visible on|off",
        "whether it is drawn (a hidden object is still solid and touched)",
        &["hidden", "show", "hide", "shown", "draw"],
    ),
    info(
        "solid",
        0,
        SWITCH,
        true,
        "solid on|off",
        "whether it blocks the walking player, walkers and physics bodies whose layers meet its collides-with \
         (on: as its scene-file shape, or its turned box)",
        &["collide", "collides", "collision"],
    ),
    info(
        "spin",
        3,
        &[(-100.0, 100.0)],
        true,
        "spin X Y Z",
        "radians a second about each axis (its turn now stays where it is)",
        &["spinning", "angular", "rotate-speed"],
    ),
    info(
        "collectible",
        0,
        SWITCH,
        true,
        "collectible on|off",
        "touching it scores 1 and removes it",
        &["collect", "pickup", "coin"],
    ),
    info(
        "kill",
        0,
        SWITCH,
        true,
        "kill on|off",
        "touching it sends the player back to the start",
        &["deadly", "hurt", "lava"],
    ),
    info(
        "parent",
        0,
        SWITCH,
        false,
        "parent",
        "the object it is attached to, or none (read-only: attach and detach change it)",
        &["attached", "attached-to", "owner"],
    ),
    info(
        "velocity",
        3,
        &[(-1000.0, 1000.0)],
        true,
        "velocity X Y Z",
        "a physics body's speed in metres a second along X, Y and Z (setting it wakes the body)",
        &["speed", "vel", "motion"],
    ),
    Info {
        above: true,
        ..info(
            "mass",
            1,
            &[(0.0, 1_000_000.0)],
            true,
            "mass KG",
            "a physics body's weight in kilograms",
            &["weight", "kg", "density"],
        )
    },
    info(
        "bounce",
        1,
        &[(0.0, 1.0)],
        true,
        "bounce AMOUNT",
        "0 to 1: how much of an impact's speed comes back (bodies, and what they land on)",
        &["restitution", "bouncy", "elasticity"],
    ),
    info(
        "friction",
        1,
        &[(0.0, 2.0)],
        true,
        "friction AMOUNT",
        "0 to 2: how hard it is to slide along (bodies, and what they slide on)",
        &["grip", "drag"],
    ),
    info(
        "asleep",
        0,
        SWITCH,
        false,
        "asleep",
        "on while a physics body rests and the step skips it (read-only: anything that moves it wakes it)",
        &["sleeping", "awake", "resting"],
    ),
    info(
        "tags",
        0,
        SWITCH,
        true,
        "tags NAME...|none",
        "its tags, sorted, or none (setting it replaces them all; tag lines and the tag built-ins add one)",
        &["tag", "group", "groups", "labels"],
    ),
    info(
        "light",
        0,
        SWITCH,
        true,
        "light point|spot|none",
        "the light it gives: a point light shines all round, a spot along its aim; it moves, turns and is \
         copied with the object (with or without a shape)",
        &["lamp", "lights", "light-kind"],
    ),
    info(
        "shine",
        0,
        SWITCH,
        true,
        "shine on|off",
        "whether its light shines now (default on)",
        &["lit", "enabled", "light-on", "switched"],
    ),
    info(
        "light-color",
        3,
        &[(0.0, 1.0)],
        true,
        "light-color R G B",
        "its light's color, each 0 to 1 (default 1 1 1)",
        &["lightcolor", "light-colour", "tint-light"],
    ),
    info(
        "brightness",
        1,
        &[(0.0, 1_000_000.0)],
        true,
        "brightness CANDELA",
        "its light 1 m away, 0 to 1000000 (default 10); it falls off with the distance squared",
        &["intensity", "power", "strength", "candela"],
    ),
    info(
        "range",
        1,
        &[(0.0, 10_000.0)],
        true,
        "range METRES",
        "how far its light reaches, 0 to 10000; it fades smoothly to nothing there (default 10)",
        &["radius", "reach", "distance", "falloff"],
    ),
    info(
        "aim",
        3,
        &[(-FAR, FAR)],
        true,
        "aim X Y Z",
        "where a spot shines, in the object's own turn (default 0 -1 0: down)",
        &["direction", "dir", "pointing", "target"],
    ),
    info(
        "cone",
        2,
        &[(0.0, 90.0)],
        true,
        "cone INNER OUTER",
        "a spot's full-strength cone and its edge, degrees from its aim, each 0 to 90 (default 30 45)",
        &["angle", "spread", "beam", "spot-angle"],
    ),
    info(
        "light-shadows",
        0,
        SWITCH,
        true,
        "light-shadows on|off",
        "whether a spot's light is blocked by objects in its way (at most 8 spots; cone at most 89; default off)",
        &["light-shadow", "spot-shadows", "casts-light-shadows"],
    ),
    info(
        "volumetric",
        1,
        &[(0.0, 100.0)],
        true,
        "volumetric N",
        "how strongly its light shows in the fog (where the scene's fog-light is above 0): beams and glow in the \
         air, with its shadows, 0 to 100; 0 none (default 1)",
        &["light-volumetric", "volume-light", "fog-strength"],
    ),
    info(
        "light-shape",
        0,
        SWITCH,
        true,
        "light-shape sphere|disk|rect|tube",
        "the shape a light with a size gives light from: a sphere (a ball), a disk or a rect (a panel, shining \
         along its aim; light-two-sided on lets it shine both ways), or a tube (a strip along its sideways \
         direction); soft, shaped highlights and shadows that soften with its size (default sphere)",
        &["area-shape", "lamp-shape", "emitter-shape"],
    ),
    info(
        "light-size",
        2,
        &[(0.0, 1000.0)],
        true,
        "light-size A B",
        "its shape's size in metres: a sphere or disk takes its radius from A, a rect its width A and height B, \
         a tube its length A and radius B; 0 0 (default) is a point light, exactly as before",
        &["area-size", "lamp-size", "emitter-size", "softness"],
    ),
    info(
        "light-two-sided",
        0,
        SWITCH,
        true,
        "light-two-sided on|off",
        "a disk or rect shines out of both faces, not only along its aim (default off)",
        &["two-sided", "both-sides", "double-sided-light"],
    ),
    info(
        "light-roll",
        1,
        &[(-360.0, 360.0)],
        true,
        "light-roll DEGREES",
        "turns a rect or tube round its aim, degrees (0: its width runs level; default 0)",
        &["area-roll", "lamp-roll"],
    ),
    info(
        "walk",
        3,
        &[(-1000.0, 1000.0)],
        true,
        "walk X Y Z",
        "a walker's wanted velocity in metres a second along X and Z (Y is not used); it moves at exactly this \
         each step, sliding along what it meets (default 0 0 0)",
        &["wanted", "walk-velocity", "steer", "walking"],
    ),
    info(
        "grounded",
        0,
        SWITCH,
        false,
        "grounded",
        "on while a walker stands on something",
        &["on-ground", "onground", "standing", "landed"],
    ),
    info(
        "ground",
        0,
        SWITCH,
        false,
        "ground",
        "the object a walker stands on, or none",
        &["standing-on", "floor", "below"],
    ),
    info(
        "blocked",
        0,
        SWITCH,
        false,
        "blocked",
        "on when a walker moved less than half as far as its walk wanted in the last step",
        &["stuck", "stopped", "hit-wall"],
    ),
];

impl ObjectValue {
    pub const ALL: [ObjectValue; 76] = [
        ObjectValue::Name,
        ObjectValue::At,
        ObjectValue::Turn,
        ObjectValue::Size,
        ObjectValue::Color,
        ObjectValue::Shadow,
        ObjectValue::Opacity,
        ObjectValue::ShadowOpacity,
        ObjectValue::Order,
        ObjectValue::Visible,
        ObjectValue::Solid,
        ObjectValue::Spin,
        ObjectValue::Collectible,
        ObjectValue::Kill,
        ObjectValue::Parent,
        ObjectValue::Velocity,
        ObjectValue::Mass,
        ObjectValue::Bounce,
        ObjectValue::Friction,
        ObjectValue::Asleep,
        ObjectValue::Tags,
        ObjectValue::Light,
        ObjectValue::Shine,
        ObjectValue::LightColor,
        ObjectValue::Brightness,
        ObjectValue::Range,
        ObjectValue::Aim,
        ObjectValue::Cone,
        ObjectValue::LightShadows,
        ObjectValue::Volumetric,
        ObjectValue::LightShape,
        ObjectValue::LightSize,
        ObjectValue::LightTwoSided,
        ObjectValue::LightRoll,
        ObjectValue::Walk,
        ObjectValue::Grounded,
        ObjectValue::Ground,
        ObjectValue::Blocked,
        ObjectValue::Metallic,
        ObjectValue::Roughness,
        ObjectValue::Reflectance,
        ObjectValue::Emissive,
        ObjectValue::EmissiveBrightness,
        ObjectValue::NormalScale,
        ObjectValue::OcclusionStrength,
        ObjectValue::Cutout,
        ObjectValue::Particles,
        ObjectValue::ParticleRate,
        ObjectValue::ParticleBurst,
        ObjectValue::ParticleLife,
        ObjectValue::ParticleSpeed,
        ObjectValue::ParticleDirection,
        ObjectValue::ParticleSpread,
        ObjectValue::ParticleGravity,
        ObjectValue::ParticleDrag,
        ObjectValue::ParticleSize,
        ObjectValue::ParticleColor,
        ObjectValue::ParticleColorEnd,
        ObjectValue::ParticleBrightness,
        ObjectValue::ParticleLit,
        ObjectValue::ParticleOpacity,
        ObjectValue::ParticleBlend,
        ObjectValue::ParticleArea,
        ObjectValue::ParticleAreaShape,
        ObjectValue::ParticleSpace,
        ObjectValue::ParticleMax,
        ObjectValue::ParticleSeed,
        ObjectValue::ParticleStretch,
        ObjectValue::ParticleSoft,
        ObjectValue::ParticleCount,
        ObjectValue::Layers,
        ObjectValue::CollidesWith,
        ObjectValue::TouchedBy,
        ObjectValue::TouchReach,
        ObjectValue::MaxSpeed,
        ObjectValue::PushOutSpeed,
    ];

    fn info(self) -> &'static Info {
        let tables: [&'static [Info]; 4] = [&INFO, &material_value::INFO, &particle_value::INFO, &collide_value::INFO];
        let mut i = self as usize;
        for table in tables {
            match table.get(i) {
                Some(info) => return info,
                None => i -= table.len(),
            }
        }
        unreachable!("every property has a row")
    }

    /// One of the particle properties (`particles` and `particle-...`).
    pub fn is_particle(self) -> bool {
        (ObjectValue::Particles..=ObjectValue::ParticleCount).contains(&self)
    }

    /// One of the layer and contact properties (`layers` to `push-out-speed`).
    pub fn is_collide(self) -> bool {
        self >= ObjectValue::Layers
    }

    /// One of the finish properties (`metallic` to `cutout`).
    pub fn is_material(self) -> bool {
        (ObjectValue::Metallic..=ObjectValue::Cutout).contains(&self)
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<ObjectValue> {
        ObjectValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// The values it takes (the widest range of its numbers; [`ObjectValue::check`] has each one's).
    pub fn shape(self) -> Shape {
        let i = self.info();
        match (i.count, self) {
            (0, ObjectValue::Light) => Shape::Word(LIGHT_KINDS),
            (0, ObjectValue::LightShape) => Shape::Word(LIGHT_SHAPES),
            (0, p) if particle_value::words(p).is_some() => Shape::Word(particle_value::words(p).unwrap_or(&[])),
            (0, ObjectValue::Name | ObjectValue::Parent | ObjectValue::Ground) => Shape::Name { many: false },
            (0, p) if p == ObjectValue::Tags || takes_layers(p) => Shape::Name { many: true },
            (0, _) => Shape::Switch,
            (count, _) => {
                let lo = i.ranges.iter().map(|r| r.0).fold(f32::INFINITY, f32::min);
                let hi = i.ranges.iter().map(|r| r.1).fold(f32::NEG_INFINITY, f32::max);
                Shape::Numbers { count, lo, hi }
            }
        }
    }

    /// How many numbers it holds (0 for a name or a switch).
    pub fn count(self) -> usize {
        self.info().count
    }

    /// Whether commands can change it (`name` and `parent` are read-only).
    pub fn settable(self) -> bool {
        self.info().settable
    }

    /// Whether it can blend over time (numbers can; switches and names switch at once).
    pub fn blends(self) -> bool {
        self.count() > 0
    }

    /// How a line writes it, for help and errors ("at X Y Z").
    pub fn form(self) -> &'static str {
        self.info().form
    }

    /// What it means, for `lumel help scene`.
    pub fn meaning(self) -> &'static str {
        self.info().meaning
    }

    /// The range of number `i`: (lo, hi, above lo only).
    pub fn range(self, i: usize) -> (f32, f32, bool) {
        let i_ = self.info();
        let (lo, hi) = i_.ranges[i.min(i_.ranges.len() - 1)];
        (lo, hi, i_.above)
    }

    /// `None` if `value` is of its kind and in its range, else what is wrong.
    pub fn check(self, value: &Value) -> Option<String> {
        let fits = match (self.shape(), value) {
            (Shape::Word(words), Value::Name(w)) => words.contains(&w.as_str()),
            (shape, value) => matches!(
                (shape, value),
                (Shape::Numbers { .. }, Value::Numbers(_))
                    | (Shape::Switch, Value::Switch(_))
                    | (Shape::Name { .. }, Value::Name(_))
            ),
        };
        if !fits {
            return Some(format!("{} takes {}", self.name(), self.form()));
        }
        let Value::Numbers(n) = value else { return None };
        for (i, v) in n[..self.count()].iter().enumerate() {
            let (lo, hi, above) = self.range(i);
            let inside = *v <= hi && if above { *v > lo } else { *v >= lo };
            if !v.is_finite() || !inside {
                let from = if above { "above" } else { "from" };
                return Some(format!("{} {v} is out of range (use a value {from} {lo} to {hi})", self.name()));
            }
        }
        None
    }

    /// Reads its value from exactly its words, each number checked against its range.
    pub fn read(self, words: &[&str]) -> Result<Value, Wrong> {
        self.read_checked(words, true)
    }

    /// Reads its value; numbers checked against their ranges only if `ranged`
    /// (an amount to add may be anything; the sum is kept in range).
    pub fn read_checked(self, words: &[&str], ranged: bool) -> Result<Value, Wrong> {
        let usage = || ("syntax", format!("{} needs other values", self.name()), format!("write {}", self.form()));
        let value = match self.shape() {
            Shape::Numbers { count, .. } => {
                if words.len() != count {
                    return Err(usage());
                }
                let mut v: Numbers = [0.0; 4];
                for (slot, w) in v.iter_mut().zip(words) {
                    *slot = w.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(usage)?;
                }
                Value::Numbers(v)
            }
            Shape::Word(choices) if words.len() == 1 => {
                let word = words[0].to_ascii_lowercase();
                if !choices.contains(&word.as_str()) {
                    return Err(usage());
                }
                Value::Name(word)
            }
            Shape::Switch if words.len() == 1 && words[0].eq_ignore_ascii_case("on") => Value::Switch(true),
            Shape::Switch if words.len() == 1 && words[0].eq_ignore_ascii_case("off") => Value::Switch(false),
            // Tags as one sorted, lowercase text, so any order of the same tags reads the same.
            Shape::Name { many: true } if !words.is_empty() => {
                let mut tags: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
                tags.sort_unstable();
                tags.dedup();
                if tags.len() > 1 {
                    tags.retain(|t| t != "none");
                }
                Value::Name(tags.join(" "))
            }
            Shape::Name { .. } if !words.is_empty() => Value::Name(words.join(" ")),
            _ => return Err(usage()),
        };
        match self.check(&value).filter(|_| ranged) {
            Some(what) => Err(("out_of_range", what, format!("write {}", self.form()))),
            None => Ok(value),
        }
    }

    /// The text of its value, as commands write it (reads back to the same bits).
    pub fn text(self, value: &Value) -> String {
        match value {
            Value::Numbers(v) => v[..self.count()].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" "),
            Value::Name(name) => name.clone(),
            Value::Switch(on) => (if *on { "on" } else { "off" }).into(),
        }
    }

    /// The property most like `word`: one it is also called, or one a typo or
    /// two away; `None` if nothing is close.
    pub fn closest(word: &str) -> Option<ObjectValue> {
        let word = word.to_ascii_lowercase();
        let words = ObjectValue::ALL
            .into_iter()
            .flat_map(|p| [p.name()].into_iter().chain(p.info().also.iter().copied()).map(move |w| (p, w)));
        let (best, cost) = words.map(|(p, w)| (p, edits(&word, w))).min_by_key(|(_, c)| *c)?;
        (cost <= 2.min(word.len().saturating_sub(1))).then_some(best)
    }

    /// The fix for an unknown property `word`: "did you mean X?" and every name.
    pub fn did_you_mean(word: &str) -> String {
        if word.eq_ignore_ascii_case("see-through") || word.eq_ignore_ascii_case("see_through") {
            return "see-through is gone: give the object a layer (layers NAME) and the cameras that should look \
                    through it a collides-with listing every layer but NAME (set camera C collides-with default, \
                    when the rest are in default)"
                .into();
        }
        let names = ObjectValue::ALL.map(|p| p.name()).join(", ");
        match ObjectValue::closest(word) {
            Some(p) => format!("did you mean {}? (properties: {names})", p.name()),
            None => format!("use one of: {names}"),
        }
    }
}

/// How many single-letter changes turn `a` into `b` (Levenshtein).
pub(crate) fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (last + usize::from(ca != *cb)).min(row[j] + 1).min(here + 1);
            last = here;
        }
    }
    row[b.len()]
}

/// How a blend over time moves from its start to its end (`set object ... SECONDS EASE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    /// The same speed all the way.
    Linear,
    /// Starts slowly (quadratic).
    In,
    /// Ends slowly (quadratic).
    Out,
    /// Starts and ends gently (smoothstep).
    InOut,
}

impl Ease {
    pub const ALL: [Ease; 4] = [Ease::Linear, Ease::In, Ease::Out, Ease::InOut];

    pub fn name(self) -> &'static str {
        ["linear", "in", "out", "in-out"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Ease> {
        Ease::ALL.into_iter().find(|e| e.name().eq_ignore_ascii_case(name))
    }

    /// How far along at `u` of the time (0 to 1; 0 and 1 map to themselves exactly).
    pub fn apply(self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Ease::Linear => u,
            Ease::InOut => u * u * (3.0 - 2.0 * u),
            Ease::In => u * u,
            Ease::Out => 1.0 - (1.0 - u) * (1.0 - u),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_property_reads_its_text_back_and_checks_its_range() {
        for p in ObjectValue::ALL {
            assert_eq!(ObjectValue::from_name(&p.name().to_uppercase()), Some(p));
            assert!(p.form().starts_with(p.name()), "{}", p.form());
            let words: Vec<&str> = match p.shape() {
                Shape::Numbers { count, .. } => vec!["1"; count],
                Shape::Switch => vec!["on"],
                Shape::Word(words) => vec![words[0]],
                _ => vec!["a", "b"],
            };
            let value = p.read(&words).unwrap();
            assert_eq!(p.text(&value), words.join(" "), "{}", p.name());
        }
        assert_eq!(ObjectValue::Light.read(&["SPOT"]).unwrap(), Value::Name("spot".into()), "any case");
        assert_eq!(ObjectValue::Light.read(&["torch"]).unwrap_err().0, "syntax", "only point, spot or none");
        assert!(ObjectValue::Light.check(&Value::Name("torch".into())).is_some());
        assert_eq!(ObjectValue::Range.read(&["-1"]).unwrap_err().0, "out_of_range", "no negative range");
        assert_eq!(ObjectValue::Cone.read(&["10", "95"]).unwrap_err().0, "out_of_range", "a cone within 90");
        assert_eq!(ObjectValue::Size.read(&["0", "1", "1"]).unwrap_err().0, "out_of_range", "a size is above 0");
        assert_eq!(ObjectValue::Roughness.read(&["1.5"]).unwrap_err().0, "out_of_range", "roughness within 1");
        assert!(ObjectValue::EmissiveBrightness.read(&["100000"]).is_ok());
        assert_eq!(ObjectValue::Color.read(&["1", "1"]).unwrap_err().0, "syntax");
        assert!(ObjectValue::At.read_checked(&["1e9", "0", "0"], false).is_ok(), "amounts aren't ranged");
        assert_eq!(ObjectValue::closest("position"), Some(ObjectValue::At));
        assert_eq!(ObjectValue::closest("colr"), Some(ObjectValue::Color));
        assert_eq!(ObjectValue::closest("banana"), None);
        assert!(ObjectValue::did_you_mean("rotation").starts_with("did you mean turn?"));
    }

    #[test]
    fn eases_start_and_end_exactly() {
        for e in Ease::ALL {
            assert_eq!(Ease::from_name(e.name()), Some(e));
            assert_eq!((e.apply(0.0), e.apply(1.0)), (0.0, 1.0), "{e:?}");
        }
        assert_eq!(Ease::InOut.apply(0.5), 0.5);
        assert!(Ease::In.apply(0.5) < 0.5 && Ease::Out.apply(0.5) > 0.5);
    }
}
