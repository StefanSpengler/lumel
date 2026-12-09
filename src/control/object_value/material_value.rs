//! The finish rows of the object property list: names, values, ranges and
//! meanings of the physically based material properties (what each does
//! is `scene::Finish`, the model `render::brdf`). Kept apart so the main
//! list stays short; [`ObjectValue`] reads these rows after its own and
//! before the particle ones.

use super::{info, Info, ObjectValue};

/// The finish properties, in the order of [`ObjectValue::ALL`] (after the
/// main rows, before the particle ones) and of a saved object's lines.
pub const MATERIAL_PROPERTIES: [ObjectValue; 8] = [
    ObjectValue::Metallic,
    ObjectValue::Roughness,
    ObjectValue::Reflectance,
    ObjectValue::Emissive,
    ObjectValue::EmissiveBrightness,
    ObjectValue::NormalScale,
    ObjectValue::OcclusionStrength,
    ObjectValue::Cutout,
];

/// A finish property's name as scripts write it (no dashes), or `None` for any other.
pub fn script_name(p: ObjectValue) -> Option<&'static str> {
    Some(match p {
        ObjectValue::EmissiveBrightness => "emissive_brightness",
        ObjectValue::NormalScale => "normal_scale",
        ObjectValue::OcclusionStrength => "occlusion_strength",
        _ => return None,
    })
}

pub(super) const INFO: [Info; 8] = [
    info(
        "metallic",
        1,
        &[(0.0, 1.0)],
        true,
        "metallic AMOUNT",
        "0: a non-metal (paint, plastic, stone, wood), 1: a metal, whose color is what it reflects; between \
         only for blends and dirt on metal (default 0)",
        &["metal", "metalness", "metallicity"],
    ),
    info(
        "roughness",
        1,
        &[(0.0, 1.0)],
        true,
        "roughness AMOUNT",
        "how rough the surface is: 0 a mirror (sharp reflections, tiny bright highlights), 1 fully rough \
         (no reflections, broad highlights; default 0.5)",
        &["rough", "smoothness", "glossiness", "gloss", "shiny", "specular", "shininess"],
    ),
    info(
        "reflectance",
        1,
        &[(0.0, 1.0)],
        true,
        "reflectance AMOUNT",
        "how much a non-metal reflects head-on, 0.16 x AMOUNT squared: 0.5 is 4% (most materials, the \
         default), 0.35 water, 1 gems (16%); grazing angles always reflect more",
        &["reflect", "reflectivity", "mirror", "ior", "f0"],
    ),
    info(
        "emissive",
        3,
        &[(0.0, 1.0)],
        true,
        "emissive R G B",
        "the color of light it gives off, each 0 to 1, times emissive-brightness, lit or not (default 0 0 0: \
         none)",
        &["emission", "emit", "glow", "self-illumination", "emissive-color"],
    ),
    info(
        "emissive-brightness",
        1,
        &[(0.0, 100_000.0)],
        true,
        "emissive-brightness AMOUNT",
        "what emissive is times, in the units of lights: 1 is as bright as a white matte surface lit head-on \
         by a light of brightness 1 (the sun is 1.6; default 1)",
        &["emissive-strength", "emission-strength", "glow-brightness", "emissive-intensity"],
    ),
    info(
        "normal-scale",
        1,
        &[(0.0, 10.0)],
        true,
        "normal-scale AMOUNT",
        "how strongly the normal map bends the surface: 0 flat, 1 as drawn (default 1)",
        &["bump", "bumpiness", "normal-strength", "normal-intensity"],
    ),
    info(
        "occlusion-strength",
        1,
        &[(0.0, 1.0)],
        true,
        "occlusion-strength AMOUNT",
        "how much the occlusion map darkens the sky's light in creases, 0 to 1 (default 1)",
        &["ao", "ambient-occlusion", "occlusion"],
    ),
    info(
        "cutout",
        1,
        &[(0.0, 1.0)],
        true,
        "cutout THRESHOLD",
        "alpha cutout: where the texture's alpha is below THRESHOLD the surface isn't there (no color, depth \
         or shadow), for leaves, grass, fences and hair; 0.5 suits most images, 0 is off (the default)",
        &["alpha-cutoff", "alpha-test", "alpha-clip", "alphacutoff", "alpha-mask", "cutoff", "clip-alpha"],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_finish_rows_line_up_with_the_list() {
        let first = ObjectValue::Metallic as usize;
        assert_eq!(&ObjectValue::ALL[first..first + MATERIAL_PROPERTIES.len()], &MATERIAL_PROPERTIES);
        assert_eq!(ObjectValue::ALL[first + MATERIAL_PROPERTIES.len()], ObjectValue::Particles);
        for p in MATERIAL_PROPERTIES {
            assert!(p.is_material() && p.settable() && p.blends(), "{}", p.name());
            assert_eq!(script_name(p).unwrap_or(p.name()).replace('_', "-"), p.name());
        }
        assert!(!ObjectValue::Color.is_material() && !ObjectValue::Particles.is_material());
        assert_eq!(ObjectValue::closest("shininess"), Some(ObjectValue::Roughness), "the old line's words");
        assert_eq!(ObjectValue::closest("reflect"), Some(ObjectValue::Reflectance));
        assert_eq!(ObjectValue::Emissive.read(&["1", "0.5", "2"]).unwrap_err().0, "out_of_range");
    }
}
