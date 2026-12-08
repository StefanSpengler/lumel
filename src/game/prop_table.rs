//! The rows of the property table: for each
//! [`ObjectValue`], how the game reads
//! it, sets it, blends it between frames and what else changes with it.
//! `props.rs` holds the types; `control/object_value.rs` the names, ranges
//! and meanings.

use super::props::{Effect, Now, ObjectValue, Row, Setter, Value};
use super::Thing;
use crate::math::Vec3;
use crate::scene::{Object, SHADOW_FOLLOWS_OPACITY};

/// A switch of the game's own (not drawn).
fn switch(effect: Effect, get: fn(&Thing, &Now) -> Option<Value>, set: fn(&mut Thing, &Value)) -> Row {
    Row { effect, get, set: Setter::Thing(set), blend: None }
}

/// A number property of the drawn object, so it blends.
fn drawn(effect: Effect, get: fn(&Thing, &Now) -> Option<Value>, set: fn(&mut Object, &Value, f32)) -> Row {
    Row { effect, get, set: Setter::Object(set), blend: Some(set) }
}

fn numbers(v: Vec3) -> Value {
    Value::numbers(&[v.x, v.y, v.z])
}

fn on(v: &Value) -> bool {
    v == &Value::Switch(true)
}

/// Degrees, as written, to radians the way scene files read them (through `f64`).
pub(super) fn radians(v: &Value) -> Vec3 {
    let d = vec3(v);
    let r = |d: f32| (d as f64).to_radians() as f32;
    Vec3::new(r(d.x), r(d.y), r(d.z))
}

fn degrees(r: Vec3) -> Value {
    let d = |r: f32| (r as f64).to_degrees() as f32;
    Value::numbers(&[d(r.x), d(r.y), d(r.z)])
}

