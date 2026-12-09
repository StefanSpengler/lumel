//! Noise blocks while the game runs: smooth deterministic noise added on
//! top of one number property of a camera, an object or the scene
//! (`scene_file::noise` has the block, `control::noise_command` its
//! properties). Each number `i` of the property shows
//! `base + scale[i] * amount * noise-scale * n_i`, with `n_i` value noise
//! from -1 to 1 over a hash of (seed, i, lattice point) (Eiserloh's
//! SquirrelNoise5), its phase moving `frequency` lattice points a second.
//! The scene's `noise-scale` (a player's setting) scales every noise.
//!
//! The base stays the property's own value: at the start of each world step
//! the noise comes off again (unless something set the property since, which
//! then is the new base), so rules, scripts, tweens and tracks see and change
//! the plain value; after the world's step the noise goes back on. A camera's
//! goes on inside the cameras' step, after their blends and tracks and before
//! they place themselves, so the view shows it. `amount` falls by its `decay`
//! half-life, and `set noise`/`add noise` change any of its properties, eased
//! over seconds. No clock, no random state: a replay shakes the same.

use super::cameras::Cameras;
use super::Game;
use crate::control::command::{Command, Ease, Numbers, SceneValue, Value};
use crate::control::noise_command::{NoiseTarget, NoiseValue};
use crate::control::STEPS_PER_SECOND;
use crate::scene_file::noise::NoiseRig;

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

/// One noise block running.
#[derive(Clone, Debug)]
pub(super) struct Noise {
    pub(super) rig: NoiseRig,
    /// Lattice points travelled so far.
    phase: f64,
    /// The world step it last moved on at.
    moved_at: u64,
    ramps: Vec<Ramp>,
    /// The property's own value and what it showed with the noise on, while on.
    pub(super) on: Option<(Numbers, Numbers)>,
}

#[derive(Clone, Debug)]
struct Ramp {
    prop: NoiseValue,
    from: Numbers,
    to: Numbers,
    start: u64,
    steps: u64,
    ease: Ease,
}

impl Noise {
    pub(super) fn new(rig: NoiseRig) -> Noise {
        Noise { rig, phase: 0.0, moved_at: 0, ramps: Vec::new(), on: None }
    }

    fn value(&self, p: NoiseValue) -> Numbers {
        self.rig.values[p as usize]
    }

    /// What it adds to each number of its property now (`scale` the scene's noise-scale).
    pub(super) fn offset(&self, scale: f32) -> Numbers {
        let strength = self.value(NoiseValue::Amount)[0] * scale;
        let mut out = [0.0; 4];
        if strength == 0.0 {
            return out;
        }
        let size = self.value(NoiseValue::Scale);
        for (i, o) in out.iter_mut().enumerate().take(self.rig.target.count().min(3)) {
            if size[i] != 0.0 {
                *o = size[i] * strength * noise(self.phase, squirrel(i as i32, self.rig.seed));
            }
        }
        out
    }

    /// One world step on: blends, decay and phase move.
    fn advance(&mut self, now: u64) {
        let done: Vec<(NoiseValue, Numbers)> = self
            .ramps
            .iter()
            .map(|r| {
                let k = now.saturating_sub(r.start).min(r.steps);
                let t = r.ease.apply(k as f32 / r.steps as f32);
                (r.prop, std::array::from_fn(|i| r.from[i] + (r.to[i] - r.from[i]) * t))
            })
            .collect();
        for (p, v) in done {
            self.rig.values[p as usize] = v;
        }
        self.ramps.retain(|r| now < r.start + r.steps);
        let decay = self.value(NoiseValue::Decay)[0];
        let amount = &mut self.rig.values[NoiseValue::Amount as usize][0];
        if decay > 0.0 && *amount > 0.0 && !self.ramps.iter().any(|r| r.prop == NoiseValue::Amount) {
            *amount *= 0.5f32.powf(1.0 / (decay * STEPS_PER_SECOND as f32));
            // A thousandth is too small to see: from there it is calm again, bit for bit.
            if *amount < 1e-3 {
                *amount = 0.0;
            }
        }
        self.phase += self.value(NoiseValue::Frequency)[0] as f64 / STEPS_PER_SECOND as f64;
    }

