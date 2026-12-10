//! The scene's own properties, beside the objects' [`ObjectValue`] and the
//! cameras' [`CameraValue`] and in the same shape: the sun and how far and
//! finely its shadows reach (and, per zone, the opt-in trades of detail for
//! speed: map size, smallest caster, refresh steps), the light from the surroundings (ambient), the
//! sky's colors, the fog, how the player moves and looks (`player-*`,
//! their rows in `player_value.rs`), the physical sky (`sky_value.rs`),
//! ambient occlusion and contact shadows (`ao_value.rs`) and the fog beyond
//! its density (`fog_value.rs`). This is the one
//! list of them: a scene file's top-level lines (`sun-color 1 0.9 0.8`),
//! `set scene` and `add scene` commands and their blends, scene tracks'
//! keys, scripts' `get_scene` and `set_scene`, `inspect`, `expect scene`,
//! `check` and `lumel help scene` all read it. Values are written as the
//! files write them (angles in degrees, colors 0 to 1, switches on/off);
//! `game::scene_props` turns them into what the renderers draw.
//!
//! # How to add a scene property
//!
//! A variant here and its row in `INFO` (same order as [`SceneValue::ALL`]),
//! then its arm in `game::scene_props` (its default and what it changes in
//! the [`Environment`](crate::scene::Environment)); a missing arm stops the
//! game from compiling.
//!
//! [`ObjectValue`]: super::command::ObjectValue
//! [`CameraValue`]: super::command::CameraValue

use super::command::{Numbers, Shape, Value, Wrong};

/// A property of the scene as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SceneValue {
    Sun,
    SunAngle,
    SunColor,
    SunBrightness,
    SunShadows,
    ShadowDistance,
    ShadowCascades,
    ShadowSplit,
    ShadowFade,
    ShadowSoftness,
    ShadowResolution,
    ShadowZoneScale,
    ShadowMinCaster,
    ShadowZoneRefresh,
    ShadowCache,
    AmbientColor,
    AmbientBrightness,
    SkyColor,
    HorizonColor,
    GroundColor,
    FogDensity,
    DepthPrepass,
    SunShadowRays,
    OcclusionCulling,
    /// How much every noise block shows (`game::noise`); the environment doesn't use it.
    NoiseScale,
    /// How the mouse turns the view (`Game::mouse`), from the `mouse` line; nothing drawn.
    MouseSensitivity,
    MouseInvertX,
    MouseInvertY,
    PlayerWalkSpeed,
    PlayerRunSpeed,
    PlayerJumpHeight,
    PlayerJumpTime,
    PlayerFallGravity,
    PlayerJumpCut,
    PlayerGroundAccel,
    PlayerGroundDecel,
    PlayerAirAccel,
    PlayerAirDecel,
    PlayerCoyoteTime,
    PlayerJumpBuffer,
    PlayerStepUp,
    PlayerSlopeLimit,
    PlayerFlySpeed,
    PlayerFlyFastSpeed,
    PlayerKeyTurnSpeed,
    PlayerHeight,
    PlayerRadius,
    PlayerEyeHeight,
    PlayerFallLimit,
    PlayerColor,
    WindowSize,
    Fullscreen,
    Vsync,
    Antialias,
    /// Which graphics card renderer draws the window (the window switches when it changes).
    Renderer,
    KeyForward,
    KeyBack,
    KeyLeft,
    KeyRight,
    KeyJump,
    KeyDown,
    KeyRun,
    KeyTurnLeft,
    KeyTurnRight,
    KeyLookUp,
    KeyLookDown,
    SkyModel,
    PlanetRadius,
    AtmosphereHeight,
    RayleighScattering,
    RayleighHeight,
    MieScattering,
    MieAbsorption,
    MieHeight,
    MieAnisotropy,
    OzoneAbsorption,
    GroundAlbedo,
    SunDiscSize,
    SunDiscBrightness,
    SkyBrightness,
    AerialScale,
    Ao,
    AoIntensity,
    AoRadius,
    AoThickness,
    AoSamples,
    AoResolution,
    ContactShadows,
    ContactShadowIntensity,
    ContactShadowLength,
    ContactShadowThickness,
    ContactShadowSteps,
    FogHeight,
    FogFalloff,
    FogAnisotropy,
    FogLight,
    FogAlbedo,
    FogDistance,
    FogQuality,
    FogNoise,
    FogNoiseSize,
    Bounce,
    BounceIntensity,
    BounceCenter,
    BounceSize,
    BounceSpacing,
    BounceRays,
    BounceUpdate,
    BounceCount,
    BounceBias,
}

