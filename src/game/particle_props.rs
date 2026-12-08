//! The particle rows of the property table (`prop_table.rs` has the rest):
//! how each particle property of an object is read and set. They change the
//! object's particle part (`particles.rs`), which `Game::put` keeps by
//! slot; any object gets one by setting `particles` (on, off or burst) and
//! loses it with `particles none`. Reading any other particle property of
//! an object without one is an error that says how to give it one.

use super::prop_table::{first, vec3};
use super::props::{Effect, ObjectValue, Row, Setter, Value};
use crate::math::Vec3;
use crate::particles::{Area, Emitter, Space, Swarm};

type Getter = fn(&super::Thing, &super::props::Now) -> Option<Value>;

fn numbers(v: Vec3) -> Value {
    Value::numbers(&[v.x, v.y, v.z])
}

fn word(v: &Value) -> &str {
    match v {
        Value::Name(w) => w,
        _ => unreachable!("the table checks a value's kind before setting it"),
    }
}

/// The first `N` numbers of a value.
fn many<const N: usize>(v: &Value) -> [f32; N] {
    match v {
        Value::Numbers(n) => std::array::from_fn(|i| n[i]),
        _ => [0.0; N],
    }
}

/// Two numbers smallest first, written in either order (`particle-life 3 1` is 1 to 3).
fn low_high(v: &Value) -> [f32; 2] {
    let [a, b] = many(v);
    [a.min(b), a.max(b)]
}

/// A particle row: read through the object's particle part, set on its emitter.
fn row_of(get: Getter, set: fn(&mut Option<Swarm>, &Value)) -> Row {
    Row { effect: Effect::None, get, set: Setter::Particles(set), blend: None }
}

/// A row reading and setting one emitter field.
macro_rules! field {
    (|$e:ident| $get:expr, |$f:ident, $v:ident| $set:expr) => {
        row_of(
            |_, now| {
                now.particles.map(|s| {
                    let $e: &Emitter = &s.emitter;
                    $get
                })
            },
            |p, $v| {
                if let Some(s) = p {
                    let $f: &mut Emitter = &mut s.emitter;
                    $set;
                }
            },
        )
    };
}

/// A whole number from a value (counts and seeds; the table checks the range).
fn whole(v: &Value) -> u32 {
    first(v) as u32
}

/// How the game reads and changes particle property `prop`.
pub fn row(prop: ObjectValue) -> Row {
    use ObjectValue as P;
    match prop {
        P::Particles => row_of(
            |_, now| {
                Some(Value::Name(now.particles.map_or("none", |s| if s.emitter.on { "on" } else { "off" }).into()))
            },
            |p, v| match word(v) {
                "none" => *p = None,
                w => {
                    let s = p.get_or_insert_with(|| Swarm::new("", Emitter { on: false, ..Emitter::default() }));
                    let was = s.emitter.on;
                    match w {
                        "on" => s.emitter.on = true,
                        "off" => s.emitter.on = false,
                        _ => {}
                    }
                    // Turning on fires its burst, as an emitter that starts on does; `burst` fires one now.
                    if w == "burst" || (w == "on" && !was) {
                        s.burst();
                    }
                }
            },
        ),
        P::ParticleRate => field!(|e| Value::numbers(&[e.rate]), |e, v| e.rate = first(v)),
        P::ParticleBurst => field!(|e| Value::numbers(&[e.burst as f32]), |e, v| e.burst = whole(v)),
        P::ParticleLife => field!(|e| Value::numbers(&e.life), |e, v| e.life = low_high(v)),
        P::ParticleSpeed => field!(|e| Value::numbers(&e.speed), |e, v| e.speed = low_high(v)),
        P::ParticleDirection => field!(|e| numbers(e.direction), |e, v| e.direction = vec3(v)),
        P::ParticleSpread => field!(|e| Value::numbers(&[e.spread]), |e, v| e.spread = first(v)),
        P::ParticleGravity => field!(|e| numbers(e.gravity), |e, v| e.gravity = vec3(v)),
        P::ParticleDrag => field!(|e| Value::numbers(&[e.drag]), |e, v| e.drag = first(v)),
        P::ParticleSize => field!(|e| Value::numbers(&e.size), |e, v| e.size = many(v)),
        P::ParticleColor => field!(|e| numbers(e.color), |e, v| e.color = vec3(v)),
        P::ParticleColorEnd => {
            field!(|e| numbers(e.color_end.unwrap_or(e.color)), |e, v| e.color_end = Some(vec3(v)))
        }
        P::ParticleBrightness => field!(|e| Value::numbers(&[e.brightness]), |e, v| e.brightness = first(v)),
        P::ParticleLit => field!(|e| Value::numbers(&[e.lit]), |e, v| e.lit = first(v)),
        P::ParticleOpacity => field!(|e| Value::numbers(&e.opacity), |e, v| e.opacity = many(v)),
        P::ParticleBlend => field!(|e| Value::numbers(&[e.blend]), |e, v| e.blend = first(v)),
        P::ParticleArea => field!(|e| numbers(e.area), |e, v| e.area = vec3(v)),
        P::ParticleAreaShape => field!(|e| Value::Name(e.area_shape.name().into()), |e, v| e.area_shape =
            Area::from_name(word(v)).unwrap_or(Area::Box)),
        P::ParticleSpace => row_of(
            |_, now| now.particles.map(|s| Value::Name(s.emitter.space.name().into())),
            |p, v| {
                if let Some(s) = p {
                    s.set_space(Space::from_name(word(v)).unwrap_or(Space::World));
                }
            },
        ),
        // Above 0: a value below 1 still allows one.
        P::ParticleMax => field!(|e| Value::numbers(&[e.max as f32]), |e, v| e.max = whole(v).max(1)),
        P::ParticleSeed => field!(|e| Value::numbers(&[e.seed as f32]), |e, v| e.seed = whole(v)),
        P::ParticleStretch => field!(|e| Value::numbers(&[e.stretch]), |e, v| e.stretch = first(v)),
        P::ParticleSoft => field!(|e| Value::numbers(&[e.soft]), |e, v| e.soft = first(v)),
        P::ParticleCount => Row {
            effect: Effect::None,
            get: |_, now| now.particles.map(|s| Value::numbers(&[s.particles.len() as f32])),
            set: Setter::ReadOnly,
            blend: None,
        },
        other => unreachable!("{} is not a particle property", other.name()),
    }
}
