//! The rows of the scene's property table for the fog beyond its density
//! (`fog-density` is in `scene_value.rs`): its height and how fast it thins
//! going up, how it scatters the sun's and lamps' light (strength, colour,
//! which way), the light volume that draws that light with its shadows
//! (reach, quality) and a fixed noise that makes it uneven.
//! `game::scene_props` puts them into `Environment::fog`; both renderers
//! draw them (`render::fog`, `render::fog_volume`; card: `gpu/fog.rs`).

use super::scene_value::{info, word_info, Info, COLOR};
use crate::scene::FogQuality;

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the physical sky's.
pub(super) const ROWS: [Info; 9] = [
    info(
        "fog-height",
        &[(-10000.0, 10000.0)],
        "fog-height M",
        "the height, metres, at which the fog is as thick as fog-density; it thins above and thickens below as \
         fog-falloff says (default 0)",
    ),
    info(
        "fog-falloff",
        &[(0.0, 10.0)],
        "fog-falloff N",
        "how fast the fog thins going up, per metre: 0 the same at every height, 0.5 a low ground fog that \
         halves every 1.4 m (default 0)",
    ),
    info(
        "fog-anisotropy",
        &[(-0.99, 0.99)],
        "fog-anisotropy G",
        "which way the fog scatters the sun's and lamps' light: toward 1 forward, bright looking toward the \
         light; 0 every way alike; below 0 back (default 0.6)",
    ),
    info(
        "fog-light",
        &[(0.0, 100.0)],
        "fog-light N",
        "how strongly the fog scatters the sun's and lamps' light toward the eye, with their shadows: light \
         shafts, glowing lamps in the air; 1 is physical, more is brighter; 0 skips it, no cost unless \
         fog-noise is on (default 0)",
    ),
    info(
        "fog-albedo",
        COLOR,
        "fog-albedo R G B",
        "the colour of the light the fog scatters, each 0 to 1 (default 1 1 1)",
    ),
    info(
        "fog-distance",
        &[(1.0, 2000.0)],
        "fog-distance M",
        "how far from the camera, metres, the fog's light and shafts reach; farther things only fade into the \
         fog's own colour, with no shafts (default 64)",
    ),
    word_info(
        "fog-quality",
        &FogQuality::NAMES,
        "fog-quality low|medium|high",
        "how finely the fog's light is worked out: low 16-pixel columns and 32 slices, medium 10 and 48 with \
         two samples each, high 8 and 64 with two; finer is sharper shafts and slower (default medium)",
    ),
    info(
        "fog-noise",
        &[(0.0, 1.0)],
        "fog-noise N",
        "how uneven the fog is, 0 to 1: a fixed pattern of thicker and thinner patches, the same every frame, \
         out to fog-distance (farther the fog is smooth); with fog-light 0 it still builds the fog's volume, \
         at its cost (default 0: smooth)",
    ),
    info("fog-noise-size", &[(0.1, 1000.0)], "fog-noise-size M", "the size of those patches, metres (default 4)"),
];

#[cfg(test)]
mod tests {
    use super::super::scene_value::SceneValue;

    #[test]
    fn past_its_reach_the_help_says_lit_fog_fades_into_its_own_colour() {
        // Lit fog hides what lies past fog-distance behind the fog's own colour (`render::fog::color`),
        // not the horizon's, which only fog without light fades into.
        let meaning = SceneValue::FogDistance.meaning();
        assert!(meaning.contains("fog's own colour") && !meaning.contains("horizon"), "{meaning}");
    }
}
