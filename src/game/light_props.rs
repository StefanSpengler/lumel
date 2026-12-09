//! The light rows of the property table (`prop_table.rs` has the rest):
//! how each light property of an object is read and set. They change the
//! object's light part (`lights.rs`), which `Game::put` keeps by slot; any
//! object can be given a light by setting `light` to point or spot, and
//! loses it with `light none`. Reading any other light property of an
//! object without a light is an error that says how to give it one.

use super::lights::{kind_of, LightPart};
use super::prop_table::{first, vec3};
use super::props::{Effect, ObjectValue, Row, Setter, Value};
use crate::math::Vec3;

type Getter = fn(&super::Thing, &super::props::Now) -> Option<Value>;

fn numbers(v: Vec3) -> Value {
    Value::numbers(&[v.x, v.y, v.z])
}

fn on(v: &Value) -> bool {
    v == &Value::Switch(true)
}

/// A light row: read through the object's light part, set on it.
fn lit(get: Getter, set: fn(&mut Option<LightPart>, &Value)) -> Row {
    Row { effect: Effect::None, get, set: Setter::Light(set), blend: None }
}

/// How the game reads and changes light property `prop`.
pub fn row(prop: ObjectValue) -> Row {
    match prop {
        ObjectValue::Light => lit(
            |_, now| Some(Value::Name(now.light.map_or("none", |l| l.light.kind.name()).into())),
            |part, v| {
                let Value::Name(word) = v else { unreachable!("the table checks a value's kind before setting it") };
                match kind_of(word) {
                    Some(kind) => part.get_or_insert_with(|| LightPart::new(kind)).light.kind = kind,
                    None => *part = None,
                }
            },
        ),
        ObjectValue::Shine => {
            lit(|_, now| now.light.map(|l| Value::Switch(l.shine)), |p, v| p.iter_mut().for_each(|p| p.shine = on(v)))
        }
        ObjectValue::LightColor => lit(
            |_, now| now.light.map(|l| numbers(l.light.color)),
            |p, v| p.iter_mut().for_each(|p| p.light.color = vec3(v)),
        ),
        ObjectValue::Brightness => lit(
            |_, now| now.light.map(|l| Value::numbers(&[l.light.brightness])),
            |p, v| p.iter_mut().for_each(|p| p.light.brightness = first(v)),
        ),
        ObjectValue::Range => lit(
            |_, now| now.light.map(|l| Value::numbers(&[l.light.range])),
            |p, v| p.iter_mut().for_each(|p| p.light.range = first(v)),
        ),
        ObjectValue::Aim => lit(
            |_, now| now.light.map(|l| numbers(l.light.aim)),
            |p, v| p.iter_mut().for_each(|p| p.light.aim = vec3(v)),
        ),
        ObjectValue::Cone => lit(
            |_, now| now.light.map(|l| Value::numbers(&l.light.cone)),
            |p, v| {
                if let Value::Numbers([inner, outer, ..]) = v {
                    p.iter_mut().for_each(|p| p.light.cone = [*inner, *outer]);
                }
            },
        ),
        ObjectValue::LightShadows => lit(
            |_, now| now.light.map(|l| Value::Switch(l.light.shadows)),
            |p, v| p.iter_mut().for_each(|p| p.light.shadows = on(v)),
        ),
        ObjectValue::Volumetric => lit(
            |_, now| now.light.map(|l| Value::numbers(&[l.light.volumetric])),
            |p, v| p.iter_mut().for_each(|p| p.light.volumetric = first(v)),
        ),
        ObjectValue::LightShape => lit(
            |_, now| now.light.map(|l| Value::Name(l.light.shape.name().into())),
            |p, v| {
                let Value::Name(word) = v else { unreachable!("the table checks a value's kind before setting it") };
                if let Some(shape) = crate::scene::LightShape::from_name(word) {
                    p.iter_mut().for_each(|p| p.light.shape = shape);
                }
            },
        ),
        ObjectValue::LightSize => lit(
            |_, now| now.light.map(|l| Value::numbers(&l.light.size)),
            |p, v| {
                if let Value::Numbers([a, b, ..]) = v {
                    p.iter_mut().for_each(|p| p.light.size = [*a, *b]);
                }
            },
        ),
        ObjectValue::LightTwoSided => lit(
            |_, now| now.light.map(|l| Value::Switch(l.light.two_sided)),
            |p, v| p.iter_mut().for_each(|p| p.light.two_sided = on(v)),
        ),
        ObjectValue::LightRoll => lit(
            |_, now| now.light.map(|l| Value::numbers(&[l.light.roll])),
            |p, v| p.iter_mut().for_each(|p| p.light.roll = first(v)),
        ),
        other => unreachable!("{} is not a light property", other.name()),
    }
}
