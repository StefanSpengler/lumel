//! The rows of the property table ([`PROPS`]): each object property with
//! its type, ranges, form, meaning, the words people try for it, what else
//! changes with it, and how it is read and set. `props.rs` holds the types
//! and the recipe for adding one.

use super::props::{range, Effect, Now, Prop, Range, Setter, Type, Value};
use super::Thing;
use crate::math::Vec3;
use crate::scene::Object;

const ANY: &[Range] = &[range(-1.0e9, 1.0e9)];
const FAR: f32 = 100_000.0;

/// A switch of the game's own (not drawn).
const fn switch(
    (name, form): (&'static str, &'static str),
    meaning: &'static str,
    also: &'static [&'static str],
    effect: Effect,
    get: fn(&Thing, &Now) -> Option<Value>,
    set: fn(&mut Thing, &Value),
) -> Prop {
    Prop {
        name,
        kind: Type::Switch,
        ranges: ANY,
        form,
        meaning,
        also,
        effect,
        get,
        set: Setter::Thing(set),
        blend: None,
    }
}

/// A number property of the drawn object, so it blends.
#[allow(clippy::too_many_arguments)]
const fn drawn(
    name: &'static str,
    kind: Type,
    ranges: &'static [Range],
    form: &'static str,
    meaning: &'static str,
    also: &'static [&'static str],
    effect: Effect,
    get: fn(&Thing, &Now) -> Option<Value>,
    set: fn(&mut Object, &Value, f32),
) -> Prop {
    Prop { name, kind, ranges, form, meaning, also, effect, get, set: Setter::Object(set), blend: Some(set) }
}