    /// Sets `prop` to `to` over `seconds` from world step `now` (a newer change takes over).
    fn set(&mut self, prop: NoiseValue, to: Numbers, seconds: f32, ease: Ease, now: u64) {
        self.ramps.retain(|r| r.prop != prop);
        let steps = (seconds * STEPS_PER_SECOND as f32).round() as u64;
        if steps == 0 {
            self.rig.values[prop as usize] = to;
        } else {
            self.ramps.push(Ramp { prop, from: self.value(prop), to, start: now, steps, ease });
        }
    }
}

fn numbers(v: &Value) -> Option<Numbers> {
    match v {
        Value::Numbers(n) => Some(*n),
        _ => None,
    }
}

fn plus(base: Numbers, offset: Numbers) -> Numbers {
    std::array::from_fn(|i| base[i] + offset[i])
}

impl Game {
    /// The noise blocks of a scene, from its file.
    pub(super) fn load_noise(&mut self, scene_file: &crate::scene_file::SceneFile) {
        self.noises = scene_file.noises.iter().filter_map(|n| n.rig()).map(Noise::new).collect();
    }

    fn noise_scale(&self) -> f32 {
        numbers(&self.scene_property(SceneValue::NoiseScale)).map_or(1.0, |n| n[0])
    }

    /// Takes every noise off its property, so the step sees the plain values.
    /// Last on, first off: two blocks on one property each find what they left.
    pub(super) fn noise_off(&mut self) {
        for i in (0..self.noises.len()).rev() {
            let Some((base, shown)) = self.noises[i].on.take() else { continue };
            if self.noised(i) == Some(shown) {
                self.put_noised(i, base);
            }
        }
        if let Some(cameras) = &mut self.cameras {
            cameras.noise_off();
        }
    }

    /// After the world's step: every noise moves on once a step and the
    /// object and scene ones go back on (the cameras' in their step).
    pub(super) fn noise_on(&mut self) {
        if self.noises.is_empty() {
            return;
        }
        self.noise_off();
        let (now, scale) = (self.steps, self.noise_scale());
        for i in 0..self.noises.len() {
            if self.noises[i].moved_at < now {
                self.noises[i].advance(now);
                self.noises[i].moved_at = now;
            }
            if matches!(self.noises[i].rig.target, NoiseTarget::Camera(..)) {
                continue;
            }
            // No noise, no write: a still block leaves its property (and a body's motion) alone.
            let offset = self.noises[i].offset(scale);
            if offset == [0.0; 4] {
                continue;
            }
            let Some(base) = self.noised(i) else { continue };
            let shown = plus(base, offset);
            self.put_noised(i, shown);
            // What the property holds now (a put may keep it in range).
            self.noises[i].on = self.noised(i).map(|now| (base, now));
        }
    }

    /// The numbers of the object or scene property noise `i` drives.
    fn noised(&self, i: usize) -> Option<Numbers> {
        match &self.noises[i].rig.target {
            NoiseTarget::Object(name, p) => numbers(&self.property_now(self.find(name)?, *p).ok()?),
            NoiseTarget::Scene(p) => numbers(&self.scene_property(*p)),
            NoiseTarget::Camera(..) => None,
        }
    }

    fn put_noised(&mut self, i: usize, v: Numbers) {
        match self.noises[i].rig.target.clone() {
            NoiseTarget::Object(name, p) => {
                let count = p.count();
                let v = std::array::from_fn(|k| {
                    if k < count {
                        let (lo, hi, _) = p.range(k);
                        v[k].clamp(lo, hi)
                    } else {
                        v[k]
                    }
                });
                if let Some(id) = self.find(&name) {
                    let _ = self.put(id, p, &Value::Numbers(v));
                }
            }
            NoiseTarget::Scene(p) => {
                let v = std::array::from_fn(|k| if k < p.count() { p.clamp(k, v[k]) } else { v[k] });
                self.put_scene(p, &Value::Numbers(v));
            }
            NoiseTarget::Camera(..) => {}
        }
    }

    /// The noise block called `name`, by index.
    fn noise_index(&self, name: &str) -> Result<usize, String> {
        self.noises
            .iter()
            .position(|n| n.rig.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("there is no noise called '{name}' in this scene"))
    }

    /// Every noise block's name, in file order.
    pub fn noise_names(&self) -> Vec<String> {
        self.noises.iter().map(|n| n.rig.name.clone()).collect()
    }

