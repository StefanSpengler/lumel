//! The only way a script reaches the world: the [`Host`] trait (what a
//! running script can ask and change) and the [`Schema`] trait (the names
//! the static check knows: object properties and their types, events and
//! the values they hand a handler, ease names). The game implements both
//! for the real world; tests use [`crate::script::fake::FakeWorld`].
//!
//! The names mirror the world's commands: `set object NAME PROP VALUE
//! SECONDS EASE` is `set(obj, "prop", value, seconds, "ease")`, and spawn,
//! destroy, attach and detach are the same words. [`DRAFT`] holds the
//! property and event names the world lane is building (the level file's
//! object words, and the events touched, collected, spawned, destroyed,
//! timer, finished, start, plus step) until the game's own property table
//! implements [`Schema`]; `lumel check FILE.script` checks against it.
//! Any command line (`control::command`: `set camera ...`, `play-track`,
//! and the object commands the world adds) goes through [`Host::run`], and
//! the draft checks a literal one with the same parser. `held` and
//! `pressed` take the key names `bind` lines use (`control::bind`).

use super::value::Value;
use crate::control::bind::Button;
use crate::control::command::Command;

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
    /// The key and button names `held` and `pressed` take (a level's `bind` lines use the same).
    fn inputs(&self) -> Vec<&str>;
    /// Whether a command line (`run("set camera follow fov 40 0.2")`) reads
    /// without an error; `Err((what, fix))` when it doesn't.
    fn command(&self, line: &str) -> Result<(), (String, String)>;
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
    /// Runs one command line, the same lines a level part, a UI button or a
    /// `bind` line runs (`set camera follow fov 40 0.2`, `play-track intro`).
    fn run(&mut self, command: &str) -> Result<(), String>;
    /// Sends a custom event to every handler of it (`on_NAME`), in the world's order.
    fn emit(&mut self, event: &str, args: &[Value]) -> Result<(), String>;
    /// One line from `print`.
    fn log(&mut self, line: &str);
}

/// The world lane's names until the game's property table implements
/// [`Schema`]: the level file's object words that a script can sensibly
/// set, and the world's events.
pub struct Draft;

/// The draft schema, for `lumel check` and the help.
pub const DRAFT: Draft = Draft;

const DRAFT_PROPERTIES: [(&str, Type, bool); 10] = [
    ("name", Type::Text, false),
    ("at", Type::Vec, true),
    ("size", Type::Vec, true),
    ("turn", Type::Vec, true),
    ("color", Type::Vec, true),
    ("spin", Type::Vec, true),
    ("reflect", Type::Number, true),
    ("shadow", Type::Bool, true),
    ("solid", Type::Bool, true),
    ("visible", Type::Bool, true),
];

const OBJ: Type = Type::Object;
const DRAFT_EVENTS: [(&str, &[(&str, Type)]); 8] = [
    ("start", &[]),
    ("step", &[]),
    ("touched", &[("other", OBJ)]),
    ("collected", &[("item", OBJ)]),
    ("spawned", &[("object", OBJ)]),
    ("destroyed", &[("object", OBJ)]),
    ("timer", &[("name", Type::Text)]),
    ("finished", &[("object", OBJ), ("property", Type::Text)]),
];

impl Schema for Draft {
    fn property(&self, name: &str) -> Option<Property> {
        DRAFT_PROPERTIES.iter().find(|p| p.0 == name).map(|p| Property { ty: p.1, writable: p.2 })
    }
    fn properties(&self) -> Vec<&str> {
        DRAFT_PROPERTIES.iter().map(|p| p.0).collect()
    }
    fn event(&self, name: &str) -> Option<Vec<Param<'_>>> {
        let (_, params) = DRAFT_EVENTS.iter().find(|e| e.0 == name)?;
        Some(params.iter().map(|&(name, ty)| Param { name, ty }).collect())
    }
    fn events(&self) -> Vec<&str> {
        DRAFT_EVENTS.iter().map(|e| e.0).collect()
    }
    fn eases(&self) -> Vec<&str> {
        vec!["linear", "in", "out", "in-out"]
    }
    fn inputs(&self) -> Vec<&str> {
        Button::all().map(Button::name).filter(|n| !n.is_empty()).collect()
    }
    fn command(&self, line: &str) -> Result<(), (String, String)> {
        Command::parse_line(line).map(|_| ()).map_err(|(_, what, fix)| (what, fix))
    }
}
