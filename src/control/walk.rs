//! How walking feels, as pure maths: one fixed step turns the settings, what
//! is held, whether the body stands on something and its current motion into
//! the next motion and how far to travel this step. Nothing here knows about
//! objects: whatever moves the body (a placeholder floor in `walking`, later
//! move-and-slide) consumes `travel` and says whether it stands on ground.
//!
//! Gravity comes from the jump: a jump reaching `jump_height` in `time_to_top`
//! needs gravity `2h / t^2` and a launch speed of `2h / t`. Each step moves by
//! the average of the velocity at its start and end, which is exact for
//! constant acceleration, so the top of the jump is the chosen height. On the
//! way down gravity is `fall_gravity` times stronger, and while rising with
//! jump let go (a short jump) `cut_gravity` times. Jumps start on the press, not the hold:
//! a press counts for `jump_buffer` seconds before the body can jump, and the
//! body can still jump for `coyote_time` seconds after leaving the ground.
//! Timers are whole steps (60 a second), so their edges are exact.
//!
//! # How to tune walking
//!
//! A game tunes them in its files: every field is a `player-*` scene
//! property (`control::scene_value`, `game::scene_props`), so lines, `set
//! scene`, tracks and scripts change them; the game hands them to the
//! [`Player`](super::Player) before each step. Change a default in
//! `WalkSettings::default` only to change every game, keeping its one-line
//! reason true, then fix the numbers the tests in `walk/tests.rs` work out
//! by hand (each says how). A new behaviour: a field with its reason, its
//! maths in [`step`] (pure, no clock), its scene property, and one test that
//! pins its edges in whole steps.

use super::{FAST_MOVE_SPEED, MOVE_SPEED, STEPS_PER_SECOND, TURN_SPEED};
use crate::collision::{Capsule, BODY_HEIGHT, BODY_RADIUS, EYE_HEIGHT, FALL_LIMIT};
use crate::math::Vec3;

/// Seconds per step, as the walk maths uses it.
const DT: f32 = 1.0 / STEPS_PER_SECOND as f32;

/// The numbers that make the player move the way it does (walking, flying,
/// turning with keys) and its walking body's size. Lengths in metres, times
/// in seconds, accelerations in metres per second squared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkSettings {
    /// Top speed on foot.
    pub walk_speed: f32,
    /// Top speed with Shift held.
    pub run_speed: f32,
    /// How high a held jump lifts the body.
    pub jump_height: f32,
    /// Seconds from leaving the ground to the top of a held jump.
    pub time_to_top: f32,
    /// Gravity is this many times stronger when falling.
    pub fall_gravity: f32,
    /// And this many times stronger when rising with jump let go (a short jump).
    pub cut_gravity: f32,
    /// Speeding up towards the wanted speed, and slowing to a stop with nothing held.
    pub ground_acceleration: f32,
    pub ground_deceleration: f32,
    pub air_acceleration: f32,
    pub air_deceleration: f32,
    /// A jump still works this long after walking off a ledge.
    pub coyote_time: f32,
    /// A jump pressed this long before the body can jump still happens.
    pub jump_buffer: f32,
    /// The highest ledge walked up without jumping (used by move-and-slide).
    pub step_up: f32,
    /// The steepest walkable slope in degrees (used by move-and-slide).
    pub slope_limit: f32,
    /// Flying speed, and with Shift held.
    pub fly_speed: f32,
    pub fly_fast_speed: f32,
    /// Radians per second the arrow keys turn the view.
    pub turn_speed: f32,
    /// The walking body: a capsule this wide (radius) and tall, its eyes this far above its feet.
    pub radius: f32,
    pub height: f32,
    pub eye_height: f32,
    /// Below this height a walking body has fallen out of the world and starts again.
    pub fall_limit: f32,
}

impl Default for WalkSettings {
    /// Starting values, each to be tuned in play (most feel advice is expert
    /// practice, not measured). The card ids are the collision research's.
    fn default() -> Self {
        WalkSettings {
            // The fly speed, so G never changes the pace.
            walk_speed: 5.0,
            // Clearly faster (1.8x) without outrunning a 0.1 s stop by much.
            run_speed: 9.0,
            // Clears a 1 m ledge with room to spare.
            jump_height: 1.5,
            // 24 whole steps, so the top lands exactly on a step; gravity 18.75 m/s^2.
            time_to_top: 0.4,
            // Falls feel decided: down in 0.3 s instead of 0.4 [GF-02, GF-03].
            fall_gravity: 1.8,
            // A tap is a 0.6 m hop, 40% of a held jump, so the hold clearly sets the height [GF-04].
            cut_gravity: 3.0,
            // Top walking speed in 5 steps (0.08 s): responsive.
            ground_acceleration: 60.0,
            // Stops from walking in 0.1 s, far under the 0.5 s that feels sluggish [GF-14].
            ground_deceleration: 50.0,
            // Half the ground rate in the air [GF-16], tuned apart from the ground [GF-15].
            air_acceleration: 30.0,
            // Low, so a jump keeps its speed across a gap.
            air_deceleration: 15.0,
            // 6 steps: forgiving at a ledge without a visible float [GF-06].
            coyote_time: 0.1,
            // 6 steps: a press just before landing still jumps [GF-07].
            jump_buffer: 0.1,
            // Kerbs and stairs up to 0.3 m walk up; anything higher needs a jump [KC-06].
            step_up: 0.3,
            // 45 degrees: ramps walk, steeper slides off.
            slope_limit: 45.0,
            fly_speed: MOVE_SPEED,
            fly_fast_speed: FAST_MOVE_SPEED,
            turn_speed: TURN_SPEED,
            radius: BODY_RADIUS,
            height: BODY_HEIGHT,
            eye_height: EYE_HEIGHT,
            fall_limit: FALL_LIMIT,
        }
    }
}

