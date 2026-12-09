//! The `player-*` rows of the scene's property table ([`SceneValue`]): how
//! walking, jumping, flying and turning feel, the walking body's size, where
//! it falls out of the world and the drawn body's color. They are scene
//! properties like the sun, so a scene's lines, `set scene`, blends, tracks
//! and scripts' `get_scene` and `set_scene` change them with no code of
//! their own; `game::scene_props` keeps them as a
//! [`WalkSettings`](super::walk::WalkSettings) the game hands the player
//! before each step. Each default is today's constant exactly, so a scene
//! that sets none moves and draws the same bits as before.
//!
//! [`SceneValue`]: super::scene_value::SceneValue

use super::scene_value::{info, Info, COLOR};

/// The rows, in [`SceneValue::ALL`](super::scene_value::SceneValue::ALL) order after the fog.
pub(super) const ROWS: [Info; 22] = [
    info("player-walk-speed", &[(0.0, 100.0)], "player-walk-speed M", "top walking speed, metres a second (default 5)"),
    info(
        "player-run-speed",
        &[(0.0, 100.0)],
        "player-run-speed M",
        "top speed with run held, metres a second (default 9)",
    ),
    info(
        "player-jump-height",
        &[(0.01, 100.0)],
        "player-jump-height M",
        "how high a held jump lifts the body, metres; with player-jump-time it sets gravity, 2 x height / time^2 \
         (default 1.5)",
    ),
    info(
        "player-jump-time",
        &[(0.05, 10.0)],
        "player-jump-time S",
        "seconds from leaving the ground to the top of a held jump (default 0.4)",
    ),
    info(
        "player-fall-gravity",
        &[(0.1, 20.0)],
        "player-fall-gravity N",
        "gravity is this many times stronger falling than rising (default 1.8)",
    ),
    info(
        "player-jump-cut",
        &[(1.0, 20.0)],
        "player-jump-cut N",
        "gravity is this many times stronger rising with jump let go, so a tap jumps lower; 1: every jump is \
         full height (default 3)",
    ),
    info(
        "player-ground-accel",
        &[(0.0, 1000.0)],
        "player-ground-accel M",
        "speeding up on the ground, metres a second each second (default 60)",
    ),
    info(
        "player-ground-decel",
        &[(0.0, 1000.0)],
        "player-ground-decel M",
        "slowing to a stop on the ground with nothing held, metres a second each second (default 50)",
    ),
    info(
        "player-air-accel",
        &[(0.0, 1000.0)],
        "player-air-accel M",
        "speeding up in the air, metres a second each second (default 30)",
    ),
    info(
        "player-air-decel",
        &[(0.0, 1000.0)],
        "player-air-decel M",
        "slowing down in the air with nothing held, metres a second each second (default 15)",
    ),
    info(
        "player-coyote-time",
        &[(0.0, 2.0)],
        "player-coyote-time S",
        "a jump still works this many seconds after walking off a ledge, in whole steps (default 0.1)",
    ),
    info(
        "player-jump-buffer",
        &[(0.0, 2.0)],
        "player-jump-buffer S",
        "a jump pressed this many seconds before landing still happens, in whole steps (default 0.1)",
    ),
    info(
        "player-step-up",
        &[(0.0, 10.0)],
        "player-step-up M",
        "the highest ledge the body walks up without jumping, metres (default 0.3)",
    ),
    info(
        "player-slope-limit",
        &[(0.0, 89.0)],
        "player-slope-limit DEGREES",
        "the steepest slope the body walks up; steeper ones slide it off (default 45)",
    ),
    info("player-fly-speed", &[(0.0, 1000.0)], "player-fly-speed M", "flying speed, metres a second (default 5)"),
    info(
        "player-fly-fast-speed",
        &[(0.0, 1000.0)],
        "player-fly-fast-speed M",
        "flying speed with run held, metres a second (default 14)",
    ),
    info(
        "player-key-turn-speed",
        &[(0.0, 3600.0)],
        "player-key-turn-speed DEGREES",
        "how fast the turn keys (the arrows) turn the view, degrees a second; the mouse has its own \
         (default about 103.13, which is 1.8 radians)",
    ),
    info(
        "player-height",
        &[(0.1, 50.0)],
        "player-height M",
        "the walking body's height, metres; it collides as an upright capsule (default 1.8)",
    ),
    info("player-radius", &[(0.05, 10.0)], "player-radius M", "the walking body's radius, metres (default 0.35)"),
    info(
        "player-eye-height",
        &[(0.0, 50.0)],
        "player-eye-height M",
        "the eyes (the camera) above the feet, metres; changed while walking, the feet stay where they are \
         (default 1.6)",
    ),
    info(
        "player-fall-limit",
        &[(-100000.0, 100000.0)],
        "player-fall-limit Y",
        "below this height a walking body has fallen out of the world and starts again (default -50)",
    ),
    info(
        "player-color",
        COLOR,
        "player-color R G B",
        "the drawn body's color in scenes with cameras, each 0 to 1 (default 0.95 0.5 0.2)",
    ),
];