/// What a property takes and means.
pub(super) struct Info {
    name: &'static str,
    /// Each number's range; none for a switch or a word.
    ranges: &'static [(f32, f32)],
    /// The words it takes instead of numbers (a key: a button's name or none).
    words: Option<&'static [&'static str]>,
    form: &'static str,
    meaning: &'static str,
}

pub(super) const COLOR: &[(f32, f32)] = &[(0.0, 1.0), (0.0, 1.0), (0.0, 1.0)];
const ZONES_SHARE: &[(f32, f32)] = &[(0.125, 1.0), (0.125, 1.0), (0.125, 1.0), (0.125, 1.0)];
pub(super) const SWITCH: &[(f32, f32)] = &[];

pub(super) const fn info(
    name: &'static str,
    ranges: &'static [(f32, f32)],
    form: &'static str,
    meaning: &'static str,
) -> Info {
    Info { name, ranges, words: None, form, meaning }
}

/// A row that takes one of `words`.
pub(super) const fn word_info(
    name: &'static str,
    words: &'static [&'static str],
    form: &'static str,
    meaning: &'static str,
) -> Info {
    Info { name, ranges: &[], words: Some(words), form, meaning }
}

/// The rows before the player's (those are in `player_value.rs`, then the
/// window's and the keys' in `options_value.rs`).
const INFO: [Info; 28] = [
    info(
        "sun",
        SWITCH,
        "sun on|off",
        "whether the sun shines: off, no sunlight, no sun shadows, no sun in the sky (default on)",
    ),
    info(
        "sun-angle",
        &[(-360.0, 360.0), (-90.0, 90.0)],
        "sun-angle TURN HEIGHT",
        "where the sun is: TURN degrees round from straight ahead (-Z, where a camera's yaw 0 looks; 90 is +X), \
         HEIGHT degrees above the horizon (90 overhead; below 0 it lights from underneath); its shadows follow it; \
         add goes round past 360 (default about -131.1 40.3)",
    ),
    info(
        "sun-color",
        COLOR,
        "sun-color R G B",
        "the sun's light color, each 0 to 1 (default 1 0.9 0.76; under sky-model physical 1 1 1, the air colors it)",
    ),
    info("sun-brightness", &[(0.0, 100.0)], "sun-brightness N", "how strong sunlight is, 0 to 100 (default 1.6)"),
    info("sun-shadows", SWITCH, "sun-shadows on|off", "whether the sun casts shadows (default on)"),
    info(
        "shadow-distance",
        &[(1.0, 5000.0)],
        "shadow-distance M",
        "how far from the camera, in metres along its view, sun shadows reach; at most the camera's far \
         (default 150)",
    ),
    info(
        "shadow-cascades",
        &[(1.0, 4.0)],
        "shadow-cascades N",
        "how many zones split that distance, each with its own shadow map, near ones finer; rounded to a whole \
         number (default 4)",
    ),
    info(
        "shadow-split",
        &[(0.0, 1.0)],
        "shadow-split N",
        "where the zones meet: 0 evenly spaced, 1 logarithmic (finest near the camera), between blends the two \
         (default 0.5)",
    ),
    info(
        "shadow-fade",
        &[(0.0, 1.0)],
        "shadow-fade N",
        "the share of the distance at its end over which shadows fade out (default 0.1; 0: they stop at once)",
    ),
    info(
        "shadow-softness",
        &[(0.0, 1.0)],
        "shadow-softness M",
        "width of a shadow's soft edge in metres, the same in every zone within each zone's 3 to 6 texels \
         (default 0.05)",
    ),
    info(
        "shadow-resolution",
        &[(256.0, 4096.0)],
        "shadow-resolution N",
        "texels along each side of each zone's shadow map; rounded to a whole number (default 2048)",
    ),
    info(
        "shadow-zone-scale",
        ZONES_SHARE,
        "shadow-zone-scale A B C D",
        "each zone's map side as a share of shadow-resolution, nearest zone first, 0.125 to 1: a smaller far map \
         draws faster and its shadows are coarser (default 1 1 1 1)",
    ),
    info(
        "shadow-min-caster",
        &[(0.0, 64.0), (0.0, 64.0), (0.0, 64.0), (0.0, 64.0)],
        "shadow-min-caster A B C D",
        "per zone, nearest first, the smallest object that casts into it, in that zone's texels across: smaller \
         ones cast no shadow there, which saves time in big worlds (default 0 0 0 0: every object)",
    ),
    info(
        "shadow-zone-refresh",
        &[(1.0, 60.0), (1.0, 60.0), (1.0, 60.0), (1.0, 60.0)],
        "shadow-zone-refresh A B C D",
        "per zone, nearest first, every how many world steps its map is drawn again, on step numbers that are a \
         multiple of it; between, shadows in it stay where they were (up to that many steps late); rounded to a \
         whole number (default 1 1 1 1: every frame)",
    ),
    info(
        "shadow-cache",
        &[(0.0, 4096.0)],
        "shadow-cache MB",
        "memory, in megabytes, the CPU renderer keeps the shadow depth of objects that hold still in, so each \
         frame draws only what moves: a zone takes its map's size again (16 at 2048), nearest zone first while \
         they fit; the rest draw everything every frame; the same shadows either way; the graphics card always \
         draws everything, faster there (default 64; 0: off)",
    ),
    info(
        "ambient-color",
        COLOR,
        "ambient-color R G B",
        "tints the light from the sky and ground that reaches every surface, shadowed ones too, and the sky shiny \
         surfaces mirror; each 0 to 1 (default 1 1 1)",
    ),
    info(
        "ambient-brightness",
        &[(0.0, 100.0)],
        "ambient-brightness N",
        "how strong that light and those mirrored skies are, 0 to 100 (default 1; 0: only the sun and lights light \
         things)",
    ),
    info("sky-color", COLOR, "sky-color R G B", "the sky straight up, each 0 to 1 (default 0.06 0.16 0.5)"),
    info(
        "horizon-color",
        COLOR,
        "horizon-color R G B",
        "the sky at the horizon, which fog fades into, each 0 to 1 (default 0.45 0.56 0.74)",
    ),
    info(
        "ground-color",
        COLOR,
        "ground-color R G B",
        "light bouncing up from the ground, and the sky below the horizon, each 0 to 1 (default 0.24 0.2 0.16)",
    ),
    info(
        "fog-density",
        &[(0.0, 1.0)],
        "fog-density N",
        "how fast distant things fade into the horizon's color, per metre, 0 to 1 (default 0.009: half faded at \
         77 m; 0: no fog)",
    ),
    info(
        "depth-prepass",
        SWITCH,
        "depth-prepass on|off",
        "the graphics card first draws only depth, then the sun's shadow once a pixel, then lights only the pixels \
         that show: quicker with many lights or heavy surfaces, slower with many objects (each is drawn three \
         times); the same picture either way (default off)",
    ),
    info(
        "sun-shadow-rays",
        SWITCH,
        "sun-shadow-rays on|off",
        "the sun's shadow traced with the graphics card's ray tracing, exact to the triangles (Direct3D 12 \
         with DXR 1.1; elsewhere the shadow maps draw it, the same scene): sharp shadows with no map texels; \
         see-through objects' lighter shadows still come from the maps (default off)",
    ),
    info(
        "occlusion-culling",
        SWITCH,
        "occlusion-culling on|off",
        "the graphics card leaves out objects wholly hidden behind others in the camera's view, in worlds of \
         1,024 objects or more; it turns itself off for a view while too little is hidden to pay; shadows \
         are unchanged; the same picture either way (default on)",
    ),
    info(
        "noise-scale",
        &[(0.0, 1.0)],
        "noise-scale N",
        "how much every noise block shows (camera shake, flicker, sway), 0 to 1 (default 1; 0 turns them all \
         off): the player's setting, for an options menu",
    ),
    info(
        "mouse-sensitivity",
        &[(0.001, 100.0), (0.001, 100.0)],
        "mouse-sensitivity X Y",
        "degrees the view turns per mouse count, across and up and down (default the mouse line's, else about \
         0.29 0.29); a camera's fov-scale turns it down as that camera zooms in",
    ),
    info(
        "mouse-invert-x",
        SWITCH,
        "mouse-invert-x on|off",
        "moving the mouse right turns left (default the mouse line's, else off)",
    ),
    info(
        "mouse-invert-y",
        SWITCH,
        "mouse-invert-y on|off",
        "moving the mouse down looks up (default the mouse line's, else off)",
    ),
];

