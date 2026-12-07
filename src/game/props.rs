//! The property table: every property an object has while the game runs,
//! with its type, range, meaning, and how to read and change it (the rows
//! are in `prop_table.rs`). It is the one list everything uses: `set object`
//! commands and their tweens, the Rust API
//! ([`Game::property`](super::Game::property)), `inspect`, `expect property`
//! in play scripts and `check` (unknown names get a "did you mean"). Names
//! are the level file's own words (`at`, `turn`, `size`...), so a line that
//! places an object at the start and a command that moves it later read the
//! same. Values are written as in level files (angles in degrees, colors 0
//! to 1, switches on/off) and read back to the same bits.
//!
//! Where an object is and how it is turned are read *now*: `at` of a
//! sliding object is where its mover has it, `turn` of a spinning one
//! includes its spin. Setting them moves the whole slide (or the spin's
//! start) so the object is exactly there now and goes on moving from there.
//!
//! # How to add a property
//!
//! 1. A field for it (on `Thing`, `Object` or `Material`), and a row in
//!    [`PROPS`] (`prop_table.rs`) with a `get` and (unless read-only) a
//!    [`Setter`]: one that changes only the drawn object (`Setter::Object`)
//!    can be blended by tweens and between frames; its type must then be a
//!    number type. Its `form` and `meaning` are what `lumel help level` prints.
//! 2. If changing it changes what the step looks at (touching, solids, the
//!    drawn scene), give it that [`Effect`]; `Game::put` then updates the
//!    active list, the solids and the scene.
//! 3. `every_field_is_a_property_or_says_why_not` (`rule_tests.rs`) names
//!    every field of `Thing`, `Object` and `Material`; it stops compiling
//!    until the new field is listed there, as a property or with the reason
//!    it is not one.

pub use super::prop_table::PROPS;
use super::prop_table::{move_to, vec3};
use super::Thing;
use crate::math::Vec3;
use crate::scene::Object;

/// What a property holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// One number.
    Number,
    /// Two numbers.
    Pair,
    /// Three numbers.
    Vec3,
    /// Three angles, written in degrees, held in radians.
    Angles,
    /// Red, green and blue, 0 to 1.
    Color,
    /// on or off.
    Switch,
    /// A name (read-only properties only).
    Text,
}

impl Type {
    /// How many words its value takes (`None`: the rest of the line).
    pub fn words(self) -> Option<usize> {
        match self {
            Type::Number | Type::Switch => Some(1),
            Type::Pair => Some(2),
            Type::Vec3 | Type::Angles | Type::Color => Some(3),
            Type::Text => None,
        }
    }

    /// Whether a tween can blend it (numbers can; switches and names can't).
    pub fn blends(self) -> bool {
        !matches!(self, Type::Switch | Type::Text)
    }
}

/// A property's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(f32),
    Pair([f32; 2]),
    /// Also angles (radians) and colors.
    Vec3(Vec3),
    Switch(bool),
    Text(String),
}

impl Value {
    /// `t` of the way from `a` to `b` (0 = a, 1 = b exactly); `None` for values that don't blend.
    pub fn mix(a: &Value, b: &Value, t: f32) -> Option<Value> {
        let m = |x: f32, y: f32| if t >= 1.0 { y } else { x + (y - x) * t };
        Some(match (a, b) {
            (Value::Number(x), Value::Number(y)) => Value::Number(m(*x, *y)),
            (Value::Pair(x), Value::Pair(y)) => Value::Pair([m(x[0], y[0]), m(x[1], y[1])]),
            (Value::Vec3(x), Value::Vec3(y)) => Value::Vec3(Vec3::new(m(x.x, y.x), m(x.y, y.y), m(x.z, y.z))),
            _ => return None,
        })
    }

    /// Its numbers, in order (none for a switch or a name).
    pub fn numbers(&self) -> Vec<f32> {
        match self {
            Value::Number(v) => vec![*v],
            Value::Pair(p) => p.to_vec(),
            Value::Vec3(v) => vec![v.x, v.y, v.z],
            Value::Switch(_) | Value::Text(_) => vec![],
        }
    }
}

