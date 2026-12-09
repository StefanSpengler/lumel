//! The rows of the scene's property table for bounce light (`bounce-light`
//! and `bounce-light-*`; not `bounce`, an object's physics): light from
//! surfaces lighting others, carried by a volume of probes.
//! `game::scene_props` puts them into `Environment::bounce`;
//! `render::bounce` draws it, on every renderer.

use super::scene_value::{info, Info, SWITCH};

const POSITION: &[(f32, f32)] = &[(-100_000.0, 100_000.0), (-100_000.0, 100_000.0), (-100_000.0, 100_000.0)];
const SIZE: &[(f32, f32)] = &[(0.0, 100_000.0), (0.0, 100_000.0), (0.0, 100_000.0)];

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the physical sky's.
pub(super) const ROWS: [Info; 9] = [
    info(
        "bounce-light",
        SWITCH,
        "bounce-light on|off",
        "light that hits a surface lights the surfaces around it (the sun's, lamps', glowing things'), taking \
         their color, and the sky's light darkens where the sky is hidden (under eaves, inside, in corners): a \
         volume of probes, traced by the graphics card where it traces rays (Direct3D 12), else by the \
         processor; the same light on every renderer (default off)",
    ),
    info(
        "bounce-light-intensity",
        &[(0.0, 10.0)],
        "bounce-light-intensity N",
        "how strong the light from surfaces is, 0 to 10 (default 1: as it really bounces; 0: off, the plain \
         sky light)",
    ),
    info(
        "bounce-light-center",
        POSITION,
        "bounce-light-center X Y Z",
        "the middle of the probe volume, metres (default 0 0 0)",
    ),
    info(
        "bounce-light-size",
        SIZE,
        "bounce-light-size X Y Z",
        "the probe volume's size, metres; past it the plain sky light takes over within one spacing (default 0 0 \
         0: around every opaque object, a spacing wider each way, laid out again only when they leave it)",
    ),
    info(
        "bounce-light-spacing",
        &[(0.05, 100.0)],
        "bounce-light-spacing M",
        "metres between probes: smaller is finer and slower; widened to keep at most 32,768 probes (default 1)",
    ),
    info(
        "bounce-light-rays",
        &[(16.0, 1024.0)],
        "bounce-light-rays N",
        "rays each probe sends per update, 16 to 1024: more is smoother and slower (default 128)",
    ),
    info(
        "bounce-light-update",
        &[(0.0, 32768.0)],
        "bounce-light-update N",
        "probes updated each frame after the first, in turn, so moving light and objects follow: the whole \
         volume over count / N frames; each frame's tracing time grows with N. After a jump in the light (the \
         sun turned or a lamp switched at once), 8 times N until every probe is new. Where the processor \
         traces, at most 2,048 rays' worth a frame (16 probes at 128 rays), to keep the frame in budget \
         (default 64; 0: never again, a bake)",
    ),
    info(
        "bounce-light-count",
        &[(1.0, 8.0)],
        "bounce-light-count N",
        "how many times light bounces in the first update, 1 to 8; above 1, later updates keep bouncing it \
         (default 2)",
    ),
    info(
        "bounce-light-bias",
        &[(0.0, 1.0)],
        "bounce-light-bias N",
        "how far a surface reads the probes from, off itself toward the eye, as a share of the spacing: more \
         stops light and shade leaking through thin walls, too much blurs it (default 0.25)",
    ),
];