impl SceneValue {
    pub const ALL: [SceneValue; 110] = [
        SceneValue::Sun,
        SceneValue::SunAngle,
        SceneValue::SunColor,
        SceneValue::SunBrightness,
        SceneValue::SunShadows,
        SceneValue::ShadowDistance,
        SceneValue::ShadowCascades,
        SceneValue::ShadowSplit,
        SceneValue::ShadowFade,
        SceneValue::ShadowSoftness,
        SceneValue::ShadowResolution,
        SceneValue::ShadowZoneScale,
        SceneValue::ShadowMinCaster,
        SceneValue::ShadowZoneRefresh,
        SceneValue::ShadowCache,
        SceneValue::AmbientColor,
        SceneValue::AmbientBrightness,
        SceneValue::SkyColor,
        SceneValue::HorizonColor,
        SceneValue::GroundColor,
        SceneValue::FogDensity,
        SceneValue::DepthPrepass,
        SceneValue::SunShadowRays,
        SceneValue::OcclusionCulling,
        SceneValue::NoiseScale,
        SceneValue::MouseSensitivity,
        SceneValue::MouseInvertX,
        SceneValue::MouseInvertY,
        SceneValue::PlayerWalkSpeed,
        SceneValue::PlayerRunSpeed,
        SceneValue::PlayerJumpHeight,
        SceneValue::PlayerJumpTime,
        SceneValue::PlayerFallGravity,
        SceneValue::PlayerJumpCut,
        SceneValue::PlayerGroundAccel,
        SceneValue::PlayerGroundDecel,
        SceneValue::PlayerAirAccel,
        SceneValue::PlayerAirDecel,
        SceneValue::PlayerCoyoteTime,
        SceneValue::PlayerJumpBuffer,
        SceneValue::PlayerStepUp,
        SceneValue::PlayerSlopeLimit,
        SceneValue::PlayerFlySpeed,
        SceneValue::PlayerFlyFastSpeed,
        SceneValue::PlayerKeyTurnSpeed,
        SceneValue::PlayerHeight,
        SceneValue::PlayerRadius,
        SceneValue::PlayerEyeHeight,
        SceneValue::PlayerFallLimit,
        SceneValue::PlayerColor,
        SceneValue::WindowSize,
        SceneValue::Fullscreen,
        SceneValue::Vsync,
        SceneValue::Antialias,
        SceneValue::Renderer,
        SceneValue::KeyForward,
        SceneValue::KeyBack,
        SceneValue::KeyLeft,
        SceneValue::KeyRight,
        SceneValue::KeyJump,
        SceneValue::KeyDown,
        SceneValue::KeyRun,
        SceneValue::KeyTurnLeft,
        SceneValue::KeyTurnRight,
        SceneValue::KeyLookUp,
        SceneValue::KeyLookDown,
        SceneValue::SkyModel,
        SceneValue::PlanetRadius,
        SceneValue::AtmosphereHeight,
        SceneValue::RayleighScattering,
        SceneValue::RayleighHeight,
        SceneValue::MieScattering,
        SceneValue::MieAbsorption,
        SceneValue::MieHeight,
        SceneValue::MieAnisotropy,
        SceneValue::OzoneAbsorption,
        SceneValue::GroundAlbedo,
        SceneValue::SunDiscSize,
        SceneValue::SunDiscBrightness,
        SceneValue::SkyBrightness,
        SceneValue::AerialScale,
        SceneValue::Ao,
        SceneValue::AoIntensity,
        SceneValue::AoRadius,
        SceneValue::AoThickness,
        SceneValue::AoSamples,
        SceneValue::AoResolution,
        SceneValue::ContactShadows,
        SceneValue::ContactShadowIntensity,
        SceneValue::ContactShadowLength,
        SceneValue::ContactShadowThickness,
        SceneValue::ContactShadowSteps,
        SceneValue::FogHeight,
        SceneValue::FogFalloff,
        SceneValue::FogAnisotropy,
        SceneValue::FogLight,
        SceneValue::FogAlbedo,
        SceneValue::FogDistance,
        SceneValue::FogQuality,
        SceneValue::FogNoise,
        SceneValue::FogNoiseSize,
        SceneValue::Bounce,
        SceneValue::BounceIntensity,
        SceneValue::BounceCenter,
        SceneValue::BounceSize,
        SceneValue::BounceSpacing,
        SceneValue::BounceRays,
        SceneValue::BounceUpdate,
        SceneValue::BounceCount,
        SceneValue::BounceBias,
    ];

