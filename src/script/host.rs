//! The only way a script reaches the world: the [`Host`] trait (what a
//! running script can ask and change) and the [`Schema`] trait (the names
//! the static check knows: object properties and their types, events and
//! the values they hand a handler, ease names). The game implements both
//! for the real world; tests use [`crate::script::fake::FakeWorld`].
//!
//! The names mirror the world's commands: `set object NAME PROP VALUE
//! SECONDS EASE` is `set(obj, "prop", value, seconds, "ease")`, and spawn,
//! destroy, attach and detach are the same words. [`SCHEMA`] is the game's
//! own list (`game::schema`: the property table, the world's events, the
//! eases and keys); `lumel check FILE.script`, `lumel help script` and the
//! running game all use it. Any command line (`control::command`: `set
//! camera ...`, `play-track`, the object commands) goes through
//! [`Host::run`], and the check reads a literal one with the same parser.
//! `held` and `pressed` take the key names `bind` lines use (`control::bind`).
//! What lies around the world (sound, the UI, timers, tracks, the score,
//! settings, bindings) is one [`Ask`] or [`Query`] through [`Host::act`] and
//! [`Host::query`], each the twin of a command word or UI action.

use super::value::Value;
pub use crate::game::schema::{WorldSchema, SCHEMA};

/// An object in the world, opaque to scripts (the game packs its slot and
/// generation into it). Equal ids are the same object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(pub u64);

/// The static type of a value, for the check and for property tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// Not known until it runs.
    Any,
    Nil,
    Bool,
    Number,
    Text,
    Vec,
    List,
    Map,
    Object,
    Function,
}

impl Type {
    /// The word scripts and messages use (`type(x)` returns it).
    pub fn name(self) -> &'static str {
        match self {
            Type::Any => "value",
            Type::Nil => "nil",
            Type::Bool => "bool",
            Type::Number => "number",
            Type::Text => "text",
            Type::Vec => "vec",
            Type::List => "list",
            Type::Map => "map",
            Type::Object => "object",
            Type::Function => "function",
        }
    }
}

/// An object property as the schema knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Property {
    pub ty: Type,
    /// False for properties only the engine changes (a script may read them).
    pub writable: bool,
}

/// One value an event hands its handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param<'a> {
    pub name: &'a str,
    pub ty: Type,
}

/// Where `spawn` puts the copy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Point([f64; 3]),
    /// At this object's position.
    Object(ObjectId),
}

/// Which input question `held` and `pressed` ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// Down during this step.
    Held,
    /// Went down in this step.
    Pressed,
    /// Went up in this step.
    Released,
}

/// A table of the game around the world: things of one kind, each named (a
/// sound by its handle), each with the same properties, read with
/// `get_T(WHICH, PROPERTY)`, changed with `set_T(WHICH, PROPERTY, VALUE[,
/// SECONDS[, EASE]])`, listed with `T_names()` (`script::game_api`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Sound,
    Bus,
    Ui,
    Timer,
    Track,
}

impl Table {
    pub const ALL: [Table; 5] = [Table::Sound, Table::Bus, Table::Ui, Table::Timer, Table::Track];

    /// Its word in the built-ins' names (`get_sound`, `bus_names`).
    pub fn name(self) -> &'static str {
        ["sound", "bus", "ui", "timer", "track"][self as usize]
    }

    /// One of its things, in messages ("a UI element has no property ...").
    pub fn noun(self) -> &'static str {
        ["sound", "bus", "UI element", "timer", "track"][self as usize]
    }

    /// Its properties ([`Table::Ui`]: the ones every element has; any line
    /// of its .ui file may be set too, `Schema::ui_property`).
    pub fn props(self) -> &'static [TableProp] {
        match self {
            Table::Sound => &SOUND_PROPS,
            Table::Bus => &BUS_PROPS,
            Table::Ui => &UI_PROPS,
            Table::Timer => &TIMER_PROPS,
            Table::Track => &TRACK_PROPS,
        }
    }

    /// Property `name` of this table.
    pub fn prop(self, name: &str) -> Option<&'static TableProp> {
        self.props().iter().find(|p| p.name == name)
    }
}

/// One property of a [`Table`]: its name, its value's type, whether
/// `set_T` changes it, whether it blends over SECONDS, and what it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableProp {
    pub name: &'static str,
    pub ty: Type,
    pub set: bool,
    pub blends: bool,
    pub meaning: &'static str,
}

