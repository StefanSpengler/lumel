//! The game around the world, as scripts see it and ask of it: the UI, the
//! sounds and buses, and the player settings all belong to whoever steps the
//! game (`ui_run::Session` in the binary, for the window, `play` and
//! `listen`), not to the world.
//!
//! # How it works
//!
//! Before each step the stepper hands the game an [`Outside`]: what it
//! shows and plays now. Scripts read that (`get_ui`, `get_sound`,
//! `get_bus`, `get_setting`) and ask for changes, which the game queues as
//! [`Ask`]s and also writes into its [`Outside`] at once, so a script reads
//! back what it just set. The stepper takes the asks (the ones a scene made
//! as it loaded at the next step's start, the step's after it;
//! [`Game::take_asks`]) and carries them out the way the UI's own actions
//! do, so a script's `set_ui("map", "shown", true)` and a button's `show
//! map` are one path. A step drops what the last step asked and nobody took
//! (headless commands step the game without a stepper), so nothing piles
//! up; what a binding or a UI command asked just before it stays to be taken. Asks
//! are checked when made (an unknown element, cue or setting is an error at
//! the script's line) once the stepper has said what exists
//! ([`Outside::known`]). Sound handles are the game's to give
//! ([`Game::new_sound_handle`]), so `play_sound` returns one at once.

use super::Game;
use crate::control::object_value::Ease;
use crate::math::Vec3;
use crate::script::Value;
use std::rc::Rc;

/// Something a script asked of the game around the world.
#[derive(Clone, Debug)]
pub enum Ask {
    /// Start sound `handle` playing `cue`, as `start` says.
    Sound {
        handle: u32,
        cue: String,
        start: crate::sound::Start,
    },
    /// Sound `handle`'s volume goes to `volume` over `seconds` (`stop`: then it ends).
    SoundVolume {
        handle: u32,
        volume: f32,
        seconds: f32,
        ease: Ease,
        stop: bool,
    },
    /// Sound `handle` sounds from `at` from now on.
    SoundAt {
        handle: u32,
        at: Vec3,
    },
    /// A bus's volume (0 to 1) blends there (or by it, `relative`) over `seconds`.
    BusVolume {
        bus: String,
        volume: f32,
        relative: bool,
        seconds: f32,
        ease: Ease,
    },
    BusMuted {
        bus: String,
        muted: bool,
    },
    /// Every playing sound of `cue` fades out over `seconds` and ends (`stop-sound`).
    StopCue {
        cue: String,
        seconds: f32,
    },
    /// A UI action (`show pause`, `text-size +25`).
    Ui(crate::ui::Action),
    /// Element `path` gets the focus (it must be a button on a shown screen).
    Focus(String),
    /// Line `keyword ARGS` goes over element `path`'s own (`quoted`: a label's text).
    UiLine {
        path: String,
        keyword: String,
        args: Vec<String>,
        quoted: Option<String>,
    },
    /// Setting `name` (one of `schema::SETTINGS`) becomes `value` (checked).
    Setting(&'static str, Value),
    Quit,
}

/// One bus of the game's tree as scripts see it.
#[derive(Clone, Debug, PartialEq)]
pub struct BusInfo {
    pub name: String,
    /// The bus above it (`None`: the master).
    pub parent: Option<String>,
    /// 0 to 1.
    pub volume: f32,
    pub muted: bool,
}

impl BusInfo {
    /// A bus under the master at full volume.
    pub fn new(name: &str) -> BusInfo {
        let parent = (name != "master").then(|| "master".to_string());
        BusInfo { name: name.to_string(), parent, volume: 1.0, muted: false }
    }
}

/// A sound scripts can reach, as the stepper last said (its handle, what it plays, whether it still does).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundInfo {
    pub handle: u32,
    pub cue: String,
    /// The bus it plays on, by name.
    pub bus: String,
    pub looping: bool,
    pub pitch: f32,
    pub volume: f32,
    pub at: Option<Vec3>,
    pub playing: bool,
}

/// What a UI file set holds, which changes only when the UI does: every
/// element's path (screens first), the screens, each element's label and
/// the named value each field edits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiInfo {
    pub paths: Vec<String>,
    pub screens: Vec<String>,
    pub labels: Vec<(String, String)>,
    pub fields: Vec<(String, String)>,
}

/// What the game around the world shows and plays now (see the module doc).
#[derive(Clone, Debug)]
pub struct Outside {
    /// The stepper filled it in: elements and cues are known, asks are checked against them.
    pub known: bool,
    pub ui: Rc<UiInfo>,
    /// The shown screens, bottom first.
    pub shown: Vec<String>,
    /// The focused element's path.
    pub focus: Option<String>,
    /// Lines scripts set on elements (`set_ui`): path, keyword, words.
    pub lines: Vec<(String, String, Vec<String>)>,
    /// Every cue a sound may play (the scene's and the UI files').
    pub cues: Vec<String>,
    /// Each cue's own bus and whether it loops (as `cues`), what a sound gets unless it says otherwise.
    pub cue_kinds: Vec<(String, bool)>,
    pub sounds: Vec<SoundInfo>,
    /// The bus tree, master first.
    pub buses: Vec<BusInfo>,
    /// Each setting's value, in `schema::SETTINGS` order (`cursor` is the game's own: unused here).
    pub settings: Vec<Value>,
    /// Where the mouse pointer is, in pixels of the picture, and the ray from
    /// the seen camera through it (from, unit direction); `None` until it moves.
    pub pointer: Option<[f32; 2]>,
    pub ray: Option<(Vec3, Vec3)>,
}