    fn info(self) -> &'static Info {
        let i = self as usize;
        let player = &super::player_value::ROWS;
        let options = &super::options_value::ROWS;
        let sky = &super::sky_value::ROWS;
        let ao = &super::ao_value::ROWS;
        let fog = &super::fog_value::ROWS;
        let bounce = &super::bounce_value::ROWS;
        let after_player = i.saturating_sub(INFO.len() + player.len());
        let after_options = after_player.saturating_sub(options.len());
        INFO.get(i)
            .or_else(|| player.get(i - INFO.len()))
            .or_else(|| options.get(after_player))
            .or_else(|| sky.get(after_options))
            .or_else(|| ao.get(after_options - sky.len()))
            .or_else(|| fog.get(after_options - sky.len() - ao.len()))
            .unwrap_or_else(|| &bounce[after_options - sky.len() - ao.len() - fog.len()])
    }

    /// The move a `key-*` property names the button of (`key-jump`: [`Key::Space`]).
    ///
    /// [`Key::Space`]: super::Key::Space
    pub fn key_move(self) -> Option<super::Key> {
        let i = (self as usize).checked_sub(SceneValue::KeyForward as usize)?;
        super::bind::MOVES.get(i).map(|m| m.1)
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn from_name(name: &str) -> Option<SceneValue> {
        SceneValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// Its name as a script writes it (no dashes: `sun_angle`).
    pub fn script_name(self) -> String {
        self.name().replace('-', "_")
    }

    /// How many numbers it holds (0 for a switch).
    pub fn count(self) -> usize {
        self.info().ranges.len()
    }

    /// The values it takes (the widest range of its numbers).
    pub fn shape(self) -> Shape {
        let r = self.info().ranges;
        if let Some(words) = self.info().words {
            return Shape::Word(words);
        }
        match r.len() {
            0 => Shape::Switch,
            count => Shape::Numbers {
                count,
                lo: r.iter().map(|r| r.0).fold(f32::INFINITY, f32::min),
                hi: r.iter().map(|r| r.1).fold(f32::NEG_INFINITY, f32::max),
            },
        }
    }

    /// Whether it can blend over time (numbers can; switches switch at once).
    pub fn blends(self) -> bool {
        self.count() > 0
    }

    /// How a line writes it ("sun-color R G B").
    pub fn form(self) -> &'static str {
        self.info().form
    }

    /// What it means, for `lumel help scene`.
    pub fn meaning(self) -> &'static str {
        self.info().meaning
    }

    /// Number `i` kept inside its range (an `add` may push it out): the
    /// sun's turn goes round (past 360 it starts again from 0), the rest stop at their ends.
    pub fn clamp(self, i: usize, v: f32) -> f32 {
        let (lo, hi) = self.info().ranges[i];
        match (self, i) {
            (SceneValue::SunAngle, 0) if !(lo..=hi).contains(&v) => v.rem_euclid(360.0),
            _ => v.clamp(lo, hi),
        }
    }

    /// Reads its value from exactly its words, each number checked against its range.
    pub fn read(self, words: &[&str]) -> Result<Value, Wrong> {
        self.read_checked(words, true)
    }

    /// Reads its value; numbers checked against their ranges only if `ranged`
    /// (an amount to add may be anything; the sum is kept in range).
    pub fn read_checked(self, words: &[&str], ranged: bool) -> Result<Value, Wrong> {
        let usage = || ("syntax", format!("{} needs other values", self.name()), format!("write {}", self.form()));
        let ranges = self.info().ranges;
        if let Some(list) = self.info().words {
            let [w] = words else { return Err(usage()) };
            let w = if self == SceneValue::Renderer { super::options_value::renderer_word(w) } else { w };
            return match list.iter().find(|n| n.eq_ignore_ascii_case(w)) {
                Some(n) => Ok(Value::Name(n.to_string())),
                None => {
                    let what = format!("{} can't be '{w}'", self.name());
                    let fix = match self.key_move() {
                        Some(_) => "use a key (a to z, 0 to 9, f1, space, shift, mouse-left...) or none".into(),
                        None => format!("write {}", self.form()),
                    };
                    Err(("syntax", what, fix))
                }
            };
        }
        if ranges.is_empty() {
            return match words {
                [w] if w.eq_ignore_ascii_case("on") => Ok(Value::Switch(true)),
                [w] if w.eq_ignore_ascii_case("off") => Ok(Value::Switch(false)),
                _ => Err(usage()),
            };
        }
        if words.len() != ranges.len() {
            return Err(usage());
        }
        let mut v: Numbers = [0.0; 4];
        for ((slot, w), (lo, hi)) in v.iter_mut().zip(words).zip(ranges) {
            let n = w.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(usage)?;
            if ranged && !(*lo..=*hi).contains(&n) {
                let what = format!("{} {w} is out of range (use {lo} to {hi})", self.name());
                return Err(("out_of_range", what, format!("write {}", self.form())));
            }
            *slot = n;
        }
        Ok(Value::Numbers(v))
    }

    /// `None` if `value` is of its kind and in its range, else what is wrong.
    pub fn check(self, value: &Value) -> Option<String> {
        let ranges = self.info().ranges;
        match (value, self.info().words) {
            (Value::Name(n), Some(list)) if list.contains(&n.as_str()) => return None,
            (_, Some(_)) => return Some(format!("{} takes {}", self.name(), self.form())),
            _ => {}
        }
        match value {
            Value::Switch(_) if ranges.is_empty() => None,
            Value::Numbers(n) if !ranges.is_empty() => {
                let out = n.iter().zip(ranges).find(|(v, (lo, hi))| !(v.is_finite() && (*lo..=*hi).contains(*v)));
                out.map(|(v, (lo, hi))| format!("{} {v} is out of range (use {lo} to {hi})", self.name()))
            }
            _ => Some(format!("{} takes {}", self.name(), self.form())),
        }
    }

    /// The text of its value, as lines and commands write it (reads back to the same bits).
    pub fn text(self, value: &Value) -> String {
        match value {
            Value::Numbers(v) => v[..self.count()].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" "),
            Value::Name(name) => name.clone(),
            Value::Switch(on) => (if *on { "on" } else { "off" }).into(),
        }
    }

    /// The fix for an unknown scene property `word`.
    pub fn names() -> String {
        SceneValue::ALL.map(|p| p.name()).join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_property_reads_its_text_back_and_checks_its_range() {
        for p in SceneValue::ALL {
            assert_eq!(SceneValue::from_name(&p.name().to_uppercase()), Some(p));
            assert!(p.form().starts_with(p.name()), "{}", p.form());
            assert!(!p.meaning().is_empty() && !p.script_name().contains('-'));
            // The middle of each number's range.
            let words: Vec<String> = match p.count() {
                0 if p.key_move().is_some() => vec!["mouse-left".into()],
                0 => vec![p.info().words.map_or("off", |w| w[1]).into()],
                _ => p.info().ranges.iter().map(|(lo, hi)| format!("{}", (lo + hi) * 0.5)).collect(),
            };
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let value = p.read(&words).unwrap();
            assert_eq!(p.text(&value), words.join(" "), "{}", p.name());
            assert_eq!(p.blends(), p.count() > 0);
        }
        assert_eq!(SceneValue::SunAngle.read(&["10", "95"]).unwrap_err().0, "out_of_range", "height within 90");
        assert_eq!(SceneValue::SunColor.read(&["1", "2", "1"]).unwrap_err().0, "out_of_range");
        assert_eq!(SceneValue::SunColor.read(&["1", "1"]).unwrap_err().0, "syntax");
        assert_eq!(SceneValue::Sun.read(&["maybe"]).unwrap_err().0, "syntax");
        assert!(SceneValue::FogDensity.read_checked(&["-5"], false).is_ok(), "amounts aren't ranged");
        assert_eq!(SceneValue::SunAngle.clamp(1, 120.0), 90.0);
        assert_eq!((SceneValue::SunAngle.clamp(0, 370.0), SceneValue::SunAngle.clamp(0, -365.0)), (10.0, 355.0));
    }

    #[test]
    fn no_scene_property_shares_a_name_with_an_object_property() {
        // A scene line read inside an object block takes the object's line away ("bounce" did).
        for p in SceneValue::ALL {
            let clash = crate::scene_file::Property::KEYWORDS.contains(&p.name());
            assert!(!clash, "`{}` is also an object property", p.name());
        }
    }
}