/// The numbers a property accepts: from `lo` (above it if `above`) to `hi`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub lo: f32,
    pub hi: f32,
    pub above: bool,
}

pub(super) const fn range(lo: f32, hi: f32) -> Range {
    Range { lo, hi, above: false }
}

impl Range {
    pub fn holds(&self, v: f32) -> bool {
        v <= self.hi && if self.above { v > self.lo } else { v >= self.lo }
    }

    fn text(&self) -> String {
        format!("{} {} to {}", if self.above { "above" } else { "from" }, self.lo, self.hi)
    }
}

/// What else changes when a property does, for `Game::put`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Only how it is drawn (the scene object is copied again).
    Looks,
    /// Where it is, how it is turned or its size: the solids and attached objects too.
    Place,
    /// Whether the step looks at it (touch parts).
    Touch,
    /// Whether it is drawn at all (the scene is rebuilt).
    Drawn,
    /// Whether it is solid.
    Solid,
    /// Nothing (read-only).
    None,
}

/// How a property is changed.
#[derive(Clone, Copy)]
pub enum Setter {
    ReadOnly,
    /// Changes only the drawn object at the step's (or a frame's) time, so it blends.
    Object(fn(&mut Object, &Value, f32)),
    /// Changes the object's part in the game.
    Thing(fn(&mut Thing, &Value)),
    /// `at`: the object and where its copies go.
    At,
}

/// One property of an object.
pub struct Prop {
    pub name: &'static str,
    pub kind: Type,
    /// Each number's range; one entry covers all of them.
    pub ranges: &'static [Range],
    /// How it is written after its name, for help and errors.
    pub form: &'static str,
    pub meaning: &'static str,
    /// Words people try for it (only for "did you mean").
    pub also: &'static [&'static str],
    pub effect: Effect,
    /// Its value now; `None` if the object has none (no shape).
    pub get: fn(&Thing, &Now) -> Option<Value>,
    pub set: Setter,
    /// What drawing between steps uses (`Setter::Object` and `at`).
    pub blend: Option<fn(&mut Object, &Value, f32)>,
}

/// What reading a property needs besides the object: the step's time and its parent's name.
pub struct Now<'a> {
    pub time: f32,
    pub parent: Option<&'a str>,
}

/// The property called `name` (any case), by its index in [`PROPS`].
pub fn find(name: &str) -> Option<usize> {
    PROPS.iter().position(|p| p.name.eq_ignore_ascii_case(name))
}

/// The property most like `word`: one it is also called, or one a typo or
/// two away; `None` if nothing is close.
pub fn closest(word: &str) -> Option<&'static str> {
    let word = word.to_ascii_lowercase();
    if let Some(p) = PROPS.iter().find(|p| p.also.contains(&word.as_str())) {
        return Some(p.name);
    }
    let (best, cost) = PROPS.iter().map(|p| (p.name, edits(&word, p.name))).min_by_key(|(_, c)| *c)?;
    (cost <= 2.min(word.len().saturating_sub(1))).then_some(best)
}

/// The fix for an unknown property `word`: "did you mean X?" or every name.
pub fn did_you_mean(word: &str) -> String {
    match closest(word) {
        Some(name) => format!("did you mean {name}? (properties: {})", names()),
        None => format!("use one of: {}", names()),
    }
}

/// Every property's name, comma-separated.
pub fn names() -> String {
    PROPS.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")
}