const fn tp(name: &'static str, ty: Type, set: bool, blends: bool, meaning: &'static str) -> TableProp {
    TableProp { name, ty, set, blends, meaning }
}

/// A sound's properties (its handle from `play_sound`).
pub const SOUND_PROPS: [TableProp; 6] = [
    tp("volume", Type::Number, true, true, "times the cue's own volume, 0 to 4"),
    tp("at", Type::Any, true, false, "where it sounds from (vec; nil: at the listener)"),
    tp("cue", Type::Text, false, false, "the cue it plays"),
    tp("bus", Type::Text, false, false, "the bus it plays on"),
    tp("loop", Type::Bool, false, false, "whether it starts again at its end"),
    tp("pitch", Type::Number, false, false, "times the cue's own pitch"),
];

/// A bus's properties (`bus_names()`: master, music, effects, ui and the game's own `bus` lines).
pub const BUS_PROPS: [TableProp; 4] = [
    tp("volume", Type::Number, true, true, "0 to 1, times every bus above it"),
    tp("muted", Type::Bool, true, false, "silent while true; its volume stays"),
    tp("parent", Type::Any, false, false, "the bus above it (nil for master)"),
    tp("sounds", Type::List, false, false, "the handles of the sounds playing on it (the scene's music too)"),
];

/// What every UI element has; any line its .ui file may hold can be set too.
pub const UI_PROPS: [TableProp; 4] = [
    tp("shown", Type::Bool, true, false, "a screen: whether it is shown (on top when shown)"),
    tp("focused", Type::Bool, true, false, "a button: whether it has the focus (its screen shown)"),
    tp("text", Type::Text, true, false, "its label's text"),
    tp("value", Type::Any, true, false, "a field: the named value it edits"),
];

/// A timer's properties (`start_timer` makes one).
pub const TIMER_PROPS: [TableProp; 4] = [
    tp("left", Type::Any, true, false, "seconds until it fires next (nil: not running)"),
    tp("running", Type::Bool, false, false, "whether it will fire"),
    tp("every", Type::Number, true, false, "seconds between firings"),
    tp("repeat", Type::Bool, true, false, "whether it fires again after firing"),
];

/// A track's properties (the scene's `track` blocks).
pub const TRACK_PROPS: [TableProp; 4] = [
    tp("playing", Type::Bool, false, false, "whether it plays (play_track, stop_track)"),
    tp("time", Type::Number, true, false, "seconds into it"),
    tp("speed", Type::Number, true, false, "how fast it plays, 0 to 10 (1: as written)"),
    tp("length", Type::Number, false, false, "its last key's time in seconds"),
];

/// `play_sound`'s options: where, which bus, looping, volume, pitch, a fade in, where in the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundOptions {
    pub at: Option<[f64; 3]>,
    pub bus: Option<std::rc::Rc<str>>,
    pub looping: Option<bool>,
    pub volume: f64,
    pub pitch: f64,
    pub fade: f64,
    pub start: f64,
}

impl Default for SoundOptions {
    fn default() -> Self {
        SoundOptions { at: None, bus: None, looping: None, volume: 1.0, pitch: 1.0, fade: 0.0, start: 0.0 }
    }
}