impl WalkSettings {
    /// The walking body with its eyes at `eyes`.
    pub fn body(&self, eyes: Vec3) -> Capsule {
        Capsule::standing(eyes - Vec3::new(0.0, self.eye_height, 0.0), self.radius, self.height)
    }

    /// Gravity while rising with jump held, from the jump's height and time to the top.
    pub fn gravity(&self) -> f32 {
        2.0 * self.jump_height / (self.time_to_top * self.time_to_top)
    }

    /// Upward speed at the start of a jump.
    pub fn jump_speed(&self) -> f32 {
        2.0 * self.jump_height / self.time_to_top
    }

    /// Steps after leaving the ground in which a jump still works.
    pub fn coyote_steps(&self) -> u32 {
        steps(self.coyote_time)
    }

    /// Steps before the body can jump in which a press still counts.
    pub fn buffer_steps(&self) -> u32 {
        steps(self.jump_buffer)
    }
}

/// Seconds to the nearest whole number of steps.
fn steps(seconds: f32) -> u32 {
    (seconds * STEPS_PER_SECOND as f32).round().max(0.0) as u32
}

/// What the player asks for during one step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WalkInput {
    /// The wanted direction on the ground, length 1 (or zero: stand still).
    pub direction: Vec3,
    pub run: bool,
    pub jump: bool,
}

/// The wanted ground direction for a camera turned `yaw` radians, with
/// `forward` (W minus S) and `right` (D minus A) each -1, 0 or 1. Only the
/// turn counts, never the look up or down, and diagonals are not faster.
/// Sine and cosine are the engine's own (`script::math`), not the
/// platform's, so a replay walks the same on every PC.
pub fn direction(yaw: f32, forward: f32, right: f32) -> Vec3 {
    let (sin, cos) = sin_cos(yaw);
    let wanted = Vec3::new(sin, 0.0, -cos) * forward + Vec3::new(cos, 0.0, sin) * right;
    if wanted.length() > 0.0 {
        wanted.normalize()
    } else {
        Vec3::ZERO
    }
}

/// The body's motion between steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// Metres per second at the end of the last step.
    pub velocity: Vec3,
    /// Steps left in which a jump still works after leaving the ground.
    pub coyote: u32,
    /// Steps left in which a jump press still waits to happen.
    pub buffer: u32,
    /// Jump was held in the last step (a new press is held now, not then).
    pub jump_held: bool,
}

/// One step's result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub motion: Motion,
    /// Where to move the body this step, in metres.
    pub travel: Vec3,
    /// A jump started this step.
    pub jumped: bool,
}

/// One fixed step of walking. `on_ground` is whether the body stood on
/// something at the end of the last step.
pub fn step(settings: &WalkSettings, input: &WalkInput, on_ground: bool, motion: Motion) -> Step {
    let s = settings;
    let pressed = input.jump && !motion.jump_held;
    // A press waits this step and `buffer_steps` more.
    let mut buffer = if pressed { s.buffer_steps() + 1 } else { motion.buffer };
    let can_jump = on_ground || motion.coyote > 0;
    let mut coyote = if on_ground { s.coyote_steps() } else { motion.coyote.saturating_sub(1) };

    // Standing: no speed into the ground (or the body would creep down ramps).
    let mut rise = if on_ground { 0.0 } else { motion.velocity.y };
    let jumped = buffer > 0 && can_jump;
    if jumped {
        (rise, buffer, coyote) = (s.jump_speed(), 0, 0);
    }
    buffer = buffer.saturating_sub(1);
    let new_rise = if on_ground && !jumped {
        0.0
    } else {
        let gravity = match (rise > 0.0, input.jump) {
            (true, true) => s.gravity(),
            (true, false) => s.gravity() * s.cut_gravity,
            (false, _) => s.gravity() * s.fall_gravity,
        };
        rise - gravity * DT
    };

    let flat = Vec3::new(motion.velocity.x, 0.0, motion.velocity.z);
    let wanted = input.direction * if input.run { s.run_speed } else { s.walk_speed };
    let (speed_up, slow_down) = if on_ground {
        (s.ground_acceleration, s.ground_deceleration)
    } else {
        (s.air_acceleration, s.air_deceleration)
    };
    let rate = if input.direction.length() > 0.0 { speed_up } else { slow_down };
    let new_flat = move_towards(flat, wanted, rate * DT);

    let travel =
        Vec3::new((flat.x + new_flat.x) * 0.5 * DT, (rise + new_rise) * 0.5 * DT, (flat.z + new_flat.z) * 0.5 * DT);
    let velocity = Vec3::new(new_flat.x, new_rise, new_flat.z);
    Step { motion: Motion { velocity, coyote, buffer, jump_held: input.jump }, travel, jumped }
}

/// The sine and cosine of `angle` (radians) from the engine's own maths,
/// the same bits on every machine.
pub fn sin_cos(angle: f32) -> (f32, f32) {
    let a = angle as f64;
    (crate::script::math::sin(a) as f32, crate::script::math::cos(a) as f32)
}

/// The cosine of the steepest walkable slope, `degrees`, for collision's `walkable`.
pub fn walkable(degrees: f32) -> f32 {
    sin_cos(degrees.to_radians()).1
}

/// `from` moved towards `to` by at most `most`.
fn move_towards(from: Vec3, to: Vec3, most: f32) -> Vec3 {
    let gap = to - from;
    let length = gap.length();
    if length <= most {
        to
    } else {
        from + gap * (most / length)
    }
}

#[cfg(test)]
mod tests;