impl Default for Outside {
    fn default() -> Self {
        let mouse = crate::scene_file::Mouse::default();
        let settings = vec![
            Value::Num(crate::ui::TEXT_SIZES.0 as f64),
            Value::Num(100.0),
            Value::Num(mouse.sensitivity as f64),
            Value::Bool(mouse.invert_y),
            Value::Bool(true),
            Value::text("free"),
        ];
        Outside {
            known: false,
            ui: Rc::default(),
            shown: Vec::new(),
            focus: None,
            lines: Vec::new(),
            cues: Vec::new(),
            cue_kinds: Vec::new(),
            sounds: Vec::new(),
            buses: crate::audio::Bus::DEFAULTS.iter().map(|b| BusInfo::new(b)).collect(),
            settings,
            pointer: None,
            ray: None,
        }
    }
}

/// Most asks one step keeps (more is a script error).
pub const MAX_ASKS: usize = 1000;

/// The game's part: the stepper's view and the asks made since it last took them.
#[derive(Clone, Debug, Default)]
pub(super) struct Around {
    pub(super) outside: Outside,
    pub(super) asks: Vec<Ask>,
    /// A script asked where the mouse is: the window sends its moves from then on.
    pub(super) pointer: bool,
    /// The last sound handle given (0: none yet).
    pub(super) handles: u32,
    pub(super) serial: Serial,
    /// How many of `asks` the last step left (dropped as the next begins).
    pub(super) stale: usize,
}

/// Which game this is: each new one has its own, so the stepper sees when
/// the handles start over (a game swapped in without a load).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serial(u64);

impl Default for Serial {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Serial(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Game {
    /// What the game around the world shows and plays now, as scripts see it.
    pub fn outside(&self) -> &Outside {
        &self.around.outside
    }

    /// The stepper says what it shows and plays now (before each step).
    pub fn set_outside(&mut self, outside: Outside) {
        self.around.outside = outside;
    }

    /// What scripts asked since the last call, in order (the stepper does them).
    pub fn take_asks(&mut self) -> Vec<Ask> {
        self.around.stale = 0;
        std::mem::take(&mut self.around.asks)
    }

    /// The step begins: asks the last step made and nobody took are dropped.
    /// Asks made since it ended (a binding's or a UI button's command, which
    /// run before the step) stay for the stepper to take after this one.
    pub(super) fn clear_asks(&mut self) {
        let stale = self.around.stale.min(self.around.asks.len());
        self.around.asks.drain(..stale);
        self.around.stale = 0;
    }

    /// The step ends: what it asked is stale once the next one begins.
    pub(super) fn settle_asks(&mut self) {
        self.around.stale = self.around.asks.len();
    }

    /// Which game this is (its sound handles are its own).
    pub fn serial(&self) -> Serial {
        self.around.serial
    }

    /// A new sound handle (a script's sound, or the music: the stepper asks for that one).
    pub fn new_sound_handle(&mut self) -> u32 {
        self.around.handles += 1;
        self.around.handles
    }

    /// Whether a script asked where the mouse is (`mouse`, `mouse_ray`): the
    /// window then puts the pointer's moves into the step's input, as menus get them.
    pub fn wants_pointer(&self) -> bool {
        self.around.pointer
    }

    /// Whether the scene runs scripts (then the stepper tells it what is around it each step).
    pub fn has_scripts(&self) -> bool {
        self.scripts.is_some()
    }

    /// The UI did something (`what` and `path` as the step reports it: `pressed menu/play`,
    /// `drag map/pin 4 -2`): `ui(what, path, data)` for the scripts that hear it, at the next drain.
    pub fn ui_event(&mut self, what: &str, path: &str, data: Value) {
        if self.waits_for("ui") {
            let args = vec![Value::text(what), Value::text(path), data];
            self.emit_with(super::rules::EventKind::Ui, None, None, super::rules::Args(args));
        }
    }

    /// A text field `path` changed the named value `name` to `text`: `value_changed` for the scripts that hear it.
    pub fn value_changed(&mut self, name: &str, text: &str, path: &str) {
        if self.waits_for("value_changed") {
            let args = vec![Value::text(name), Value::text(text), Value::text(path)];
            self.emit_with(super::rules::EventKind::ValueChanged, None, None, super::rules::Args(args));
        }
    }

    /// Queues `ask` for the stepper.
    pub(super) fn ask_outside(&mut self, ask: Ask) -> Result<(), String> {
        if self.around.asks.len() >= MAX_ASKS {
            return Err(format!("more than {MAX_ASKS} sound, UI and setting asks in one step"));
        }
        self.around.asks.push(ask);
        Ok(())
    }
}
