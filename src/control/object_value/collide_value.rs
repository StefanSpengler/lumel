//! The layer and contact rows of the object property list: the layers an
//! object is in, which layers it collides with and is touched by, how far
//! its touch reaches, and a physics body's speed limits (what each does is
//! `collision::Filter`, `game::layers` and `physics`). Kept apart so the
//! main list stays short; [`ObjectValue`] reads these rows last.

use super::{info, Info, ObjectValue, SWITCH};

/// These properties, in the order of [`ObjectValue::ALL`] (last) and of a saved object's lines.
pub const COLLIDE_PROPERTIES: [ObjectValue; 6] = [
    ObjectValue::Layers,
    ObjectValue::CollidesWith,
    ObjectValue::TouchedBy,
    ObjectValue::TouchReach,
    ObjectValue::MaxSpeed,
    ObjectValue::PushOutSpeed,
];

/// The ones that take layer names (`all`, `none` or names; `layers` takes names or `default`).
pub fn takes_layers(p: ObjectValue) -> bool {
    matches!(p, ObjectValue::Layers | ObjectValue::CollidesWith | ObjectValue::TouchedBy)
}

/// One of these properties' name as scripts write it (no dashes), or `None` for any other.
pub fn script_name(p: ObjectValue) -> Option<&'static str> {
    Some(match p {
        ObjectValue::CollidesWith => "collides_with",
        ObjectValue::TouchedBy => "touched_by",
        ObjectValue::TouchReach => "touch_reach",
        ObjectValue::MaxSpeed => "max_speed",
        ObjectValue::PushOutSpeed => "push_out_speed",
        _ => return None,
    })
}

pub(super) const INFO: [Info; 6] = [
    info(
        "layers",
        0,
        SWITCH,
        true,
        "layers NAME...|default",
        "the layers it is in (default: the layer default; a layer line sets them): cameras' hide, \
         collides-with, touched-by and queries' layers filter all read them",
        &["layer", "collision-layer", "category", "categories"],
    ),
    info(
        "collides-with",
        0,
        SWITCH,
        true,
        "collides-with LAYER...|all|none",
        "the layers it collides with (default all): two things collide only when each one's layers are in \
         the other's collides-with (the walking player is in default and collides with all); for solids, \
         walkers and physics bodies",
        &["collision-mask", "mask", "collide-with", "collides-against"],
    ),
    info(
        "touched-by",
        0,
        SWITCH,
        true,
        "touched-by LAYER...|all|none",
        "the layers whose touch it feels (default all; the player touches as the layer default)",
        &["touch-mask", "touch-layers", "touchable-by", "touch-with"],
    ),
    info(
        "touch-reach",
        1,
        &[(0.0, 100.0)],
        true,
        "touch-reach METRES",
        "how far outside its box a touch still counts, 0 to 100, on top of the toucher's own reach (a flying \
         camera's 0.4 m, a walking body's 0.05 m; default 0)",
        &["touch-radius", "touch-distance", "touch-range", "pickup-radius"],
    ),
    Info {
        above: true,
        ..info(
            "max-speed",
            1,
            &[(0.0, 100_000.0)],
            true,
            "max-speed METRES-A-SECOND",
            "a physics body's fastest speed (default 200)",
            &["speed-limit", "max-velocity", "terminal-velocity", "maxspeed"],
        )
    },
    Info {
        above: true,
        ..info(
            "push-out-speed",
            1,
            &[(0.0, 10_000.0)],
            true,
            "push-out-speed METRES-A-SECOND",
            "how fast a physics body's overlap is pushed out; a pair of bodies uses the lower (default 3)",
            &["depenetration", "depenetration-speed", "separation-speed", "pushout-speed"],
        )
    },
];
