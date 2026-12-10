//! Commands: one line that changes something in the running game, written
//! the same everywhere it can go. A scene's object runs it when touched (a
//! part), a UI button runs it (an action), a play script runs it before a
//! frame, and an input binding runs it on a key, the wheel or the mouse
//! (`bind`). The game carries them out (`game::Game::run`).
//!
//! ```text
//! set THING NAME PROPERTY VALUE... [SECONDS]   set a property, blending over SECONDS (eased);
//!                                              names and on/off switch at once
//! add THING NAME PROPERTY AMOUNT...            add to a number property (a binding scales it
//!                                              by wheel notches or mouse counts)
//! play-track NAME                              start a scene's track from its beginning
//! stop-track NAME                              stop it where it is (its values stay)
//! set object NAME PROPERTY VALUE... [SECONDS [EASE]]   EASE: linear (default), in, out, in-out
//! add object NAME PROPERTY AMOUNT...
//! set scene PROPERTY VALUE... [SECONDS [EASE]]   the sun, ambient light, sky and fog
//! add scene PROPERTY AMOUNT...                 (`scene_value.rs`, `scene_command.rs`; the
//!                                              player's feel and size are `player-*` ones)
//! set player at|turn|velocity|mode|start ...   move, turn, launch the player, walk or fly,
//! add player at|turn|velocity AMOUNT...        its checkpoint (`player_command.rs`)
//! bind KEY ACTION...   unbind KEY|move MOVE    a binding joins or goes, as a scene's bind
//!                                              lines (`bind.rs`): an options screen remaps
//! set value NAME [TEXT...]                     a named value (scripts' value(NAME), UI {NAME});
//!                                              a number if TEXT reads as one
//! spawn TEMPLATE [at X Y Z | at NAME]          a copy, "TEMPLATE #N", now (at the template's place)
//! destroy NAME                                 it goes at the end of the step, and all attached to it
//! attach NAME to PARENT   detach NAME          it follows PARENT, keeping where it is now
//! start NAME   stop NAME                       its mover slides on or stops
//! use-camera CAMERA                            that camera goes live
//! emit EVENT                                   sends EVENT to every `on event EVENT` line
//! load-scene NAME   restart-scene              another scene (or this one again) replaces this
//!                                              one at the end of the step (`game::switch`)
//! start-timer NAME SECONDS [repeat]            timer NAME sends `timer NAME` in SECONDS (every
//!                                              SECONDS with repeat); one so called starts again
//! stop-timer NAME                              it stops
//! play-sound CUE [at X Y Z|NAME] [volume V] [pitch P] [bus BUS] [loop on|off]
//! stop-sound CUE [SECONDS]                     a cue starts (as a script's play_sound), or every
//! set bus NAME volume V [SECONDS [EASE]]       sound of it fades out and ends; a bus's volume
//! set bus NAME muted on|off   add bus NAME volume AMOUNT   (0 to 1) or muted (`sound_command.rs`)
//! ```
//!
//! THING is `camera` or `object`; the form is "set PROPERTY of THING" so
//! sound and light can take the same lines later. Object properties are
//! [`ObjectValue`] (`object_value.rs`); an object's NAME (any number of
//! words) ends at the first word that is one of them. In an object's own
//! lines (`on ...`, or a command touching it runs) NAME may be `self`, and
//! in a rule whose event has a cause, `other` (`scene_file::rules`). Camera
//! properties ([`CameraValue`]): fov (degrees), distance, offset RIGHT UP
//! BACK, rotate YAW PITCH ROLL (degrees), at X Y Z, look X Y Z, smooth,
//! collide, ease-out, hold, fade-near, target NAME|player, look-at NAME,
//! turn-with on|off, and how it draws: projection perspective|orthographic,
//! ortho-size, near, far, viewport X Y WIDTH HEIGHT, show on|off, order,
//! hide LAYER..., and its film: exposure, tonemap, white-balance, tint,
//! auto-exposure and its settings ([`FilmValue`], `film_value.rs`). Each
//! takes the ranges of its camera line. Numbers stay as
//! written (degrees as degrees), so a line saves back to the same text.

