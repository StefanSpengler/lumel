//! Camera shake and noise, added on top of where the camera is after its
//! walls and blends, so it never feeds back into following, collision or
//! a switch. Each camera has `trauma` (0 to 1): anything adds to it (`add
//! camera NAME trauma A`, from an object with a falloff, a script, a
//! track) and it falls by `trauma-decay` a second. How much it shakes is
//! `trauma ^ trauma-power` (squared by default, so small hits stay small),
//! plus a constant `noise-level` (a hand-held drift), at most 1, times the
//! scene's `shake-scale` (a player's setting; 0 turns all shake off).
//! That share of `shake-angles` (yaw, pitch, roll, degrees) and
//! `shake-offset` (right, up, back, metres) moves the view, each axis by
//! its own smooth noise at `shake-frequency` a second.
//!
//! The noise is stateless: value noise over a hash of (camera, axis,
//! lattice point) (Eiserloh's SquirrelNoise5), sampled at the world step,
//! so a replay shakes the same and a frame between steps blends two steps'
//! shakes like any other pose. No clock, no random state.

use super::view::Pose;
use crate::control::command::{Command, SceneValue, Value};
use crate::control::STEPS_PER_SECOND;
use crate::math::Vec3;
use crate::scene_file::Tuning;

/// Eiserloh's SquirrelNoise5: 32 well-mixed bits for a position and a seed.
pub fn squirrel(position: i32, seed: u32) -> u32 {
    let mut m = (position as u32).wrapping_mul(0xd2a8_0a3f);
    m = m.wrapping_add(seed);
    m ^= m >> 9;
    m = m.wrapping_add(0xa884_f197);
    m ^= m >> 11;
    m = m.wrapping_mul(0x6c73_6f4b);
    m ^= m >> 13;
    m = m.wrapping_add(0xb79f_3abb);
    m ^= m >> 15;
    m = m.wrapping_mul(0x1b56_c4f5);
    m ^= m >> 17;
    m
}

/// Smooth noise from -1 to 1 at `x` lattice units: the hashed values of the
/// two lattice points around it, blended with smoothstep.
pub fn noise(x: f64, seed: u32) -> f32 {
    let at = x.floor();
    let t = (x - at) as f32;
    let i = at as i64 as i32;
    let value = |i: i32| squirrel(i, seed) as f32 / u32::MAX as f32 * 2.0 - 1.0;
    let (a, b) = (value(i), value(i.wrapping_add(1)));
    a + (b - a) * t * t * (3.0 - 2.0 * t)
}

/// How much a camera shakes now, 0 to 1 (before the scene's scale).
pub fn amount(t: &Tuning) -> f32 {
    let trauma = if t.trauma > 0.0 { t.trauma.powf(t.trauma_power) } else { 0.0 };
    (trauma + t.noise_level).min(1.0)
}

/// The shake of camera `seed` at world step `step`: a turn (yaw, pitch,
/// roll, radians) and a move (right, up, back of the view, metres). Zero
/// when nothing shakes.
pub fn at(t: &Tuning, scale: f32, seed: u32, step: u64) -> (Vec3, Vec3) {
    let s = amount(t) * scale;
    if s <= 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let x = step as f64 * t.shake_frequency as f64 / STEPS_PER_SECOND as f64;
    let axis = |k: u32| noise(x, seed.wrapping_mul(6).wrapping_add(k).wrapping_mul(0x9e37_79b9));
    let turn = Vec3::new(axis(0), axis(1), axis(2));
    let turn = Vec3::new(turn.x * t.shake_angles.x, turn.y * t.shake_angles.y, turn.z * t.shake_angles.z) * s;
    let shift = if t.shake_offset == Vec3::ZERO {
        Vec3::ZERO
    } else {
        let n = Vec3::new(axis(3), axis(4), axis(5));
        Vec3::new(n.x * t.shake_offset.x, n.y * t.shake_offset.y, n.z * t.shake_offset.z) * s
    };
    (turn, shift)
}

impl super::Cameras {
    /// Every camera's trauma falls by its decay for one step.
    pub(super) fn settle_trauma(&mut self) {
        for rig in &mut self.setup.rigs {
            let t = &mut rig.tune;
            if t.trauma > 0.0 {
                t.trauma = (t.trauma - t.trauma_decay * crate::control::STEP).max(0.0);
            }
        }
    }