/// Every object property, in the order `inspect` lists them and tweens run.
pub const PROPS: &[Prop] = &[
    Prop {
        name: "name",
        kind: Type::Text,
        ranges: ANY,
        form: "name",
        meaning: "its name (read-only; copies are \"TEMPLATE #N\")",
        also: &["called"],
        effect: Effect::None,
        get: |t, _| Some(Value::Text(t.name.clone())),
        set: Setter::ReadOnly,
        blend: None,
    },
    Prop {
        name: "at",
        kind: Type::Vec3,
        ranges: &[range(-FAR, FAR)],
        form: "at X Y Z",
        meaning: "where its centre is now (a mover's slide moves with it)",
        also: &["position", "pos", "place", "location", "move"],
        effect: Effect::Place,
        get: |t, now| Some(Value::Vec3(t.object.as_ref().map_or(t.at, |o| o.position_at(now.time)))),
        set: Setter::At,
        blend: Some(move_to),
    },
    drawn(
        "turn",
        Type::Angles,
        &[range(-1.0e6, 1.0e6)],
        "turn X Y Z",
        "rotation now in degrees about X, Y and Z (a spin goes on from it)",
        &["rotation", "rotate", "angle", "angles", "orientation"],
        Effect::Place,
        |t, now| t.object.as_ref().map(|o| Value::Vec3(o.rotation + o.spin * now.time)),
        |o, v, time| o.rotation = vec3(v) - o.spin * time,
    ),
    drawn(
        "size",
        Type::Vec3,
        &[Range { lo: 0.0, hi: 10_000.0, above: true }],
        "size X Y Z",
        "scale along X, Y and Z (a box is 1 m a side)",
        &["scale", "scaling", "dimensions"],
        Effect::Place,
        |t, _| t.object.as_ref().map(|o| Value::Vec3(o.scale)),
        |o, v, _| o.scale = vec3(v),
    ),
    drawn(
        "color",
        Type::Color,
        &[range(0.0, 1.0)],
        "color R G B",
        "base color, each 0 to 1 (a checker's first color; multiplies a texture)",
        &["colour", "tint", "rgb"],
        Effect::Looks,
        |t, _| t.object.as_ref().map(|o| Value::Vec3(o.material.color)),
        |o, v, _| o.material.color = vec3(v),
    ),
    drawn(
        "shiny",
        Type::Pair,
        &[range(0.0, 100.0), range(1.0, 10_000.0)],
        "shiny STRENGTH POWER",
        "the sun's highlight: strength 0 to 100, power 1 to 10000",
        &["specular", "shininess", "gloss"],
        Effect::Looks,
        |t, _| t.object.as_ref().map(|o| Value::Pair([o.material.specular, o.material.shininess])),
        |o, v, _| {
            if let Value::Pair([s, p]) = v {
                (o.material.specular, o.material.shininess) = (*s, *p);
            }
        },
    ),
    drawn(
        "reflect",
        Type::Number,
        &[range(0.0, 1.0)],
        "reflect AMOUNT",
        "how much it mirrors the sky, 0 to 1",
        &["reflectivity", "mirror"],
        Effect::Looks,
        |t, _| t.object.as_ref().map(|o| Value::Number(o.material.reflectivity)),
        |o, v, _| {
            if let Value::Number(r) = v {
                o.material.reflectivity = *r;
            }
        },
    ),
    Prop {
        name: "shadow",
        kind: Type::Switch,
        ranges: ANY,
        form: "shadow on|off",
        meaning: "whether it casts a shadow",
        also: &["shadows", "casts-shadow"],
        effect: Effect::Looks,
        get: |t, _| t.object.as_ref().map(|o| Value::Switch(o.casts_shadow)),
        set: Setter::Object(|o, v, _| o.casts_shadow = v == &Value::Switch(true)),
        blend: None,
    },
    switch(
        ("visible", "visible on|off"),
        "whether it is drawn (a hidden object is still solid and touched)",
        &["hidden", "show", "hide", "shown", "draw"],
        Effect::Drawn,
        |t, _| t.object.as_ref().map(|_| Value::Switch(!t.hidden)),
        |t, v| t.hidden = v != &Value::Switch(true),
    ),
    switch(
        ("solid", "solid on|off"),
        "whether a walking player collides with it (on: as its level shape, or its turned box)",
        &["collide", "collides", "collision"],
        Effect::Solid,
        |t, _| t.object.as_ref().map(|_| Value::Switch(t.solid.is_some())),
        |t, v| t.solid = (v == &Value::Switch(true)).then_some(t.solid_as),
    ),
    switch(
        ("see-through", "see-through on|off"),
        "cameras look through it and never pull in for it",
        &["seethrough", "transparent"],
        Effect::Looks,
        |t, _| Some(Value::Switch(t.see_through)),
        |t, v| t.see_through = v == &Value::Switch(true),
    ),
    drawn(
        "spin",
        Type::Vec3,
        &[range(-100.0, 100.0)],
        "spin X Y Z",
        "radians a second about each axis (its turn now stays where it is)",
        &["spinning", "angular", "rotate-speed"],
        Effect::Place,
        |t, _| t.object.as_ref().map(|o| Value::Vec3(o.spin)),
        |o, v, time| {
            let v = vec3(v);
            o.rotation += (o.spin - v) * time;
            o.spin = v;
        },
    ),
    switch(
        ("collectible", "collectible on|off"),
        "touching it scores 1 and removes it",
        &["collect", "pickup", "coin"],
        Effect::Touch,
        |t, _| Some(Value::Switch(t.collectible)),
        |t, v| t.collectible = v == &Value::Switch(true),
    ),
    switch(
        ("kill", "kill on|off"),
        "touching it sends the player back to the start",
        &["deadly", "hurt", "lava"],
        Effect::Touch,
        |t, _| Some(Value::Switch(t.kill)),
        |t, v| t.kill = v == &Value::Switch(true),
    ),
    Prop {
        name: "parent",
        kind: Type::Text,
        ranges: ANY,
        form: "parent",
        meaning: "the object it is attached to, or none (read-only: attach and detach change it)",
        also: &["attached", "attached-to", "owner"],
        effect: Effect::None,
        get: |_, now| Some(Value::Text(now.parent.unwrap_or("none").to_string())),
        set: Setter::ReadOnly,
        blend: None,
    },
];

pub(super) fn vec3(v: &Value) -> Vec3 {
    match v {
        Value::Vec3(v) => *v,
        _ => unreachable!("the table checks a value's type before setting it"),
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
