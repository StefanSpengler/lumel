//! The particle rows of the object property list: names, values, ranges and
//! meanings of `particles` and the `particle-...` properties (what each does
//! is `crate::particles::Emitter`). Kept apart so the main list stays short;
//! [`ObjectValue`] reads these rows after its own.

use super::{info, Info, ObjectValue, FAR, SWITCH};

/// The words `particles` takes: `burst` fires one burst and leaves it on or off.
pub const PARTICLE_WORDS: &[&str] = &["on", "off", "burst", "none"];

/// The particle properties a scene file's lines set, in the order of
/// [`ObjectValue::ALL`] (after the light ones); `particle-count`, read-only, follows them.
pub const PARTICLE_PROPERTIES: [ObjectValue; 23] = [
    ObjectValue::Particles,
    ObjectValue::ParticleRate,
    ObjectValue::ParticleBurst,
    ObjectValue::ParticleLife,
    ObjectValue::ParticleSpeed,
    ObjectValue::ParticleDirection,
    ObjectValue::ParticleSpread,
    ObjectValue::ParticleGravity,
    ObjectValue::ParticleDrag,
    ObjectValue::ParticleSize,
    ObjectValue::ParticleColor,
    ObjectValue::ParticleColorEnd,
    ObjectValue::ParticleBrightness,
    ObjectValue::ParticleLit,
    ObjectValue::ParticleOpacity,
    ObjectValue::ParticleBlend,
    ObjectValue::ParticleArea,
    ObjectValue::ParticleAreaShape,
    ObjectValue::ParticleSpace,
    ObjectValue::ParticleMax,
    ObjectValue::ParticleSeed,
    ObjectValue::ParticleStretch,
    ObjectValue::ParticleSoft,
];

/// Their names as scripts write them (no dashes), in the same order.
const SCRIPT_NAMES: [&str; 23] = [
    "particles",
    "particle_rate",
    "particle_burst",
    "particle_life",
    "particle_speed",
    "particle_direction",
    "particle_spread",
    "particle_gravity",
    "particle_drag",
    "particle_size",
    "particle_color",
    "particle_color_end",
    "particle_brightness",
    "particle_lit",
    "particle_opacity",
    "particle_blend",
    "particle_area",
    "particle_area_shape",
    "particle_space",
    "particle_max",
    "particle_seed",
    "particle_stretch",
    "particle_soft",
];

/// A particle property's name as scripts write it (`particle_rate`).
pub fn script_name(p: ObjectValue) -> Option<&'static str> {
    if p == ObjectValue::ParticleCount {
        return Some("particle_count");
    }
    PARTICLE_PROPERTIES.iter().position(|q| *q == p).map(|i| SCRIPT_NAMES[i])
}

/// The words a particle property that takes a word takes.
pub fn words(p: ObjectValue) -> Option<&'static [&'static str]> {
    match p {
        ObjectValue::Particles => Some(PARTICLE_WORDS),
        ObjectValue::ParticleAreaShape => Some(crate::particles::Area::WORDS),
        ObjectValue::ParticleSpace => Some(crate::particles::Space::WORDS),
        _ => None,
    }
}

const COUNT: (f32, f32) = (0.0, crate::particles::MAX_COUNT as f32);