/// How many single-letter changes turn `a` into `b` (Levenshtein).
fn edits(a: &str, b: &str) -> usize {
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

/// A problem reading a value: (kind, what, fix), as a level file's.
pub type Wrong = (&'static str, String, String);

impl Prop {
    /// Whether commands can change it.
    pub fn settable(&self) -> bool {
        !matches!(self.set, Setter::ReadOnly)
    }

    fn range(&self, i: usize) -> Range {
        self.ranges[i.min(self.ranges.len() - 1)]
    }

    /// Sets it on `t` at `time` (`value` already checked with [`Prop::check`]).
    pub fn apply(&self, t: &mut Thing, value: &Value, time: f32) {
        match self.set {
            Setter::ReadOnly => {}
            Setter::Object(f) => {
                if let Some(o) = t.object.as_mut() {
                    f(o, value, time);
                }
            }
            Setter::Thing(f) => f(t, value),
            Setter::At => {
                let now = t.object.as_ref().map_or(t.at, |o| o.position_at(time));
                t.at += vec3(value) - now;
                if let Some(o) = t.object.as_mut() {
                    move_to(o, value, time);
                }
            }
        }
    }

    /// `None` if `value` is of its type and in its range, else what is wrong.
    pub fn check(&self, value: &Value) -> Option<String> {
        let fits = matches!(
            (self.kind, value),
            (Type::Number, Value::Number(_))
                | (Type::Pair, Value::Pair(_))
                | (Type::Switch, Value::Switch(_))
                | (Type::Vec3 | Type::Angles | Type::Color, Value::Vec3(_))
                | (Type::Text, Value::Text(_))
        );
        if !fits {
            return Some(format!("{} takes {}", self.name, self.form));
        }
        let shown = self.shown(value);
        let bad = shown.iter().enumerate().find(|(i, v)| !v.is_finite() || !self.range(*i).holds(**v));
        bad.map(|(i, v)| format!("{} {v} is out of range (use a value {})", self.name, self.range(i).text()))
    }

    /// Reads its value from `words` (exactly [`Type::words`] of them), each number in range.
    pub fn read(&self, words: &[&str]) -> Result<Value, Wrong> {
        let usage = || ("syntax", format!("{} needs other values", self.name), format!("write {}", self.form));
        if self.kind.words().is_some_and(|n| n != words.len()) || words.is_empty() {
            return Err(usage());
        }
        let value = match self.kind {
            Type::Switch => match words[0].to_ascii_lowercase().as_str() {
                "on" => Value::Switch(true),
                "off" => Value::Switch(false),
                _ => return Err(usage()),
            },
            Type::Text => Value::Text(words.join(" ")),
            kind => {
                let mut n = [0.0f32; 3];
                for (slot, w) in n.iter_mut().zip(words) {
                    *slot = match kind {
                        // Degrees read through f64, as level files read them, so text reads back exactly.
                        Type::Angles => w.parse::<f64>().ok().filter(|d| d.is_finite()).map(|d| d.to_radians() as f32),
                        _ => w.parse::<f32>().ok().filter(|v| v.is_finite()),
                    }
                    .ok_or_else(usage)?;
                }
                match kind {
                    Type::Number => Value::Number(n[0]),
                    Type::Pair => Value::Pair([n[0], n[1]]),
                    _ => Value::Vec3(Vec3::new(n[0], n[1], n[2])),
                }
            }
        };
        match self.check(&value) {
            Some(what) => Err(("out_of_range", what, format!("write {}", self.form))),
            None => Ok(value),
        }
    }

    /// Its value as written in files (reads back to the same bits).
    pub fn text(&self, value: &Value) -> String {
        let n = crate::level::number_text;
        match (self.kind, value) {
            (Type::Angles, Value::Vec3(v)) => [v.x, v.y, v.z].map(crate::level::degrees_text).join(" "),
            (_, Value::Vec3(v)) => format!("{} {} {}", n(v.x), n(v.y), n(v.z)),
            (_, Value::Number(v)) => n(*v),
            (_, Value::Pair([a, b])) => format!("{} {}", n(*a), n(*b)),
            (_, Value::Switch(on)) => (if *on { "on" } else { "off" }).into(),
            (_, Value::Text(s)) => s.clone(),
        }
    }

    /// The numbers of `value` as people read them (angles in degrees), for ranges and tolerances.
    pub fn shown(&self, value: &Value) -> Vec<f32> {
        let numbers = value.numbers();
        if self.kind == Type::Angles {
            return numbers.iter().map(|r| (*r as f64).to_degrees() as f32).collect();
        }
        numbers
    }
}
