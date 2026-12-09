//! How the game reads and changes each object property. The properties
//! themselves (names, values, ranges, meanings) are
//! [`ObjectValue`], beside the
//! cameras' `CameraValue`; this file and its rows (`prop_table.rs`, one per
//! property, the match there is exhaustive) say what each does to a
//! running object. Everything goes through them: `set object` and `add
//! object` commands and their tweens, the Rust API
//! ([`Game::property`](super::Game::property)), `inspect` and `expect
//! object`.
//!
//! Where an object is and how it is turned are read *now*: `at` of a
//! sliding object is where its mover has it, `turn` of a spinning one
//! includes its spin. Setting them moves the whole slide (or the spin's
//! start) so the object is exactly there now and goes on moving from there.
//! Values are as written: `turn` in degrees (held in radians, so a turn
//! read and set back may differ in its last bit), colors 0 to 1, switches
//! on/off.
//!
//! # How to add a property
//!
//! `control/object_value.rs` has the recipe: a variant there, then its row
//! here in `prop_table.rs` (a [`Setter`] that changes only the drawn object
//! can be blended by tweens and between frames), and the field listed in
//! `every_field_is_a_property_or_says_why_not` (`rule_tests.rs`). If
//! changing it changes what the step looks at (touching, solids, the drawn
//! scene), give it that [`Effect`]; `Game::put` then updates the active
//! list, the solids and the scene.

pub use super::prop_table::row;
use super::prop_table::{move_to, vec3};
use super::Thing;
pub use crate::control::command::{ObjectValue, Value};
use crate::scene::Object;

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
    /// A physics body's own state (velocity, mass): `Game::put` changes the body.
    Body,
    /// `tags`: `Game::put` sets them through the game's tag names.
    Tags,
    /// Its light part (`lights.rs`; `None`: it has none): `Game::put` sets it.
    Light(fn(&mut Option<super::lights::LightPart>, &Value)),
    /// Its particle part (`particles.rs`; `None`: it has none): `Game::put` sets it.
    Particles(fn(&mut Option<crate::particles::Swarm>, &Value)),
    /// A walker's own state (`walkers.rs`): `Game::put` sets it.
    Walker,
    /// `layers`, `collides-with`, `touched-by`: `Game::set_layers` sets them
    /// through the scene's layer names (`layers.rs`).
    Layers,
}

/// How the game reads and changes one property.
#[derive(Clone, Copy)]
pub struct Row {
    pub effect: Effect,
    /// Its value now; `None` if the object has none (no shape).
    pub get: fn(&Thing, &Now) -> Option<Value>,
    pub set: Setter,
    /// What drawing between steps uses (`Setter::Object` and `at`).
    pub blend: Option<fn(&mut Object, &Value, f32)>,
}

/// What reading a property needs besides the object: the step's time, its
/// parent's name and its physics body, if it is one.
pub struct Now<'a> {
    pub time: f32,
    pub parent: Option<&'a str>,
    pub body: Option<crate::physics::State>,
    /// The game's tags, and the object's slot among them.
    pub tags: &'a super::Tags,
    pub slot: u32,
    /// Its light part, if it gives light.
    pub light: Option<&'a super::lights::LightPart>,
    /// Its particle part, if it gives particles.
    pub particles: Option<&'a crate::particles::Swarm>,
    /// Its walking body, if it is a walker.
    pub walker: Option<super::walkers::WalkNow<'a>>,
    /// The scene's layer names (bit `i` is name `i`; `default` is the top bit).
    pub layers: &'a [String],
}

impl Row {
    /// Sets it on `t` at `time` (`value` already checked with [`ObjectValue::check`]).
    pub fn apply(&self, t: &mut Thing, value: &Value, time: f32) {
        match self.set {
            Setter::ReadOnly
            | Setter::Body
            | Setter::Tags
            | Setter::Light(_)
            | Setter::Particles(_)
            | Setter::Walker
            | Setter::Layers => {}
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
}

/// `t` of the way from `a` to `b` (0 = a, 1 = b exactly); `None` for values that don't blend.
pub fn mix(a: &Value, b: &Value, t: f32) -> Option<Value> {
    let (Value::Numbers(x), Value::Numbers(y)) = (a, b) else { return None };
    let m = |x: f32, y: f32| if t >= 1.0 { y } else { x + (y - x) * t };
    Some(Value::Numbers([m(x[0], y[0]), m(x[1], y[1]), m(x[2], y[2]), m(x[3], y[3])]))
}

/// `value` plus `amount`, each number kept in `prop`'s range.
pub fn added(prop: ObjectValue, value: &Value, amount: &[f32; 4]) -> Value {
    let Value::Numbers(v) = value else { return value.clone() };
    let mut out = *v;
    for (i, (n, a)) in out.iter_mut().zip(amount).enumerate().take(prop.count()) {
        let (lo, hi, above) = prop.range(i);
        // Above `lo` only (sizes): the smallest step past it.
        let lo = if above { lo + f32::EPSILON.max(lo.abs() * f32::EPSILON) } else { lo };
        *n = (*n + a).clamp(lo, hi);
    }
    Value::Numbers(out)
}