/// A problem with a command line: (kind, what, fix), like a scene file's.
pub type Wrong = (&'static str, String, String);

/// The words after an add's `from`: OBJECT INNER OUTER (metres, INNER at most OUTER).
pub(super) fn falloff(words: &[&str]) -> Result<(String, f32, f32), Wrong> {
    let usage = || wrong("syntax", "this from doesn't read", "write from OBJECT INNER OUTER (metres)");
    let [object @ .., inner, outer] = words else { return Err(usage()) };
    let metres = |w: &str| w.parse::<f32>().ok().filter(|m| m.is_finite() && (0.0..=100_000.0).contains(m));
    let (Some(inner), Some(outer)) = (metres(inner), metres(outer)) else { return Err(usage()) };
    if object.is_empty() {
        return Err(usage());
    }
    if inner > outer {
        return Err(wrong("out_of_range", "INNER is past OUTER", "write the full-strength distance first"));
    }
    Ok((object.join(" "), inner, outer))
}

fn wrong(kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Wrong {
    (kind, what.into(), fix.into())
}

/// What a command does.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Thing `name` of `kind` gets `prop` = `value`, blended over `seconds`.
    Set {
        kind: Kind,
        name: String,
        prop: CameraValue,
        value: Value,
        seconds: f32,
        /// How the blend moves; `None`: the camera's own gentle start and end (smoothstep).
        ease: Option<Ease>,
    },
    /// A number property goes up by `amount` (times the binding's scale).
    Add {
        kind: Kind,
        name: String,
        prop: CameraValue,
        amount: Numbers,
        /// `from OBJECT INNER OUTER`: the amount falls off with the camera's distance from
        /// the object, all of it within INNER metres, none past OUTER (an impulse).
        from: Option<(String, f32, f32)>,
    },
    PlayTrack(String),
    StopTrack(String),
    /// Object `name`'s `prop` becomes `value`, blended over `seconds` with `ease` (0: now).
    SetObject {
        name: String,
        prop: ObjectValue,
        value: Value,
        seconds: f32,
        ease: Ease,
    },
    /// A number property of object `name` goes up by `amount` (kept in range).
    AddObject {
        name: String,
        prop: ObjectValue,
        amount: Numbers,
    },
    /// The scene's `prop` becomes `value`, blended over `seconds` with `ease` (0: now).
    SetScene {
        prop: SceneValue,
        value: Value,
        seconds: f32,
        ease: Ease,
    },
    /// A number property of the scene goes up by `amount` (kept in range).
    AddScene {
        prop: SceneValue,
        amount: Numbers,
    },
    /// The noise block `name`'s `prop` becomes `value`, blended over `seconds` with `ease` (0: now).
    SetNoise {
        name: String,
        prop: super::noise_command::NoiseValue,
        value: Numbers,
        seconds: f32,
        ease: Ease,
    },
    /// The noise block `name`'s `prop` goes up by `amount` (kept in range); `from OBJECT INNER
    /// OUTER`: less the farther what it drives is from the object (an impulse).
    AddNoise {
        name: String,
        prop: super::noise_command::NoiseValue,
        amount: Numbers,
        from: Option<(String, f32, f32)>,
    },
    Spawn {
        template: String,
        at: Option<Place>,
    },
    Destroy(String),
    Attach {
        child: String,
        parent: String,
    },
    Detach(String),
    Start(String),
    Stop(String),
    UseCamera(String),
    Emit(String),
    /// The scene NAME (relative to the running scene's folder) replaces this one at the end of the step.
    LoadScene(String),
    /// This scene starts again from its file at the end of the step.
    RestartScene,
    /// The named value `name` (scripts' `value(NAME)`, UI's `{NAME}`) becomes `text`: a number if it reads as one.
    SetValue {
        name: String,
        text: String,
    },
    /// The player's `prop` becomes `value` at once (`player_command.rs`).
    SetPlayer {
        prop: PlayerValue,
        value: PlayerSet,
    },
    /// The player's `prop` goes up by these numbers (the first `prop.count()`).
    AddPlayer {
        prop: PlayerValue,
        amount: [f32; 5],
    },
    /// A binding joins the scene's, as a `bind` line would (`bind.rs`).
    Bind(Box<super::bind::Binding>),
    /// Bindings go (`unbind KEY`, `unbind move MOVE`).
    Unbind(super::bind::Unbind),
    /// Timer `name` fires in `seconds` (and every `seconds` after if `repeat`), sending `timer NAME`;
    /// one of that name (a scene's too) starts again.
    StartTimer {
        name: String,
        seconds: f32,
        repeat: bool,
    },
    /// Timer `name` stops.
    StopTimer(String),
    /// A cue starts, as a script's `play_sound` (`sound_command.rs`).
    PlaySound(Box<super::sound_command::SoundPlay>),
    /// Every playing sound of `cue` fades out over `seconds` and ends.
    StopSound {
        cue: String,
        seconds: f32,
    },
    /// Bus `name`'s volume or muted.
    SetBus {
        name: String,
        set: super::sound_command::BusSet,
    },
    /// Bus `name`'s volume goes up by `amount` (kept in 0 to 1).
    AddBus {
        name: String,
        amount: f32,
    },
}

/// Where `spawn` puts a copy.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Point([f32; 3]),
    /// Where that object is now.
    Object(String),
}

pub use super::film_value::FilmValue;
pub use super::object_value::{Ease, ObjectValue};
pub use super::player_command::{PlayerSet, PlayerValue};
pub use super::rig_value::RigValue;
pub use super::scene_value::SceneValue;

/// The kind of thing a `set` or `add` changes (the word after it). Only
/// cameras now; objects, sound and light join here with their own property
/// tables, and the game routes each kind to its own owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Camera,
}

impl Kind {
    pub const ALL: [Kind; 1] = [Kind::Camera];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
        }
    }
}

/// The numbers of a value: up to four (a viewport's), unused ones 0.
pub type Numbers = [f32; 4];