/// How the game reads and changes `prop`.
pub fn row(prop: ObjectValue) -> Row {
    match prop {
        ObjectValue::Name => Row {
            effect: Effect::None,
            get: |t, _| Some(Value::Name(t.name.clone())),
            set: Setter::ReadOnly,
            blend: None,
        },
        ObjectValue::At => Row {
            effect: Effect::Place,
            get: |t, now| Some(numbers(t.object.as_ref().map_or(t.at, |o| o.position_at(now.time)))),
            set: Setter::At,
            blend: Some(move_to),
        },
        ObjectValue::Turn => drawn(
            Effect::Place,
            |t, now| t.object.as_ref().map(|o| degrees(turn_at(o, now.time))),
            |o, v, time| o.rotation = radians(v) - o.spin * time,
        ),
        ObjectValue::Size => {
            drawn(Effect::Place, |t, _| t.object.as_ref().map(|o| numbers(o.scale)), |o, v, _| o.scale = vec3(v))
        }
        ObjectValue::Color => drawn(
            Effect::Looks,
            |t, _| t.object.as_ref().map(|o| numbers(o.material.color)),
            |o, v, _| o.material.color = vec3(v),
        ),
        ObjectValue::Shiny => drawn(
            Effect::Looks,
            |t, _| t.object.as_ref().map(|o| Value::numbers(&[o.material.specular, o.material.shininess])),
            |o, v, _| {
                if let Value::Numbers([s, p, ..]) = v {
                    (o.material.specular, o.material.shininess) = (*s, *p);
                }
            },
        ),
        ObjectValue::Reflect => drawn(
            Effect::Looks,
            |t, _| t.object.as_ref().map(|o| Value::numbers(&[o.material.reflectivity])),
            |o, v, _| {
                if let Value::Numbers([r, ..]) = v {
                    o.material.reflectivity = *r;
                }
            },
        ),
        ObjectValue::Shadow => Row {
            effect: Effect::Looks,
            get: |t, _| t.object.as_ref().map(|o| Value::Switch(o.casts_shadow)),
            set: Setter::Object(|o, v, _| o.casts_shadow = on(v)),
            blend: None,
        },
        ObjectValue::Opacity => drawn(
            Effect::Looks,
            |t, _| t.object.as_ref().map(|o| Value::numbers(&[o.opacity])),
            |o, v, _| o.opacity = first(v),
        ),
        // Read as it draws: its opacity while it follows that.
        ObjectValue::ShadowOpacity => drawn(
            Effect::Looks,
            |t, _| {
                t.object.as_ref().map(|o| {
                    let s = if o.shadow_opacity == SHADOW_FOLLOWS_OPACITY { o.opacity } else { o.shadow_opacity };
                    Value::numbers(&[s])
                })
            },
            |o, v, _| o.shadow_opacity = first(v),
        ),
        ObjectValue::Order => drawn(
            Effect::Looks,
            |t, _| t.object.as_ref().map(|o| Value::numbers(&[o.order])),
            |o, v, _| o.order = first(v),
        ),
        ObjectValue::Visible => {
            switch(Effect::Drawn, |t, _| t.object.as_ref().map(|_| Value::Switch(!t.hidden)), |t, v| t.hidden = !on(v))
        }
        ObjectValue::Solid => switch(
            Effect::Solid,
            |t, _| t.object.as_ref().map(|_| Value::Switch(t.solid.is_some())),
            |t, v| t.solid = on(v).then_some(t.solid_as),
        ),
        ObjectValue::SeeThrough => {
            switch(Effect::Looks, |t, _| Some(Value::Switch(t.see_through)), |t, v| t.see_through = on(v))
        }
        ObjectValue::Spin => drawn(
            Effect::Place,
            |t, _| t.object.as_ref().map(|o| numbers(o.spin)),
            |o, v, time| {
                let v = vec3(v);
                o.rotation += (o.spin - v) * time;
                o.spin = v;
            },
        ),
        ObjectValue::Collectible => {
            switch(Effect::Touch, |t, _| Some(Value::Switch(t.collectible)), |t, v| t.collectible = on(v))
        }
        ObjectValue::Kill => switch(Effect::Touch, |t, _| Some(Value::Switch(t.kill)), |t, v| t.kill = on(v)),
        ObjectValue::Parent => Row {
            effect: Effect::None,
            get: |_, now| Some(Value::Name(now.parent.unwrap_or("none").to_string())),
            set: Setter::ReadOnly,
            blend: None,
        },
        // A physics body's own values (`None`, so an error, on anything else);
        // `Game::put` changes the body itself.
        ObjectValue::Velocity => Row {
            effect: Effect::None,
            get: |_, now| now.body.map(|b| numbers(b.velocity)),
            set: Setter::Body,
            blend: None,
        },
        ObjectValue::Mass => Row {
            effect: Effect::None,
            get: |_, now| now.body.map(|b| Value::numbers(&[b.mass])),
            set: Setter::Body,
            blend: None,
        },
        ObjectValue::Asleep => Row {
            effect: Effect::None,
            get: |_, now| now.body.map(|b| Value::Switch(!b.awake)),
            set: Setter::ReadOnly,
            blend: None,
        },
        // What bodies feel on it: any object with a shape has a surface.
        ObjectValue::Bounce => Row {
            effect: Effect::None,
            get: |t, _| t.object.as_ref().map(|_| Value::numbers(&[t.physics.unwrap_or_default().bounce])),
            set: Setter::Thing(|t, v| t.physics.get_or_insert_with(Default::default).bounce = first(v)),
            blend: None,
        },
        ObjectValue::Friction => Row {
            effect: Effect::None,
            get: |t, _| t.object.as_ref().map(|_| Value::numbers(&[t.physics.unwrap_or_default().friction])),
            set: Setter::Thing(|t, v| t.physics.get_or_insert_with(Default::default).friction = first(v)),
            blend: None,
        },
        // Names need the game's tag list: `Game::put` sets them (`tags.rs`).
        ObjectValue::Tags => Row {
            effect: Effect::None,
            get: |_, now| Some(Value::Name(now.tags.text(&now.tags.set_of(now.slot)))),
            set: Setter::Tags,
            blend: None,
        },
        p if p.is_particle() => super::particle_props::row(p),
        // A walker's own values (`None`, so an error, on anything else; `walkers.rs`).
        ObjectValue::Walk => Row {
            effect: Effect::None,
            get: |_, now| now.walker.map(|w| numbers(w.wanted)),
            set: Setter::Walker,
            blend: None,
        },
        ObjectValue::Grounded => Row {
            effect: Effect::None,
            get: |_, now| now.walker.map(|w| Value::Switch(w.grounded)),
            set: Setter::ReadOnly,
            blend: None,
        },
        ObjectValue::Ground => Row {
            effect: Effect::None,
            get: |_, now| now.walker.map(|w| Value::Name(w.ground.unwrap_or("none").to_string())),
            set: Setter::ReadOnly,
            blend: None,
        },
        ObjectValue::Blocked => Row {
            effect: Effect::None,
            get: |_, now| now.walker.map(|w| Value::Switch(w.blocked)),
            set: Setter::ReadOnly,
            blend: None,
        },
        light => super::light_props::row(light),
    }
}

pub(super) fn first(v: &Value) -> f32 {
    match v {
        Value::Numbers([x, ..]) => *x,
        _ => unreachable!("the table checks a value's kind before setting it"),
    }
}

/// Its turn at `time` in radians: a physics body's from its slide's turn.
fn turn_at(o: &Object, time: f32) -> Vec3 {
    match o.slide.as_ref().and_then(|s| s.turn_quat(time)) {
        Some([x, y, z, w]) => crate::physics::Quat { x, y, z, w }.to_euler(),
        None => o.rotation + o.spin * time,
    }
}

pub(super) fn vec3(v: &Value) -> Vec3 {
    match v {
        Value::Numbers([x, y, z, _]) => Vec3::new(*x, *y, *z),
        _ => unreachable!("the table checks a value's kind before setting it"),
    }
}

/// Moves `o` (and its slide) so it is at `v` at `time`.
pub(super) fn move_to(o: &mut Object, v: &Value, time: f32) {
    let shift = vec3(v) - o.position_at(time);
    o.position += shift;
    if let Some(slide) = o.slide.as_mut() {
        slide.to += shift;
    }
}
