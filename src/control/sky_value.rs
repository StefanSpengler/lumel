//! The rows of the scene's property table for the physical sky: which sky
//! is drawn (`sky-model`), the planet and its air (Rayleigh, Mie, ozone,
//! the ground's albedo), the sun's disc and the sky's brightness. Earth's
//! values by default (Hillaire 2020, table 1); coefficients are written per
//! megametre (1/Mm, so Earth's blue Rayleigh is 33.1), lengths in km.
//! `game::scene_props` puts them into `Environment::atmosphere`; the sky,
//! the sky's light on surfaces, fog and reflections follow, on both renderers.

use super::scene_value::{info, word_info, Info, COLOR};

/// The words `sky-model` takes.
pub const SKY_MODELS: [&str; 2] = ["gradient", "physical"];

const RGB_PER_MM: &[(f32, f32)] = &[(0.0, 1000.0), (0.0, 1000.0), (0.0, 1000.0)];

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the keys'.
pub(super) const ROWS: [Info; 15] = [
    word_info(
        "sky-model",
        &SKY_MODELS,
        "sky-model gradient|physical",
        "gradient: the sky is sky-color, horizon-color and ground-color; physical: the sky is the sun's light \
         scattered by the air below (true sunrise, sunset and twilight colors, a sun disc the air dims and \
         reddens), and it lights surfaces, fog and reflections; sunlight then crosses the same air, so a \
         sun-color the scene sets none of is white (default gradient)",
    ),
    info("planet-radius", &[(100.0, 100000.0)], "planet-radius KM", "the planet's radius in km (default 6360)"),
    info(
        "atmosphere-height",
        &[(1.0, 1000.0)],
        "atmosphere-height KM",
        "how far above the ground the air reaches, km (default 100)",
    ),
    info(
        "rayleigh-scattering",
        RGB_PER_MM,
        "rayleigh-scattering R G B",
        "how much the air's molecules scatter each color at the ground, per megametre: blue most makes a blue \
         sky and red sunsets (default 5.802 13.558 33.1)",
    ),
    info(
        "rayleigh-height",
        &[(0.1, 100.0)],
        "rayleigh-height KM",
        "the height over which that thins out by e, km (default 8)",
    ),
    info(
        "mie-scattering",
        &[(0.0, 1000.0)],
        "mie-scattering N",
        "how much haze (dust, droplets) scatters, every color alike, at the ground, per megametre: more is a \
         whiter, hazier sky (default 3.996)",
    ),
    info(
        "mie-absorption",
        &[(0.0, 1000.0)],
        "mie-absorption N",
        "how much that haze swallows, per megametre (default 0.444)",
    ),
    info(
        "mie-height",
        &[(0.01, 100.0)],
        "mie-height KM",
        "the height over which haze thins out by e, km (default 1.2)",
    ),
    info(
        "mie-anisotropy",
        &[(-0.99, 0.99)],
        "mie-anisotropy G",
        "which way haze scatters: toward 1 forward (a bright glow round the sun), 0 every way, below 0 back \
         (default 0.8)",
    ),
    info(
        "ozone-absorption",
        RGB_PER_MM,
        "ozone-absorption R G B",
        "how much the ozone layer (25 km up) swallows each color at its peak, per megametre: it keeps twilight \
         blue (default 0.65 1.881 0.085)",
    ),
    info(
        "ground-albedo",
        COLOR,
        "ground-albedo R G B",
        "how much light the planet's ground sends back, each 0 to 1: the sky below the horizon and the light \
         bouncing into the air (default 0.3 0.3 0.3)",
    ),
    info(
        "sun-disc-size",
        &[(0.0, 20.0)],
        "sun-disc-size DEG",
        "the sun disc's width in degrees across; 0: no disc (default 0.545)",
    ),
    info(
        "sun-disc-brightness",
        &[(0.0, 100000.0)],
        "sun-disc-brightness N",
        "how many times brighter than sunlight the disc is before the air dims it (default 30)",
    ),
    info(
        "sky-brightness",
        &[(0.0, 100.0)],
        "sky-brightness N",
        "everything the physical sky sends but the disc is times this, its light on surfaces too (default 1)",
    ),
    info(
        "aerial-scale",
        &[(0.0, 10000.0)],
        "aerial-scale N",
        "how many metres of air each metre to a surface counts as: the physical sky's air dims what is far and \
         lays its own light over it (aerial perspective), as far as 32 km of air; above 1 a small scene looks \
         as hazy as a big one; 0: off (default 1)",
    ),
];