/// A property's value as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Numbers(Numbers),
    /// A name, a word from a list (projection), or several names (hide).
    Name(String),
    Switch(bool),
}

impl Value {
    /// Numbers from as many as four, the rest 0.
    pub fn numbers(given: &[f32]) -> Value {
        let mut v = [0.0; 4];
        v[..given.len()].copy_from_slice(given);
        Value::Numbers(v)
    }
}

/// A camera property a command can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraValue {
    Fov,
    Distance,
    Offset,
    Rotate,
    At,
    Look,
    Smooth,
    Collide,
    EaseOut,
    Hold,
    FadeNear,
    Target,
    LookAt,
    TurnWith,
    Projection,
    OrthoSize,
    Near,
    Far,
    Viewport,
    Show,
    Order,
    Hide,
    /// Exposure, tone curve, white balance and auto exposure (`film_value.rs`).
    Film(FilmValue),
    /// How it moves, frames, shakes and sees (`rig_value.rs`).
    Rig(RigValue),
}

/// What kind of value a property takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// `count` numbers, each from `lo` to `hi`.
    Numbers {
        count: usize,
        lo: f32,
        hi: f32,
    },
    /// One name (`target`, `look-at`) or, if `many`, one or more (`hide`).
    Name {
        many: bool,
    },
    /// One of these words.
    Word(&'static [&'static str]),
    Switch,
}

/// The keywords that start a command.
pub const KEYWORDS: [&str; 20] = [
    "set",
    "add",
    "play-track",
    "stop-track",
    "spawn",
    "destroy",
    "attach",
    "detach",
    "start",
    "stop",
    "use-camera",
    "emit",
    "load-scene",
    "restart-scene",
    "bind",
    "unbind",
    "start-timer",
    "stop-timer",
    "play-sound",
    "stop-sound",
];

/// Longest a `start-timer` waits, in seconds.
pub const MAX_TIMER: f32 = 3600.0;

/// Longest blend a `set` takes, in seconds.
pub const MAX_SECONDS: f32 = 600.0;

/// The camera properties before the rig's own list ([`RigValue::ALL`] follows them in [`CameraValue::ALL`]).
const FIRST: [CameraValue; 81] = [
    CameraValue::Fov,
    CameraValue::Distance,
    CameraValue::Offset,
    CameraValue::Rotate,
    CameraValue::At,
    CameraValue::Look,
    CameraValue::Smooth,
    CameraValue::Collide,
    CameraValue::EaseOut,
    CameraValue::Hold,
    CameraValue::FadeNear,
    CameraValue::Target,
    CameraValue::LookAt,
    CameraValue::TurnWith,
    CameraValue::Projection,
    CameraValue::OrthoSize,
    CameraValue::Near,
    CameraValue::Far,
    CameraValue::Viewport,
    CameraValue::Show,
    CameraValue::Order,
    CameraValue::Hide,
    CameraValue::Film(FilmValue::Exposure),
    CameraValue::Film(FilmValue::Tonemap),
    CameraValue::Film(FilmValue::WhiteBalance),
    CameraValue::Film(FilmValue::Tint),
    CameraValue::Film(FilmValue::AutoExposure),
    CameraValue::Film(FilmValue::ExposureMin),
    CameraValue::Film(FilmValue::ExposureMax),
    CameraValue::Film(FilmValue::AdaptUp),
    CameraValue::Film(FilmValue::AdaptDown),
    CameraValue::Film(FilmValue::MeterTarget),
    CameraValue::Film(FilmValue::Bloom),
    CameraValue::Film(FilmValue::BloomRadius),
    CameraValue::Film(FilmValue::CdlSlope),
    CameraValue::Film(FilmValue::CdlOffset),
    CameraValue::Film(FilmValue::CdlPower),
    CameraValue::Film(FilmValue::Contrast),
    CameraValue::Film(FilmValue::Lift),
    CameraValue::Film(FilmValue::Gamma),
    CameraValue::Film(FilmValue::Gain),
    CameraValue::Film(FilmValue::ShadowsTint),
    CameraValue::Film(FilmValue::MidtonesTint),
    CameraValue::Film(FilmValue::HighlightsTint),
    CameraValue::Film(FilmValue::ShadowsEnd),
    CameraValue::Film(FilmValue::HighlightsStart),
    CameraValue::Film(FilmValue::SplitShadows),
    CameraValue::Film(FilmValue::SplitHighlights),
    CameraValue::Film(FilmValue::SplitBalance),
    CameraValue::Film(FilmValue::Saturation),
    CameraValue::Film(FilmValue::Dither),
    CameraValue::Film(FilmValue::Vignette),
    CameraValue::Film(FilmValue::VignetteSmoothness),
    CameraValue::Film(FilmValue::VignetteRoundness),
    CameraValue::Film(FilmValue::VignetteCenter),
    CameraValue::Film(FilmValue::NaturalVignette),
    CameraValue::Film(FilmValue::ChromaticAberration),
    CameraValue::Film(FilmValue::Grain),
    CameraValue::Film(FilmValue::GrainResponse),
    CameraValue::Film(FilmValue::GrainSize),
    CameraValue::Film(FilmValue::Distortion),
    CameraValue::Film(FilmValue::DistortionTangential),
    CameraValue::Film(FilmValue::DistortionScale),
    CameraValue::Film(FilmValue::Panini),
    CameraValue::Film(FilmValue::PaniniSqueeze),
    CameraValue::Film(FilmValue::AntiAliasing),
    CameraValue::Film(FilmValue::TaaFeedback),
    CameraValue::Film(FilmValue::TaaSharpen),
    CameraValue::Film(FilmValue::DepthOfField),
    CameraValue::Film(FilmValue::FStop),
    CameraValue::Film(FilmValue::FocusDistance),
    CameraValue::Film(FilmValue::Autofocus),
    CameraValue::Film(FilmValue::AutofocusPoint),
    CameraValue::Film(FilmValue::ApertureBlades),
    CameraValue::Film(FilmValue::BladeRotation),
    CameraValue::Film(FilmValue::MaxBlur),
    CameraValue::Film(FilmValue::DofRings),
    CameraValue::Film(FilmValue::ShutterAngle),
    CameraValue::Film(FilmValue::BlurSamples),
    CameraValue::Film(FilmValue::BlurMaxLength),
    CameraValue::Film(FilmValue::BlurSource),
];

