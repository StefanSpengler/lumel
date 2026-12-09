//! The rows of the scene's property table for the screen's own shadows
//! (`scene::ao`): ambient occlusion (`ao`, `ao-...`) and contact shadows
//! (`contact-shadows`, `contact-shadow-...`). Off by default; `game::scene_props`
//! puts them into `Environment::ao` and `Environment::contact`, and both
//! renderers draw them the same.

use super::scene_value::{info, Info, SWITCH};

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the physical sky's.
pub(super) const ROWS: [Info; 11] = [
    info(
        "ao",
        SWITCH,
        "ao on|off",
        "ambient occlusion: the sky's light and its reflection kept out of corners, creases, gaps and where \
         things meet the ground, worked out from the depth of what shows; never the sun or lamps; turns the \
         depth prepass on (default off)",
    ),
    info(
        "ao-intensity",
        &[(0.0, 4.0)],
        "ao-intensity N",
        "the occlusion raised to this power: 1 as measured, above 1 darker, 0 none and the pass skipped \
         (default 1)",
    ),
    info("ao-radius", &[(0.01, 20.0)], "ao-radius M", "how far around a point occluders count, in metres (default 1)"),
    info(
        "ao-thickness",
        &[(0.01, 20.0)],
        "ao-thickness M",
        "how thick every occluder is taken to be, in metres: thin things (posts, leaves) darken only what is \
         close behind them (default 0.5)",
    ),
    info(
        "ao-samples",
        &[(1.0, 4.0), (1.0, 8.0)],
        "ao-samples DIRECTIONS STEPS",
        "directions searched round each pixel, 1 to 4 (each both ways), and samples along each way, 1 to 8: \
         more is smoother and slower (default 2 4)",
    ),
    info(
        "ao-resolution",
        &[(1.0, 2.0)],
        "ao-resolution N",
        "pixels per side of one occlusion sample: 1 one per pixel, 2 one per 2x2 block, a quarter of the work, \
         spread back across depth edges (default 1)",
    ),
    info(
        "contact-shadows",
        SWITCH,
        "contact-shadows on|off",
        "small sharp sun shadows the shadow maps miss (a lantern on a step, a bench leg on grass): a short \
         march towards the sun through the depth of what shows; turns the depth prepass on; not drawn with \
         sun-shadow-rays, which are exact already (default off)",
    ),
    info(
        "contact-shadow-intensity",
        &[(0.0, 1.0)],
        "contact-shadow-intensity N",
        "how much of the sun a contact shadow takes away, 0 to 1 (default 1; 0: the pass is skipped)",
    ),
    info(
        "contact-shadow-length",
        &[(0.01, 10.0)],
        "contact-shadow-length M",
        "how far the march goes towards the sun, in metres: the longest contact shadow (default 0.5)",
    ),
    info(
        "contact-shadow-thickness",
        &[(0.005, 10.0)],
        "contact-shadow-thickness M",
        "how thick a surface in the way is taken to be, in metres: less keeps shadows off what is far \
         behind a thin thing (default 0.15)",
    ),
    info(
        "contact-shadow-steps",
        &[(4.0, 32.0)],
        "contact-shadow-steps N",
        "samples along the march, 4 to 32: more catches thinner things and is slower (default 12)",
    ),
];