pub(super) const INFO: [Info; 24] = [
    info(
        "particles",
        0,
        SWITCH,
        true,
        "particles on|off|burst|none",
        "the particles it gives: on makes them (its rate, and a burst as it turns on), off stops making \
         them (live ones fade out), burst makes one burst now, none takes them all away; they move and are \
         copied with the object (with or without a shape)",
        &["particle", "emitter-on", "emit", "emitting", "effects"],
    ),
    info(
        "particle-rate",
        1,
        &[(0.0, 1_000_000.0)],
        true,
        "particle-rate PER-SECOND",
        "new particles a second while on, 0 to 1000000 (default 10)",
        &["emission", "emit-rate", "spawn-rate"],
    ),
    info(
        "particle-burst",
        1,
        &[COUNT],
        true,
        "particle-burst COUNT",
        "particles one burst makes, 0 to 1000000 (default 0): as it turns on, and at each particles burst",
        &["burst", "burst-count"],
    ),
    info(
        "particle-life",
        2,
        &[(0.0, 1000.0)],
        true,
        "particle-life MIN MAX",
        "seconds each lives, picked between the two, 0 to 1000 (default 1 1)",
        &["lifetime", "particle-lifetime", "life"],
    ),
    info(
        "particle-speed",
        2,
        &[(0.0, 10_000.0)],
        true,
        "particle-speed MIN MAX",
        "metres a second each starts with, picked between the two (default 1 1)",
        &["start-speed", "particle-velocity"],
    ),
    info(
        "particle-direction",
        3,
        &[(-FAR, FAR)],
        true,
        "particle-direction X Y Z",
        "the way they start moving, in the object's own turn (default 0 1 0: up; 0 0 0 is up too)",
        &["particle-dir", "emit-direction"],
    ),
    info(
        "particle-spread",
        1,
        &[(0.0, 180.0)],
        true,
        "particle-spread DEGREES",
        "how far from their direction they may start, 0 (all along it) to 180 (every way; default 0)",
        &["particle-cone", "particle-angle", "spread"],
    ),
    info(
        "particle-gravity",
        3,
        &[(-10_000.0, 10_000.0)],
        true,
        "particle-gravity X Y Z",
        "what pulls them, metres a second squared, in the world (local space: the object's frame; \
         default 0 0 0)",
        &["particle-acceleration", "particle-force"],
    ),
    info(
        "particle-drag",
        1,
        &[(0.0, 1000.0)],
        true,
        "particle-drag AMOUNT",
        "how fast they slow down, 0 to 1000: each step the speed is divided by 1 + drag / 60 (default 0)",
        &["particle-damping", "particle-friction"],
    ),
    info(
        "particle-size",
        4,
        &[(0.0, 10_000.0)],
        true,
        "particle-size A B C D",
        "size in metres when born, a third and two thirds through its life, and as it dies, straight lines \
         between (default 0.2 0.2 0.2 0.2)",
        &["particle-scale", "particle-radius"],
    ),
    info(
        "particle-color",
        3,
        &[(0.0, 1.0)],
        true,
        "particle-color R G B",
        "colour when born, each 0 to 1 (default 1 1 1)",
        &["particle-colour", "particle-tint", "particle-start-color"],
    ),
    info(
        "particle-color-end",
        3,
        &[(0.0, 1.0)],
        true,
        "particle-color-end R G B",
        "colour as it dies, each 0 to 1, a straight line from particle-color (default: particle-color, \
         following it until set)",
        &["particle-colour-end", "particle-end-color"],
    ),
    info(
        "particle-brightness",
        1,
        &[(0.0, 100_000.0)],
        true,
        "particle-brightness AMOUNT",
        "its colour's light is times this, 0 to 100000: above 1 glows (default 1)",
        &["particle-glow", "particle-intensity", "particle-emission"],
    ),
    info(
        "particle-lit",
        1,
        &[(0.0, 1.0)],
        true,
        "particle-lit AMOUNT",
        "0: its colour is its own light (fire, sparks); 1: lit by the sun and sky's fill like a matte dot \
         (smoke, dust; no shadows); between blends (default 0)",
        &["particle-lighting", "particle-shade"],
    ),
    info(
        "particle-opacity",
        4,
        &[(0.0, 1.0)],
        true,
        "particle-opacity A B C D",
        "opacity when born, a third and two thirds through its life, and as it dies, each 0 to 1 \
         (default 1 1 1 0)",
        &["particle-alpha", "particle-fade"],
    ),
    info(
        "particle-blend",
        1,
        &[(0.0, 1.0)],
        true,
        "particle-blend AMOUNT",
        "0: covers what is behind it (smoke, dust); 1: adds its light to it (fire, sparks, magic); \
         between: both (default 0)",
        &["particle-additive", "blend-mode", "particle-mode"],
    ),
    info(
        "particle-area",
        3,
        &[(0.0, FAR)],
        true,
        "particle-area X Y Z",
        "the size in metres of the area they start in, around the object's centre in its own turn \
         (default 0 0 0: one point)",
        &["particle-box", "emit-area", "particle-shape-size"],
    ),
    info(
        "particle-area-shape",
        0,
        SWITCH,
        true,
        "particle-area-shape box|ball",
        "the area's shape: a box, or a ball (an egg for unequal sizes) that size across (default box)",
        &["particle-shape", "emit-shape"],
    ),
    info(
        "particle-space",
        0,
        SWITCH,
        true,
        "particle-space world|local",
        "world: they stay where they were born as the object moves on; local: they move and turn with it \
         (default world)",
        &["particle-local", "simulation-space"],
    ),
    Info {
        above: true,
        ..info(
            "particle-max",
            1,
            &[COUNT],
            true,
            "particle-max COUNT",
            "at most this many alive, above 0 to 1000000: new ones past it are not made (default 1000)",
            &["particle-limit", "max-particles"],
        )
    },
    info(
        "particle-seed",
        1,
        &[(0.0, 16_777_216.0)],
        true,
        "particle-seed N",
        "a whole number mixed with its name into the particles' random numbers (default 0)",
        &["particle-random", "random-seed"],
    ),
    info(
        "particle-stretch",
        1,
        &[(0.0, 100.0)],
        true,
        "particle-stretch SECONDS",
        "draws each as long as this many seconds of its motion, along it on screen (sparks, rain); \
         0 a square (default 0)",
        &["particle-streak", "velocity-stretch", "particle-trail"],
    ),
    info(
        "particle-soft",
        1,
        &[(0.0, 1000.0)],
        true,
        "particle-soft METRES",
        "how far in front of a surface it fades out, so it never shows a hard edge there; 0 a hard cut \
         (default 0.3)",
        &["soft-particles", "particle-softness", "depth-fade"],
    ),
    info(
        "particle-count",
        1,
        &[COUNT],
        false,
        "particle-count",
        "how many of its particles are alive now (read-only: rates, bursts and lives change it)",
        &["particles-alive", "alive", "live-particles"],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_particle_rows_line_up_with_the_list_and_script_names() {
        let collide = super::super::COLLIDE_PROPERTIES;
        let first = ObjectValue::ALL.len() - collide.len() - PARTICLE_PROPERTIES.len() - 1;
        let lines = &ObjectValue::ALL[first..first + PARTICLE_PROPERTIES.len()];
        assert_eq!(lines, &PARTICLE_PROPERTIES, "the particle properties come after the finish");
        let count = first + PARTICLE_PROPERTIES.len();
        assert_eq!(ObjectValue::ALL[count], ObjectValue::ParticleCount, "then the read-only count");
        assert_eq!(&ObjectValue::ALL[count + 1..], &collide, "then the layer and contact properties, last");
        assert!(!ObjectValue::ParticleCount.settable() && PARTICLE_PROPERTIES.iter().all(|p| p.settable()));
        for (i, p) in ObjectValue::ALL.into_iter().enumerate() {
            assert_eq!(p as usize, i, "ALL is in declaration order");
            assert_eq!(p.is_particle(), (first..=count).contains(&i));
            assert_eq!(p.is_collide(), i > count);
        }
        for p in PARTICLE_PROPERTIES {
            assert!(p.name().starts_with("particle"), "{}", p.name());
            assert_eq!(script_name(p).map(|s| s.replace('_', "-")), Some(p.name().to_string()));
        }
        assert_eq!(
            ObjectValue::Particles.read(&["BURST"]).unwrap(),
            crate::control::command::Value::Name("burst".into())
        );
        assert_eq!(ObjectValue::ParticleSpace.read(&["orbit"]).unwrap_err().0, "syntax");
        assert_eq!(ObjectValue::closest("lifetime"), Some(ObjectValue::ParticleLife));
        assert_eq!(ObjectValue::closest("particle-coun"), Some(ObjectValue::ParticleCount));
        for p in ObjectValue::ALL {
            for also in p.info().also {
                let named = ObjectValue::from_name(also);
                assert!(named.map_or(true, |q| q == p), "{also} is also {named:?}'s name");
            }
        }
    }
}