impl CameraValue {
    pub const ALL: [CameraValue; FIRST.len() + RigValue::ALL.len()] = {
        let mut all = [CameraValue::Fov; FIRST.len() + RigValue::ALL.len()];
        let mut i = 0;
        while i < all.len() {
            all[i] = if i < FIRST.len() { FIRST[i] } else { CameraValue::Rig(RigValue::ALL[i - FIRST.len()]) };
            i += 1;
        }
        all
    };

    pub fn name(self) -> &'static str {
        match self {
            CameraValue::Film(f) => return f.name(),
            CameraValue::Rig(r) => return r.name(),
            _ => {}
        }
        let index = CameraValue::ALL.iter().position(|&p| p == self).expect("every property is in ALL");
        [
            "fov",
            "distance",
            "offset",
            "rotate",
            "at",
            "look",
            "smooth",
            "collide",
            "ease-out",
            "hold",
            "fade-near",
            "target",
            "look-at",
            "turn-with",
            "projection",
            "ortho-size",
            "near",
            "far",
            "viewport",
            "show",
            "order",
            "hide",
        ][index]
    }

    pub fn from_name(name: &str) -> Option<CameraValue> {
        CameraValue::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// The values it takes (the same ranges as the camera block's lines).
    pub fn shape(self) -> Shape {
        use CameraValue::*;
        let n = |count, lo, hi| Shape::Numbers { count, lo, hi };
        match self {
            Fov => n(1, 1.0, 170.0),
            Distance => n(1, 0.0, 1000.0),
            Offset => n(3, -100.0, 100.0),
            Rotate => n(3, -360.0, 360.0),
            At | Look => n(3, -100_000.0, 100_000.0),
            // Right, up and back half-lives; one number sets all three ([`CameraValue::one_for_all`]).
            Smooth => n(3, 0.0, 10.0),
            Collide => n(1, 0.0, 10.0),
            EaseOut | Hold => n(1, 0.0, 60.0),
            FadeNear => n(1, 0.0, 100.0),
            Target | LookAt => Shape::Name { many: false },
            TurnWith | Show => Shape::Switch,
            Projection => Shape::Word(&["perspective", "orthographic"]),
            OrthoSize | Far => n(1, 0.01, 100_000.0),
            Near => n(1, 0.001, 1000.0),
            Viewport => n(4, 0.0, 1.0),
            Order => n(1, -1_000_000.0, 1_000_000.0),
            Hide => Shape::Name { many: true },
            Film(f) => f.shape(),
            Rig(r) => r.shape(),
        }
    }

    /// Whether one number stands for all of its numbers (`smooth 0.3` is
    /// `smooth 0.3 0.3 0.3`, and is written back as one).
    pub fn one_for_all(self) -> bool {
        self == CameraValue::Smooth
    }

    /// How its value is written, for messages.
    fn form(self) -> String {
        if let CameraValue::Rig(r) = self {
            return r.form().to_string();
        }
        match self.shape() {
            Shape::Numbers { count: 1, lo, hi } => format!("{} N (from {lo} to {hi})", self.name()),
            Shape::Numbers { count: 3, lo, hi } if self.one_for_all() => {
                format!("{} N or {} X Y Z (each from {lo} to {hi})", self.name(), self.name())
            }
            Shape::Numbers { count: 3, lo, hi } => format!("{} X Y Z (each from {lo} to {hi})", self.name()),
            Shape::Numbers { lo, hi, .. } => format!("{} X Y WIDTH HEIGHT (each from {lo} to {hi})", self.name()),
            Shape::Name { many: false } => format!("{} NAME", self.name()),
            Shape::Name { many: true } => format!("{} NAME...", self.name()),
            Shape::Word(words) => format!("{} {}", self.name(), words.join(" or ")),
            Shape::Switch => format!("{} on or {} off", self.name(), self.name()),
        }
    }

    /// How many numbers it holds (0 for a name or a switch).
    pub fn count(self) -> usize {
        match self.shape() {
            Shape::Numbers { count, .. } => count,
            _ => 0,
        }
    }

    /// The text of its values, as `set` writes them.
    pub fn text(self, value: &Value) -> String {
        match value {
            Value::Numbers(v) if self.one_for_all() && v[..self.count()].iter().all(|n| *n == v[0]) => {
                format!("{}", v[0])
            }
            Value::Numbers(v) => v[..self.count()].iter().map(|n| format!("{n}")).collect::<Vec<_>>().join(" "),
            Value::Name(name) => name.clone(),
            Value::Switch(on) => (if *on { "on" } else { "off" }).into(),
        }
    }

    /// Reads its value from `words`, each number checked against its range.
    pub fn read(self, words: &[&str]) -> Result<Value, Wrong> {
        self.read_checked(words, true)
    }

    /// Reads its value from `words`; numbers checked against its range only if `ranged`
    /// (an amount to add may be anything; the sum is kept in range).
    pub fn read_checked(self, words: &[&str], ranged: bool) -> Result<Value, Wrong> {
        let bad = || wrong("syntax", format!("{} needs other values", self.name()), format!("write {}", self.form()));
        match self.shape() {
            Shape::Numbers { count, lo, hi } => {
                let one = self.one_for_all() && words.len() == 1;
                if words.len() != count && !one {
                    return Err(bad());
                }
                let mut v = [0.0; 4];
                let words: Vec<&str> = if one { vec![words[0]; count] } else { words.to_vec() };
                for (slot, w) in v.iter_mut().zip(&words) {
                    let n = w.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(bad)?;
                    if ranged && !(lo..=hi).contains(&n) {
                        let what = format!("{} {w} is out of range", self.name());
                        return Err(wrong("out_of_range", what, format!("use {lo} to {hi}")));
                    }
                    *slot = n;
                }
                Ok(Value::Numbers(v))
            }
            Shape::Name { .. } if !words.is_empty() => Ok(Value::Name(words.join(" "))),
            Shape::Word(list) if words.len() == 1 => match list.iter().find(|w| w.eq_ignore_ascii_case(words[0])) {
                Some(w) => Ok(Value::Name(w.to_string())),
                None => Err(bad()),
            },
            Shape::Switch if words.len() == 1 && words[0].eq_ignore_ascii_case("on") => Ok(Value::Switch(true)),
            Shape::Switch if words.len() == 1 && words[0].eq_ignore_ascii_case("off") => Ok(Value::Switch(false)),
            _ => Err(bad()),
        }
    }
}

