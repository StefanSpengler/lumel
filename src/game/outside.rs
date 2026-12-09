//! The game around the world, as scripts see it and ask of it: the UI's
//! screens and focus, the sound (music, bus volumes, cues) and the player
//! settings all belong to whoever steps the game (`ui_run::Session` in the
//! binary, for the window, `play` and `listen`), not to the world.
//!
//! # How it works
//!
//! Before each step the stepper hands the game an [`Outside`]: what it
//! shows and plays now. Scripts read that (`shown`, `music`, `get_volume`,
//! `get_setting`) and ask for changes, which the game queues as [`Ask`]s
//! and also writes into its [`Outside`] at once, so a script reads back
//! what it just set. The stepper takes the asks after the step
//! ([`Game::take_asks`]) and carries them out the way the UI's own actions
//! do, so a script's `show("map")` and a button's `show map` are one path.
//! A step clears what the last left untaken (headless commands step the
//! game without a stepper), so nothing piles up. Asks are checked when made
//! (an unknown screen, cue or setting is an error at the script's line)
//! once the stepper has said what exists ([`Outside::known`]).

use super::Game;
use crate::audio::Bus;
use crate::control::object_value::Ease;
use crate::math::Vec3;
use crate::script::Value;

/// Something a script asked of the game around the world.
#[derive(Clone, Debug)]
pub enum Ask {
    /// Play cue `cue` once (at a point: heard from there).
    Sound {
        cue: String,
        at: Option<Vec3>,
    },
    StopSound(String),
    /// The music becomes `cue` ("" for none).
    Music(String),
    Volume {
        bus: Bus,
        percent: f32,
        seconds: f32,
        ease: Ease,
    },
    /// A UI action (`show pause`, `text-size +25`).
    Ui(crate::ui::Action),
    /// The focus goes to this button.
    Focus(String),
    /// Setting `name` (one of `schema::SETTINGS`) becomes `value` (checked).
    Setting(&'static str, Value),
    Quit,
}

/// What the game around the world shows and plays now (see the module doc).
#[derive(Clone, Debug)]
pub struct Outside {
    /// The stepper filled it in: screens and cues are known, asks are checked against them.
    pub known: bool,
    /// Every UI screen's name, and the shown ones, bottom first.
    pub screens: Vec<String>,
    pub shown: Vec<String>,
    /// The focused button's path.
    pub focus: Option<String>,
    /// Every cue a script may play (the scene's and the UI files').
    pub cues: Vec<String>,
    /// The music's cue ("" for none).
    pub music: String,
    /// Bus volumes in percent, by [`Bus::index`].
    pub volumes: [f32; 4],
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
            Value::Bool(true),
            Value::text("free"),
        ];
        Outside {
            known: false,
            screens: Vec::new(),
            shown: Vec::new(),
            focus: None,
            cues: Vec::new(),
            music: String::new(),
            volumes: [100.0; 4],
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
        std::mem::take(&mut self.around.asks)
    }

    /// The step begins: asks the last step left untaken are dropped.
    pub(super) fn clear_asks(&mut self) {
        self.around.asks.clear();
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
        if self.rules.wants.ui {
            let args = vec![Value::text(what), Value::text(path), data];
            self.emit_with(super::rules::EventKind::Ui, None, None, super::rules::Args(args));
        }
    }

    /// A text field `path` changed the named value `name` to `text`: `value_changed` for the scripts that hear it.
    pub fn value_changed(&mut self, name: &str, text: &str, path: &str) {
        if self.rules.wants.value_changed {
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