    /// A noise property now.
    pub fn noise_value(&self, name: &str, prop: NoiseValue) -> Result<Numbers, String> {
        Ok(self.noises[self.noise_index(name)?].value(prop))
    }

    /// Carries out `set noise` and `add noise` (an add `from` an object scaled
    /// by the falloff of its distance from what the noise drives).
    pub(super) fn run_noise(&mut self, command: &Command) -> Result<(), String> {
        let now = self.steps;
        match command {
            Command::SetNoise { name, prop, value, seconds, ease } => {
                let i = self.noise_index(name)?;
                self.noises[i].set(*prop, *value, *seconds, *ease, now);
            }
            Command::AddNoise { name, prop, amount, from } => {
                let i = self.noise_index(name)?;
                let share = match from {
                    Some((object, inner, outer)) => {
                        let at = super::target::box_of(self, object, &mut None, self.rules.time)
                            .ok_or_else(|| format!("there is no object called '{object}' in this scene"))?
                            .center();
                        self.noise_place(i).map_or(1.0, |p| falloff((p - at).length(), *inner, *outer))
                    }
                    None => 1.0,
                };
                let (lo, hi) = prop.range();
                let v = self.noises[i].value(*prop);
                let to =
                    std::array::from_fn(
                        |k| if k < prop.count() { (v[k] + amount[k] * share).clamp(lo, hi) } else { v[k] },
                    );
                self.noises[i].set(*prop, to, 0.0, Ease::Linear, now);
            }
            _ => return Err(format!("'{command}' is not about a noise")),
        }
        Ok(())
    }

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

    /// Where what noise `i` drives is: the camera's place, the object's centre; none for the scene.
    fn noise_place(&self, i: usize) -> Option<crate::math::Vec3> {
        match &self.noises[i].rig.target {
            NoiseTarget::Camera(name, _) => {
                let cameras = self.cameras()?;
                Some(cameras.position_of(cameras.setup().find(name)?))
            }
            NoiseTarget::Object(name, _) => {
                Some(super::target::box_of(self, name, &mut None, self.rules.time)?.center())
            }
            NoiseTarget::Scene(_) => None,
        }
    }
}

impl Cameras {
    /// Takes the cameras' noise off their properties (unless something set them since).
    pub(super) fn noise_off(&mut self) {
        for (rig, prop, base, shown) in std::mem::take(&mut self.noise).into_iter().rev() {
            if numbers(&super::camera_set::get(&self.setup.rigs[rig], prop)) == Some(shown) {
                self.put(rig, prop, &Value::Numbers(base));
            }
        }
    }

    /// Puts the noise of `game`'s camera noise blocks on (after the blends and tracks, before placing).
    pub(super) fn noise_on(&mut self, game: &Game) {
        self.noise_off();
        let scale = game.noise_scale();
        for n in &game.noises {
            let NoiseTarget::Camera(name, prop) = &n.rig.target else { continue };
            let Some(rig) = self.setup.find(name) else { continue };
            let Some(base) = numbers(&super::camera_set::get(&self.setup.rigs[rig], *prop)) else { continue };
            let offset = n.offset(scale);
            if offset == [0.0; 4] {
                continue;
            }
            let crate::control::command::Shape::Numbers { lo, hi, .. } = prop.shape() else { continue };
            let shown: Numbers = std::array::from_fn(|k| (base[k] + offset[k]).clamp(lo, hi));
            self.put(rig, *prop, &Value::Numbers(shown));
            let held = numbers(&super::camera_set::get(&self.setup.rigs[rig], *prop)).unwrap_or(shown);
            self.noise.push((rig, *prop, base, held));
        }
    }

    /// Where camera `i` is now: the live view, a shown camera's place, else its `at` line.
    pub fn position_of(&self, i: usize) -> crate::math::Vec3 {
        if i == self.live_index() {
            return self.now.camera().position;
        }
        match self.shown.iter().find(|s| s.index == i) {
            Some(s) => s.now.camera().position,
            None => self.setup.rigs[i].at,
        }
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
        assert_eq!((falloff(1.0, 2.0, 10.0), falloff(10.0, 2.0, 10.0), falloff(6.0, 2.0, 10.0)), (1.0, 0.0, 0.5));
    }
}