impl Command {
    /// The word it starts with.
    pub fn keyword(&self) -> &'static str {
        match self {
            Command::Set { .. } => "set",
            Command::Add { .. } => "add",
            Command::PlayTrack(_) => "play-track",
            Command::StopTrack(_) => "stop-track",
            Command::SetObject { .. } => "set",
            Command::AddObject { .. } => "add",
            Command::SetScene { .. } => "set",
            Command::AddScene { .. } => "add",
            Command::SetNoise { .. } => "set",
            Command::AddNoise { .. } => "add",
            Command::Spawn { .. } => "spawn",
            Command::Destroy(_) => "destroy",
            Command::Attach { .. } => "attach",
            Command::Detach(_) => "detach",
            Command::Start(_) => "start",
            Command::Stop(_) => "stop",
            Command::UseCamera(_) => "use-camera",
            Command::Emit(_) => "emit",
            Command::LoadScene(_) => "load-scene",
            Command::RestartScene => "restart-scene",
            Command::SetValue { .. } => "set",
            Command::SetPlayer { .. } => "set",
            Command::AddPlayer { .. } => "add",
            Command::Bind(_) => "bind",
            Command::Unbind(_) => "unbind",
            Command::StartTimer { .. } => "start-timer",
            Command::StopTimer(_) => "stop-timer",
            Command::PlaySound(_) => "play-sound",
            Command::StopSound { .. } => "stop-sound",
            Command::SetBus { .. } => "set",
            Command::AddBus { .. } => "add",
        }
    }

    /// The camera it changes, if any.
    pub fn camera(&self) -> Option<&str> {
        match self {
            Command::Set { kind: Kind::Camera, name, .. } | Command::Add { kind: Kind::Camera, name, .. } => Some(name),
            _ => None,
        }
    }

    /// The track it starts or stops, if any.
    pub fn track(&self) -> Option<&str> {
        match self {
            Command::PlayTrack(t) | Command::StopTrack(t) => Some(t),
            _ => None,
        }
    }

    /// The object its value names (`set camera C target NAME`, `look-at NAME`), if any.
    pub fn object(&self) -> Option<&str> {
        match self {
            Command::Set { prop: CameraValue::Target | CameraValue::LookAt, value: Value::Name(name), .. }
                if !name.eq_ignore_ascii_case("player") =>
            {
                Some(name)
            }
            Command::Set { prop: CameraValue::Rig(RigValue::Confine), value: Value::Name(name), .. }
                if !name.eq_ignore_ascii_case("none") =>
            {
                Some(name)
            }
            Command::Add { from: Some((name, ..)), .. } | Command::AddNoise { from: Some((name, ..)), .. } => {
                Some(name)
            }
            _ => None,
        }
    }

    /// Reads a command: its keyword (any case) and the words after it.
    pub fn parse(keyword: &str, args: &[&str]) -> Result<Command, Wrong> {
        let keyword = keyword.to_ascii_lowercase();
        let one_name = |what: &str| match args {
            [name] => Ok(name.to_string()),
            _ => Err(wrong("syntax", format!("{what} needs one track name"), format!("write {what} NAME"))),
        };
        match keyword.as_str() {
            "play-track" => return one_name("play-track").map(Command::PlayTrack),
            "stop-track" => return one_name("stop-track").map(Command::StopTrack),
            "set" | "add" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("object")) => {
                return super::object_command::set_or_add(&keyword, &args[1..]);
            }
            "set" | "add" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("bus")) => {
                return super::sound_command::bus(&keyword, &args[1..]);
            }
            "play-sound" => return super::sound_command::play(args),
            "stop-sound" => return super::sound_command::stop(args),
            "set" | "add" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("scene")) => {
                return super::scene_command::set_or_add(&keyword, &args[1..]);
            }
            "set" | "add" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("player")) => {
                let (prop, value) = super::player_command::read(&keyword, &args[1..])?;
                return Ok(match value {
                    PlayerSet::Numbers(amount) if keyword == "add" => Command::AddPlayer { prop, amount },
                    value => Command::SetPlayer { prop, value },
                });
            }
            "set" | "add" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("noise")) => {
                return super::noise_command::set_or_add(&keyword, &args[1..]);
            }
            "set" if args.first().is_some_and(|t| t.eq_ignore_ascii_case("value")) => {
                let [_, name, text @ ..] = args else {
                    return Err(wrong("syntax", "set value needs a name", "write it as set value NAME TEXT"));
                };
                let ok = name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                if !ok {
                    let what = format!("'{name}' is not a value name");
                    return Err(wrong("syntax", what, "use letters, digits and _ (at most 64)"));
                }
                return Ok(Command::SetValue { name: name.to_string(), text: text.join(" ") });
            }
            "set" | "add" => {}
            "spawn" | "destroy" | "attach" | "detach" | "start" | "stop" | "use-camera" | "emit" => {
                return super::object_command::parse(&keyword, args);
            }
            "load-scene" if args.is_empty() => {
                let fix = "write it as load-scene NAME (the scene file, relative to this one's folder)";
                return Err(wrong("syntax", "load-scene needs a scene", fix));
            }
            "load-scene" => return Ok(Command::LoadScene(args.join(" "))),
            "bind" => return super::bind::Binding::parse(args).map(|b| Command::Bind(Box::new(b))),
            "unbind" => return super::bind::Unbind::parse(args).map(Command::Unbind),
            "restart-scene" if args.is_empty() => return Ok(Command::RestartScene),
            "restart-scene" => {
                return Err(wrong("syntax", "restart-scene takes nothing after it", "write it as restart-scene"))
            }
            "start-timer" => {
                let form = "write it as start-timer NAME SECONDS [repeat]";
                let (name, seconds, repeat) = match args {
                    [name, seconds] => (name, seconds, false),
                    [name, seconds, r] if r.eq_ignore_ascii_case("repeat") => (name, seconds, true),
                    _ => return Err(wrong("syntax", "start-timer needs a name and seconds", form)),
                };
                let seconds = seconds
                    .parse::<f32>()
                    .ok()
                    .filter(|s| s.is_finite())
                    .ok_or_else(|| wrong("syntax", format!("'{seconds}' is not a number of seconds"), form))?;
                if !(seconds > 0.0 && seconds <= MAX_TIMER) {
                    let what = format!("start-timer {seconds} is out of range");
                    return Err(wrong("out_of_range", what, format!("use above 0, up to {MAX_TIMER} seconds")));
                }
                return Ok(Command::StartTimer { name: name.to_string(), seconds, repeat });
            }
            "stop-timer" => match args {
                [name] => return Ok(Command::StopTimer(name.to_string())),
                _ => return Err(wrong("syntax", "stop-timer needs one timer name", "write it as stop-timer NAME")),
            },
            other => {
                let what = format!("'{other}' is not a command");
                return Err(wrong("syntax", what, format!("start with one of: {}", KEYWORDS.join(", "))));
            }
        }
        let usage = format!(
            "write {keyword} camera|object NAME PROPERTY VALUE...{} (or {keyword} scene PROPERTY VALUE...)",
            if keyword == "set" { " [SECONDS]" } else { "" }
        );
        let [thing, name, prop, rest @ ..] = args else {
            return Err(wrong("syntax", format!("this {keyword} line doesn't read"), usage));
        };
        let kind = Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(thing));
        let Some(kind) = kind else {
            let what =
                format!("{keyword} can change a camera, an object, a noise, the scene or the player, not '{thing}'");
            return Err(wrong("syntax", what, usage));
        };
        let names: Vec<&str> = CameraValue::ALL.iter().map(|p| p.name()).collect();
        let prop = CameraValue::from_name(prop).ok_or_else(|| {
            let fix = match crate::scene_file::CameraProp::closest(prop) {
                Some(k) => format!("did you mean {k}? (properties: {})", names.join(", ")),
                None => format!("use {}", names.join(", ")),
            };
            wrong("unknown_property", format!("a camera has no property '{prop}'"), fix)
        })?;
        let name = name.to_string();
        if keyword == "add" {
            let (rest, from) = match rest.iter().position(|w| w.eq_ignore_ascii_case("from")) {
                Some(at) => (&rest[..at], Some(falloff(&rest[at + 1..])?)),
                None => (rest, None),
            };
            // Amounts may be negative or past the range: only their sum is kept in range.
            let Value::Numbers(amount) = prop.read_checked(rest, false)? else {
                let what = format!("add needs a number property, and {} isn't one", prop.name());
                return Err(wrong("syntax", what, "use set for names and on/off"));
            };
            return Ok(Command::Add { kind, name, prop, amount, from });
        }
        // A number property may end with SECONDS and then an EASE word.
        let (rest, ease) = match rest {
            [v @ .., s, e] if prop.count() > 0 && s.parse::<f32>().is_ok() && Ease::from_name(e).is_some() => {
                (&rest[..v.len() + 1], Ease::from_name(e))
            }
            _ => (rest, None),
        };
        let count = prop.count();
        let given = if prop.one_for_all() && matches!(rest.len(), 1 | 2) { 1 } else { count };
        let (value, seconds) = match rest.len() {
            n if count > 0 && n == given + 1 => (&rest[..given], Some(rest[given])),
            _ => (rest, None),
        };
        let value = prop.read(value)?;
        let seconds = match seconds {
            None => 0.0,
            Some(s) => s.parse::<f32>().ok().filter(|s| (0.0..=MAX_SECONDS).contains(s)).ok_or_else(|| {
                wrong("out_of_range", format!("'{s}' is not a blend time"), format!("use 0 to {MAX_SECONDS} seconds"))
            })?,
        };
        if ease.is_some() && seconds == 0.0 {
            let what = format!("'{}' eases a blend, but this set has no SECONDS", ease.map_or("", |e| e.name()));
            return Err(wrong("syntax", what, "write SECONDS before the ease, or drop the ease"));
        }
        Ok(Command::Set { kind, name, prop, value, seconds, ease })
    }

    /// Reads a whole line ("set camera follow fov 40 0.5").
    pub fn parse_line(line: &str) -> Result<Command, Wrong> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((keyword, args)) = words.split_first() else {
            return Err(wrong("syntax", "the command is empty", format!("start with one of: {}", KEYWORDS.join(", "))));
        };
        Command::parse(keyword, args)
    }
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Command::Set { kind, name, prop, value, seconds, ease } => {
                write!(f, "set {} {name} {} {}", kind.name(), prop.name(), prop.text(value))?;
                if *seconds != 0.0 {
                    write!(f, " {seconds}")?;
                }
                if let Some(e) = ease.filter(|_| *seconds != 0.0) {
                    write!(f, " {}", e.name())?;
                }
                Ok(())
            }
            Command::Add { kind, name, prop, amount, from } => {
                write!(f, "add {} {name} {} {}", kind.name(), prop.name(), prop.text(&Value::Numbers(*amount)))?;
                if let Some((object, inner, outer)) = from {
                    write!(f, " from {object} {inner} {outer}")?;
                }
                Ok(())
            }
            Command::PlayTrack(t) => write!(f, "play-track {t}"),
            Command::StopTrack(t) => write!(f, "stop-track {t}"),
            Command::LoadScene(name) => write!(f, "load-scene {name}"),
            Command::RestartScene => write!(f, "restart-scene"),
            Command::SetValue { name, text } if text.is_empty() => write!(f, "set value {name}"),
            Command::SetValue { name, text } => write!(f, "set value {name} {text}"),
            Command::StartTimer { name, seconds, repeat } => {
                write!(f, "start-timer {name} {seconds}{}", if *repeat { " repeat" } else { "" })
            }
            Command::StopTimer(name) => write!(f, "stop-timer {name}"),
            Command::SetScene { .. } | Command::AddScene { .. } => super::scene_command::write(self, f),
            Command::SetPlayer { prop, value } => write!(f, "set player {}", super::player_command::text(*prop, value)),
            Command::AddPlayer { prop, amount } => {
                let text = super::player_command::text(*prop, &PlayerSet::Numbers(*amount));
                write!(f, "add player {text}")
            }
            Command::Bind(b) => write!(f, "bind {}", b.text()),
            Command::Unbind(u) => write!(f, "unbind {}", u.text()),
            Command::SetNoise { .. } | Command::AddNoise { .. } => super::noise_command::write(self, f),
            Command::PlaySound(_) | Command::StopSound { .. } | Command::SetBus { .. } | Command::AddBus { .. } => {
                super::sound_command::write(self, f)
            }
            other => super::object_command::write(other, f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_reads_and_writes_back() {
        for line in [
            "set camera follow fov 40 0.5",
            "set camera follow fov 40",
            "set camera follow offset -0.5 1.6 0 0.25",
            "set camera ride target cart",
            "set camera ride target player",
            "set camera ride turn-with off",
            "add camera follow distance -0.5",
            "add camera follow rotate 0 0 2.5",
            "set camera map projection orthographic",
            "set camera map ortho-size 40 1.5",
            "set camera map near 0.5",
            "set camera map far 200 2",
            "set camera map viewport 0.7 0 0.3 0.3 0.5",
            "set camera map show on",
            "set camera map order 2",
            "set camera map hide roof plants",
            "add camera map ortho-size -5",
            "play-track sweep",
            "stop-track sweep",
            "load-scene rooms/cellar",
            "load-scene my room.scene",
            "restart-scene",
            "set value picked 3",
            "set value title Hello there",
            "set value title",
            "bind e move jump",
            "bind mouse-left set scene fog-density 0.1",
            "unbind space",
            "unbind move jump",
            "start-timer wave 30 repeat",
            "start-timer fuse 2.5",
            "stop-timer wave",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
        let set = Command::parse_line("SET camera f FOV 40 0.5").unwrap();
        assert_eq!(
            set,
            Command::Set {
                kind: Kind::Camera,
                name: "f".into(),
                prop: CameraValue::Fov,
                value: Value::numbers(&[40.0]),
                seconds: 0.5,
                ease: None
            }
        );
        for line in [
            "set camera follow fov 40 0.5 in-out",
            "set camera follow smooth 0.3",
            "set camera follow smooth 0.3 0.5",
            "set camera follow smooth 0.1 0.8 0.2 0.5 out",
            "add camera follow smooth 0.1",
            "add camera follow fov 5 from big barrel 2 12",
            "set camera follow lens-shift 0 0.1",
            "set noise hit amount 1",
            "set noise hit scale 2 2 8 0.5 out",
            "add noise hit amount 0.6 from big barrel 2 12",
        ] {
            let c = Command::parse_line(line).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(c.to_string(), line);
        }
        let one = Command::parse_line("set camera f smooth 0.3 0.5").unwrap();
        assert!(matches!(one, Command::Set { value: Value::Numbers([0.3, 0.3, 0.3, 0.0]), seconds: 0.5, .. }));
        assert_eq!(Command::parse_line("set camera c look-at statue").unwrap().object(), Some("statue"));
        assert_eq!(Command::parse_line("set camera c target player").unwrap().object(), None);
        assert_eq!(Command::parse_line("set camera c hide roof").unwrap().object(), None, "a layer, not an object");
        let ortho = Command::parse_line("set camera c projection ORTHOGRAPHIC").unwrap();
        assert_eq!(ortho.to_string(), "set camera c projection orthographic", "saved as its own word");
    }

    #[test]
    fn every_mistake_says_what_and_how_to_fix_it() {
        for (line, kind) in [
            ("set camera", "syntax"),
            ("set light sun fov 40", "syntax"),
            ("set camera c zoom 2", "unknown_property"),
            ("set camera c fov 200", "out_of_range"),
            ("set camera c fov 40 -1", "out_of_range"),
            ("set camera c fov 40 0 in", "syntax"),
            ("set camera c smooth 11", "out_of_range"),
            ("add camera c fov 5 from barrel 12 2", "out_of_range"),
            ("add camera c fov 5 from 2 12", "syntax"),
            ("add camera c fov 5 from barrel", "syntax"),
            ("set noise hit loudness 1", "unknown_property"),
            ("set camera c smooth 1 2 3 4 5", "syntax"),
            ("set camera c fov x", "syntax"),
            ("set camera c offset 1 2", "syntax"),
            ("set camera c turn-with maybe", "syntax"),
            ("add camera c target cart", "syntax"),
            ("set camera c projection fisheye", "syntax"),
            ("set camera c viewport 0 0 2 1", "out_of_range"),
            ("set camera c viewport 0 0 1", "syntax"),
            ("set camera c near 0", "out_of_range"),
            ("add camera c show on", "syntax"),
            ("play-track", "syntax"),
            ("jump camera c fov 3", "syntax"),
            ("load-scene", "syntax"),
            ("restart-scene now", "syntax"),
            ("set value", "syntax"),
            ("set value a.b 1", "syntax"),
            ("start-timer wave", "syntax"),
            ("start-timer wave soon", "syntax"),
            ("start-timer wave 0", "out_of_range"),
            ("start-timer wave 4000", "out_of_range"),
            ("start-timer wave 3 again", "syntax"),
            ("stop-timer", "syntax"),
            ("stop-timer a b", "syntax"),
        ] {
            let (k, what, fix) = Command::parse_line(line).unwrap_err();
            assert_eq!(k, kind, "{line}: {what}");
            assert!(!what.is_empty() && !fix.is_empty(), "{line}");
        }
    }
}
