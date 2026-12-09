//! The finish rows of the property table (`prop_table.rs` has the rest):
//! how each physically based material property of an object is read and
//! set (`scene::Finish`). They are numbers on the drawn object, so they
//! blend between frames like `color`; setting one stores the object's own
//! finish (copied first if another object shares it).

use super::prop_table::{first, vec3};
use super::props::{Effect, ObjectValue, Row, Setter, Value};

/// A row reading and setting one finish field of the drawn object.
macro_rules! field {
    (|$f:ident| $get:expr, |$g:ident, $v:ident| $set:expr) => {
        Row {
            effect: Effect::Looks,
            get: |t, _| {
                t.object.as_ref().map(|o| {
                    let $f = o.material.finish();
                    $get
                })
            },
            set: Setter::Object(|o, $v, _| {
                let $g = o.material.finish_mut();
                $set;
            }),
            blend: Some(|o, $v, _| {
                let $g = o.material.finish_mut();
                $set;
            }),
        }
    };
}

/// How the game reads and changes finish property `prop`.
pub fn row(prop: ObjectValue) -> Row {
    use ObjectValue as P;
    match prop {
        P::Metallic => field!(|f| Value::numbers(&[f.metallic]), |f, v| f.metallic = first(v)),
        P::Roughness => field!(|f| Value::numbers(&[f.roughness]), |f, v| f.roughness = first(v)),
        P::Reflectance => field!(|f| Value::numbers(&[f.reflectance]), |f, v| f.reflectance = first(v)),
        P::Emissive => {
            field!(|f| Value::numbers(&[f.emissive.x, f.emissive.y, f.emissive.z]), |f, v| f.emissive = vec3(v))
        }
        P::EmissiveBrightness => {
            field!(|f| Value::numbers(&[f.emissive_brightness]), |f, v| f.emissive_brightness = first(v))
        }
        P::NormalScale => field!(|f| Value::numbers(&[f.normal_scale]), |f, v| f.normal_scale = first(v)),
        P::OcclusionStrength => {
            field!(|f| Value::numbers(&[f.occlusion_strength]), |f, v| f.occlusion_strength = first(v))
        }
        P::Cutout => field!(|f| Value::numbers(&[f.cutout]), |f, v| f.cutout = first(v)),
        other => unreachable!("{} is not a finish property", other.name()),
    }
}