    /// `pose` of camera `i` with its shake at this step on top (none: as it was).
    pub(super) fn shaken(&self, i: usize, pose: Pose, game: &super::Game) -> Pose {
        let t = &self.setup.rigs[i].tune;
        if amount(t) <= 0.0 {
            return Pose { shake: Vec3::ZERO, jolt: Vec3::ZERO, ..pose };
        }
        let scale = match game.scene_property(SceneValue::ShakeScale) {
            Value::Numbers([s, ..]) => s,
            _ => 1.0,
        };
        let (shake, jolt) = at(t, scale, i as u32, game.steps());
        Pose { shake, jolt, ..pose }
    }
}

impl super::Game {
    /// An `add camera ... from OBJECT INNER OUTER` as the plain add the camera
    /// feels: its amount times the falloff of the camera's distance from the
    /// object's centre (the live view, a shown camera's place, else its `at`).
    /// Any other command comes back as it is.
    pub(super) fn felt(&self, command: &Command) -> Result<Command, String> {
        let Command::Add { kind, name, prop, amount, from: Some((object, inner, outer)) } = command else {
            return Ok(command.clone());
        };
        let cameras = self.cameras().ok_or_else(|| format!("this world has no cameras, so it can't '{command}'"))?;
        let i =
            cameras.setup().find(name).ok_or_else(|| format!("there is no camera called '{name}' in this scene"))?;
        let at = super::target::box_of(self, object, &mut None, self.rules.time)
            .ok_or_else(|| format!("there is no object called '{object}' in this scene"))?
            .center();
        let share = falloff((cameras.position_of(i) - at).length(), *inner, *outer);
        let amount = amount.map(|a| a * share);
        Ok(Command::Add { kind: *kind, name: name.clone(), prop: *prop, amount, from: None })
    }
}

impl super::Cameras {
    /// Where camera `i` is now: the live view, a shown camera's place, else its `at` line.
    pub fn position_of(&self, i: usize) -> Vec3 {
        if i == self.live_index() {
            return self.now.camera().position;
        }
        match self.shown.iter().find(|s| s.index == i) {
            Some(s) => s.now.camera().position,
            None => self.setup.rigs[i].at,
        }
    }
}

/// A share of an impulse felt `distance` metres from where it started:
/// all of it within `inner`, none past `outer`, eased between.
pub fn falloff(distance: f32, inner: f32, outer: f32) -> f32 {
    if distance <= inner {
        1.0
    } else if distance >= outer {
        0.0
    } else {
        let u = 1.0 - (distance - inner) / (outer - inner);
        u * u * (3.0 - 2.0 * u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_mixes_and_the_noise_is_smooth_within_minus_one_to_one() {
        assert_ne!(squirrel(0, 0), squirrel(1, 0));
        assert_ne!(squirrel(0, 0), squirrel(0, 1));
        assert_eq!(squirrel(7, 3), squirrel(7, 3), "stateless");
        let mut last = noise(0.0, 9);
        let (mut low, mut high) = (0.0f32, 0.0f32);
        for i in 1..2000 {
            let v = noise(i as f64 * 0.01, 9);
            assert!((-1.0..=1.0).contains(&v));
            assert!((v - last).abs() < 0.04, "no jumps between close samples");
            (low, high, last) = (low.min(v), high.max(v), v);
        }
        assert!(low < -0.4 && high > 0.4, "it covers the range: {low} {high}");
        assert_eq!(noise(3.0, 9), squirrel(3, 9) as f32 / u32::MAX as f32 * 2.0 - 1.0, "lattice points exactly");
    }

    #[test]
    fn trauma_squared_by_default_noise_adds_and_scale_zero_stops_it() {
        let mut t = Tuning { trauma: 0.5, ..Tuning::default() };
        assert!((amount(&t) - 0.25).abs() < 1e-6);
        t.noise_level = 0.9;
        assert_eq!(amount(&t), 1.0, "at most 1");
        assert_eq!(at(&Tuning::default(), 1.0, 0, 100), (Vec3::ZERO, Vec3::ZERO), "no trauma, no shake");
        assert_eq!(at(&t, 0.0, 0, 100), (Vec3::ZERO, Vec3::ZERO), "shake-scale 0");
        let (turn, shift) = at(&t, 1.0, 0, 100);
        assert!(turn != Vec3::ZERO && shift == Vec3::ZERO, "turns only, unless an offset is set");
        assert!(turn.x.abs() <= t.shake_angles.x + 1e-6);
        assert_ne!(at(&t, 1.0, 0, 100), at(&t, 1.0, 1, 100), "each camera its own noise");
        assert_eq!((falloff(1.0, 2.0, 10.0), falloff(10.0, 2.0, 10.0), falloff(6.0, 2.0, 10.0)), (1.0, 0.0, 0.5));
    }
}