/// Something a script asks of the game around the world (`script::game_api`,
/// `script::input_api`): sound, the UI, timers, tracks, settings, keys.
/// Each mirrors a command word or a UI action where one exists.
#[derive(Clone, Debug)]
pub enum Ask<'a> {
    /// Starts sound `handle` playing cue `cue` (`play_sound`; the host gives the handle).
    Sound {
        handle: f64,
        cue: &'a str,
        options: SoundOptions,
    },
    /// Sound `handle` fades out over `seconds` (0: at once) and ends.
    StopSound {
        handle: f64,
        seconds: f64,
    },
    /// `set_T(which, prop, value, seconds, ease)` on table `table`.
    Set {
        table: Table,
        which: &'a Value,
        prop: &'a str,
        value: &'a Value,
        seconds: f64,
        ease: &'a str,
    },
    /// A UI action, as a UI file's `on` line writes it (`show pause`, `text-size +25`).
    Ui(&'a str),
    /// Timer `name` fires in `seconds` (again every `seconds` if `repeat`), sending `timer`.
    Timer {
        name: &'a str,
        seconds: f64,
        repeat: bool,
    },
    StopTimer(&'a str),
    /// The track `name` starts from its beginning (`play`) or stops where it is.
    Track {
        name: &'a str,
        play: bool,
    },
    /// The named value `name` carries over to every scene loaded after this one.
    Keep(&'a str),
    /// A player setting (`text_size`, `shadows`...) becomes `value`.
    Setting {
        name: &'a str,
        value: &'a Value,
    },
    /// The game ends (as the UI's `quit`).
    Quit,
    /// Key `key` runs `action` (a `bind` line's action); an empty action takes its bindings away.
    Bind {
        key: &'a str,
        action: &'a str,
    },
    /// The script hears `key` and its default job stays (W still walks).
    Watch(&'a str),
    /// A line from `from` to `to` in `color` (0 to 1 each), drawn over the picture for this step.
    Line {
        from: [f64; 3],
        to: [f64; 3],
        color: [f64; 3],
    },
    /// A label with `text` at `at`, drawn over the picture for this step.
    Label {
        at: [f64; 3],
        text: &'a str,
    },
}

/// Something a script asks about the game around the world.
#[derive(Clone, Copy, Debug)]
pub enum Query<'a> {
    /// A handle for a new sound (`play_sound` asks for one, then [`Ask::Sound`]).
    NewSound,
    /// `get_T(which, prop)` on table `table`.
    Get { table: Table, which: &'a Value, prop: &'a str },
    /// Every name in table `table` (`T_names()`; sounds: the cues).
    Names(Table),
    /// Whether sound `handle` still plays.
    Playing(f64),
    /// A player setting's value now.
    Setting(&'a str),
    /// Where the mouse pointer is, in pixels of the picture (nil: not known yet).
    Mouse,
    /// The ray from the seen camera through the pointer: a map {from, dir} (nil: not known yet).
    MouseRay,
}

/// The names a script may use, for the static check (`lumel check`).
pub trait Schema {
    /// An object property by name (exact case), `None` when objects have no such property.
    fn property(&self, name: &str) -> Option<Property>;
    /// Every object property name, in table order ("did you mean" picks from them).
    fn properties(&self) -> Vec<&str>;
    /// The values an event hands its handler, `None` for an event the engine never sends.
    fn event(&self, name: &str) -> Option<Vec<Param<'_>>>;
    /// Every event name, in table order.
    fn events(&self) -> Vec<&str>;
    /// The ease names `set` takes (the first is the default).
    fn eases(&self) -> Vec<&str>;
    /// The key and button names `held` and `pressed` take (a scene's `bind` lines use the same).
    fn inputs(&self) -> Vec<&str>;
    /// Whether a command line (`run("set camera follow fov 40 0.2")`) reads
    /// without an error; `Err((what, fix))` when it doesn't.
    fn command(&self, line: &str) -> Result<(), (String, String)>;
    /// Names `set_value` can't take because the UI already shows its own
    /// value under them (`{time}`, `{score}`...).
    fn taken_values(&self) -> Vec<&str> {
        Vec::new()
    }
    /// A property of the scene itself (`get_scene`, `set_scene`) by name, exact case.
    fn scene_property(&self, _name: &str) -> Option<Property> {
        None
    }
    /// Every scene property name, in table order.
    fn scene_properties(&self) -> Vec<String> {
        Vec::new()
    }
    /// A player setting (`get_setting`, `set_setting`) by name, exact case.
    fn setting(&self, _name: &str) -> Option<Property> {
        None
    }
    /// Every setting name, in table order.
    fn settings(&self) -> Vec<&str> {
        Vec::new()
    }
    /// The sound buses `get_bus` and `set_bus` take.
    fn buses(&self) -> Vec<&str> {
        Vec::new()
    }
    /// Whether `set_ui` may set `name` on an element: a [`UI_PROPS`] one or a
    /// line a .ui file may hold (`color`, `width`, `opacity`...).
    fn ui_property(&self, name: &str) -> bool {
        UI_PROPS.iter().any(|p| p.name == name)
    }
    /// Whether a UI action (`ui("show pause")`) reads; `Err((what, fix))` when it doesn't.
    fn ui_action(&self, _words: &str) -> Result<(), (String, String)> {
        Ok(())
    }
    /// A camera property (`get_camera`, `set_camera`) by name, exact case.
    fn camera_property(&self, _name: &str) -> Option<Property> {
        None
    }
    /// Every camera property name, in table order.
    fn camera_properties(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The world as a running script sees it. Every call that can fail returns
/// a message saying what went wrong; the script stops with it at its line.
pub trait Host {
    /// The object called `name` (any case), `None` if there is none.
    fn find(&mut self, name: &str) -> Option<ObjectId>;
    /// Whether the object still exists (destroyed ones don't).
    fn alive(&self, id: ObjectId) -> bool;
    /// The object's name, for printing.
    fn name(&self, id: ObjectId) -> String;
    /// A property's value now (in the middle of a blend: the blended value).
    fn get(&mut self, id: ObjectId, property: &str) -> Result<Value, String>;
    /// Sets a property, blended over `seconds` (0: at once) with `ease`.
    fn set(&mut self, id: ObjectId, property: &str, value: &Value, seconds: f64, ease: &str) -> Result<(), String>;
    /// A property of the scene itself now (`sun_angle`, `ambient_color`...).
    fn get_scene(&mut self, _property: &str) -> Result<Value, String> {
        Err("this world has no scene properties".into())
    }
    /// Sets a property of the scene itself, blended over `seconds` (0: at once) with `ease`.
    fn set_scene(&mut self, _property: &str, _value: &Value, _seconds: f64, _ease: &str) -> Result<(), String> {
        Err("this world has no scene properties".into())
    }
    /// A property of the scene's camera `camera` now (in a blend: the blended value).
    fn get_camera(&mut self, _camera: &str, _property: &str) -> Result<Value, String> {
        Err("this world has no cameras".into())
    }
    /// Sets a property of the camera `camera`, blended over `seconds` (0: at once) with
    /// `ease` (`smooth`, the camera's own, or one of the eases).
    fn set_camera(
        &mut self,
        _camera: &str,
        _property: &str,
        _value: &Value,
        _seconds: f64,
        _ease: &str,
    ) -> Result<(), String> {
        Err("this world has no cameras".into())
    }
    /// A property of the noise block `noise` now (amount, scale, frequency, decay).
    fn get_noise(&mut self, _noise: &str, _property: &str) -> Result<Value, String> {
        Err("this world has no noise blocks".into())
    }
    /// Sets a property of the noise block `noise`, blended over `seconds` (0: at once) with `ease`.
    fn set_noise(
        &mut self,
        _noise: &str,
        _property: &str,
        _value: &Value,
        _seconds: f64,
        _ease: &str,
    ) -> Result<(), String> {
        Err("this world has no noise blocks".into())
    }
    /// Every camera's name, in file order (`camera_names()`).
    fn camera_names(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// The live camera's name (`live_camera()`; `None`: no cameras).
    fn live_camera(&mut self) -> Option<String> {
        None
    }
    /// Every noise block's name, in file order (`noise_names()`).
    fn noise_names(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// A copy of the template called `template`.
    fn spawn(&mut self, template: &str, at: Place) -> Result<ObjectId, String>;
    /// Removes the object (at the end of the step, as the world decides).
    fn destroy(&mut self, id: ObjectId) -> Result<(), String>;
    /// Makes `child` move with `parent`, keeping where it is now.
    fn attach(&mut self, child: ObjectId, parent: ObjectId) -> Result<(), String>;
    fn detach(&mut self, child: ObjectId) -> Result<(), String>;
    /// Fixed steps since the start (60 a second). The only clock a script has.
    fn step(&self) -> u64;
    /// The seed a script's `random` starts from (read once, when it loads).
    fn seed(&self) -> u64;
    /// Whether a key or mouse button (named as in `bind` lines: `space`,
    /// `e`, `mouse-left`...) is held or was just pressed this step.
    fn input(&mut self, key: &str, how: Input) -> Result<bool, String>;
    /// Whether the player makes move `name` (`forward`, `jump`...) in this
    /// step, whichever button makes it (`action()`).
    fn action(&mut self, _name: &str) -> Result<bool, String> {
        Err("this world has no player to make moves".into())
    }
    /// Runs one command line, the same lines a scene part, a UI button or a
    /// `bind` line runs (`set camera follow fov 40 0.2`, `play-track intro`).
    fn run(&mut self, command: &str) -> Result<(), String>;
    /// Sends a custom event to every handler of it (`on_NAME`), in the world's order.
    fn emit(&mut self, event: &str, args: &[Value]) -> Result<(), String>;
    /// One line from `print`.
    fn log(&mut self, line: &str);
    /// Gives a physics body an impulse (newton seconds along X, Y and Z).
    fn impulse(&mut self, id: ObjectId, impulse: [f64; 3]) -> Result<(), String>;
    /// Sets the game's named value `name` (a number, text or bool), which UI
    /// labels show as `{name}` and which outlives a script's reload.
    fn set_value(&mut self, name: &str, value: &Value) -> Result<(), String>;
    /// The game's named value `name`, nil if it was never set.
    fn value(&mut self, name: &str) -> Value;
    /// Asks for the scene `name` (relative to this scene's folder) to replace this one at the end of the step.
    fn load_scene(&mut self, _name: &str) -> Result<(), String> {
        Err("this world can't switch scenes".into())
    }
    /// Asks for this scene to start again from its file at the end of the step.
    fn restart_scene(&mut self) -> Result<(), String> {
        Err("this world can't restart its scene".into())
    }
    /// The running scene's name (relative to the game's folder, no `.scene`).
    fn scene(&self) -> String {
        String::new()
    }
    /// Writes the named values (all, or `names`) into the save `slot`.
    fn save(&mut self, _slot: &str, _names: Option<&[String]>) -> Result<(), String> {
        Err("this world can't save".into())
    }
    /// Reads the save `slot`; true if it loads at the end of the step.
    fn load(&mut self, _slot: &str) -> Result<bool, String> {
        Err("this world can't load saves".into())
    }
    /// Whether the save `slot` exists.
    fn has_save(&mut self, _slot: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// Deletes the save `slot`; false if there was none.
    fn delete_save(&mut self, _slot: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// Every save slot, sorted.
    fn saves(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Puts tag `name` on the object (`on`) or takes it off (`game::tags`).
    fn tag(&mut self, _id: ObjectId, _name: &str, _on: bool) -> Result<(), String> {
        Err("this world has no tags".into())
    }
    /// Whether the object carries tag `name`.
    fn has_tag(&mut self, _id: ObjectId, _name: &str) -> Result<bool, String> {
        Err("this world has no tags".into())
    }
    /// The live objects carrying tag `name`, in ID order.
    fn tagged(&mut self, _name: &str) -> Vec<ObjectId> {
        Vec::new()
    }
    /// Every live object of the scene (templates left out), in ID order.
    fn objects(&mut self) -> Vec<ObjectId> {
        Vec::new()
    }
    /// The object's tags, sorted.
    fn tags(&mut self, _id: ObjectId) -> Result<Vec<String>, String> {
        Err("this world has no tags".into())
    }
    /// Clip value `value` (weight, speed, time, loop, length) of `clip` on the object (`script::clips`).
    fn clip(&mut self, _id: ObjectId, _clip: &str, _value: &str) -> Result<Value, String> {
        Err("this world has no clips".into())
    }
    /// Sets clip value `value` of `clip` to `to`, over `seconds` with `ease` (weight and speed).
    fn set_clip(
        &mut self,
        _id: ObjectId,
        _clip: &str,
        _value: &str,
        _to: &Value,
        _s: f64,
        _ease: &str,
    ) -> Result<(), String> {
        Err("this world has no clips".into())
    }
    /// The object's clips' names.
    fn clips(&mut self, _id: ObjectId) -> Result<Vec<String>, String> {
        Err("this world has no clips".into())
    }
    /// The object's bones' names.
    fn bones(&mut self, _id: ObjectId) -> Result<Vec<String>, String> {
        Err("this world has no bones".into())
    }
    /// Where the object's bone `bone` is in the world now.
    fn bone(&mut self, _id: ObjectId, _bone: &str) -> Result<[f64; 3], String> {
        Err("this world has no bones".into())
    }
    /// Makes `child` ride `parent`'s bone `bone`, keeping where it is now.
    fn attach_bone(&mut self, _child: ObjectId, _parent: ObjectId, _bone: &str) -> Result<(), String> {
        Err("this world has no bones".into())
    }
    /// Answers a question about the world (`script::world`), and how many
    /// objects it tested (the script pays for them).
    fn ask(&mut self, _q: &super::world::Question, _f: &super::world::Filter) -> Result<super::world::Answer, String> {
        Err("this world can't be asked questions".into())
    }
    /// Answers a question about the scene's walk map (`script::routes`).
    fn walkmap(&mut self, _q: &super::routes::WalkQuestion) -> Result<super::routes::WalkAnswer, String> {
        Err("this world has no walk map".into())
    }
    /// Does what a script asks of the game around the world ([`Ask`]).
    fn act(&mut self, _ask: Ask) -> Result<(), String> {
        Err("this world has no game around it (sound, UI, timers, settings)".into())
    }
    /// Answers a question about the game around the world ([`Query`]).
    fn query(&mut self, _q: Query) -> Result<Value, String> {
        Err("this world has no game around it (sound, UI, timers, settings)".into())
    }
}
