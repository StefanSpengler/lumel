//! One fixed step of a swarm, and where a particle is at a frame's time.
//!
//! A step, in this order: every live particle ages by the step and those
//! past their life go (the rest keep their order); the survivors' velocity
//! takes gravity then drag, and they move by it (semi-implicit Euler, the
//! same as `physics`). Then new ones: the bursts asked for, then the
//! rate's share of this step (whole particles; the rest carries over),
//! capped at `max` alive. The rate's particles are spread over the step
//! (the k-th of m is born (k + 0.5) / m of the way through and has moved
//! since), so a fast emitter makes an even stream, not clumps 60 a second.
//! Particle `n` takes its numbers from `random::unit(key, n, channel)`.

use super::{random, Area, Emitter, Particle, Space, Swarm, MAX_COUNT};
use crate::math::{Mat4, Vec3, Vec4};

/// A four-key curve at `u` of a life (0 to 1): keys at 0, 1/3, 2/3 and 1, straight between.
pub fn keys(k: &[f32; 4], u: f32) -> f32 {
    let x = u.clamp(0.0, 1.0) * 3.0;
    let i = (x as usize).min(2);
    k[i] + (k[i + 1] - k[i]) * (x - i as f32)
}

/// A unit direction within `spread` degrees of `axis` (zero: up), from two numbers in 0..1,
/// even over the cap of the sphere it covers.
fn cone(axis: Vec3, spread: f32, u: f32, v: f32) -> Vec3 {
    let a = if axis.dot(axis) > 0.0 { axis.normalize() } else { Vec3::UP };
    let cos_max = spread.clamp(0.0, 180.0).to_radians().cos();
    let cos = 1.0 - u * (1.0 - cos_max);
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let turn = v * std::f32::consts::TAU;
    // Two axes square to `a` (any pair: the turn is random anyway).
    let other = if a.x.abs() < 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    let side = a.cross(other).normalize();
    let up = a.cross(side);
    a * cos + side * (sin * turn.cos()) + up * (sin * turn.sin())
}

/// A start point in the emitter's area, in the object's frame, from three numbers in 0..1.
fn start(e: &Emitter, r: [f32; 3]) -> Vec3 {
    match e.area_shape {
        Area::Box => Vec3::new((r[0] - 0.5) * e.area.x, (r[1] - 0.5) * e.area.y, (r[2] - 0.5) * e.area.z),
        Area::Ball => {
            // Even through the ball: the radius is the cube root of an even number.
            let d = cone(Vec3::UP, 180.0, r[0], r[1]);
            let reach = r[2].cbrt() * 0.5;
            Vec3::new(d.x * e.area.x, d.y * e.area.y, d.z * e.area.z) * reach
        }
    }
}

impl Swarm {
    /// One step of `dt` seconds ending at `time`, the object's frame `frame` then (see the module doc).
    pub fn step(&mut self, frame: Mat4, time: f32, dt: f32) {
        self.frame = frame;
        self.time = time;
        let e = &self.emitter;
        let damp = 1.0 / (1.0 + e.drag * dt);
        let pull = e.gravity * dt;
        self.particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.life {
                return false;
            }
            p.velocity = (p.velocity + pull) * damp;
            p.at += p.velocity * dt;
            true
        });
        let bursts = std::mem::take(&mut self.bursts);
        let mut flow = 0;
        if e.on {
            self.carry += e.rate * dt;
            let whole = self.carry.floor();
            self.carry -= whole;
            flow = (whole as u32).min(MAX_COUNT);
        }
        let room = e.max.min(MAX_COUNT).saturating_sub(self.particles.len() as u32);
        let bursts = bursts.min(room);
        let flow = flow.min(room - bursts);
        let key = random::key(&self.name, e.seed);
        for k in 0..bursts + flow {
            // Bursts are born at the step's end; the flow spread over the step.
            let age = if k < bursts { 0.0 } else { dt * (1.0 - ((k - bursts) as f32 + 0.5) / flow as f32) };
            self.emit(key, age);
        }
    }

    /// Makes the next particle, `age` seconds old, and moves it that far.
    fn emit(&mut self, key: u64, age: f32) {
        let (e, n) = (&self.emitter, self.born);
        self.born += 1;
        let r = |c: u32| random::unit(key, n, c);
        let life = e.life[0] + (e.life[1] - e.life[0]) * r(0);
        if age >= life {
            return; // it would already be gone (a life of 0)
        }
        let speed = e.speed[0] + (e.speed[1] - e.speed[0]) * r(1);
        let mut velocity = cone(e.direction, e.spread, r(2), r(3)) * speed;
        let mut at = start(e, [r(4), r(5), r(6)]);
        if e.space == Space::World {
            at = self.frame.transform_point(at);
            velocity = self.frame.transform(Vec4::direction(velocity)).xyz();
        }
        at += velocity * age;
        self.particles.push(Particle { at, age, velocity, life });
    }
}

/// Where particle `p` of `swarm` is `ahead` seconds after its step, and its
/// velocity, in the world: `frame` is the object's frame now (local space).
pub fn place(swarm: &Swarm, frame: &Mat4, p: &Particle, ahead: f32) -> (Vec3, Vec3) {
    let at = p.at + p.velocity * ahead;
    match swarm.emitter.space {
        Space::World => (at, p.velocity),
        Space::Local => (frame.transform_point(at), frame.transform(Vec4::direction(p.velocity)).xyz()),
    }
}

impl Swarm {
    /// Switches between world and local space, moving the live particles'
    /// stored places and velocities into the new space through the object's
    /// last frame, so none of them jumps. The frame is a turn and a move
    /// (and a size, if any), so its axes are at right angles.
    pub fn set_space(&mut self, space: Space) {
        if space == self.emitter.space {
            return;
        }
        let f = self.frame;
        let origin = f.transform_point(Vec3::ZERO);
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)]
            .map(|a| f.transform(Vec4::direction(a)).xyz());
        let into_local = |v: Vec3| {
            let [x, y, z] = axes.map(|a| v.dot(a) / a.dot(a).max(1e-12));
            Vec3::new(x, y, z)
        };
        for p in &mut self.particles {
            (p.at, p.velocity) = match space {
                Space::Local => (into_local(p.at - origin), into_local(p.velocity)),
                Space::World => (f.transform_point(p.at), f.transform(Vec4::direction(p.velocity)).xyz()),
            };
        }
        self.emitter.space = space;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn run(e: Emitter, steps: usize) -> Swarm {
        let mut s = Swarm::new("test", e);
        for i in 1..=steps {
            s.step(Mat4::IDENTITY, i as f32 * DT, DT);
        }
        s
    }

    #[test]
    fn keys_hit_each_key_and_lines_between() {
        let k = [0.0, 3.0, 3.0, 0.0];
        assert_eq!((keys(&k, 0.0), keys(&k, 1.0 / 3.0), keys(&k, 1.0)), (0.0, 3.0, 0.0));
        assert_eq!(keys(&k, 1.0 / 6.0), 1.5);
        assert_eq!((keys(&k, -1.0), keys(&k, 2.0)), (0.0, 0.0), "outside the life: the end keys");
    }

    #[test]
    fn a_rate_makes_that_many_a_second_and_they_die_at_their_life() {
        let s = run(Emitter { rate: 30.0, life: [0.5, 0.5], ..Emitter::default() }, 60);
        assert_eq!(s.born, 30, "30 a second for one second");
        assert_eq!(s.particles.len(), 15, "half a second's worth alive");
        assert!(s.particles.iter().all(|p| p.age < 0.5));
    }

    #[test]
    fn the_same_emitter_gives_the_same_particles() {
        let e = Emitter { rate: 500.0, spread: 40.0, speed: [1.0, 3.0], area: Vec3::ONE, ..Emitter::default() };
        assert_eq!(run(e, 90), run(e, 90));
    }

    #[test]
    fn gravity_and_drag_move_them_as_the_step_says() {
        let e = Emitter {
            rate: 0.0,
            burst: 1,
            speed: [0.0, 0.0],
            gravity: Vec3::new(0.0, -10.0, 0.0),
            ..Emitter::default()
        };
        let s = run(Emitter { life: [10.0, 10.0], ..e }, 61);
        let p = s.particles[0];
        assert!((p.velocity.y + 10.0).abs() < 1e-4, "one second of gravity: {:?}", p.velocity);
        assert!((p.at.y + 5.0).abs() < 0.1, "about half g t^2: {:?}", p.at);
        let slow = run(Emitter { life: [10.0, 10.0], drag: 2.0, ..e }, 61).particles[0];
        assert!(slow.velocity.y > -5.0, "drag keeps it slower: {:?}", slow.velocity);
    }

    #[test]
    fn spread_keeps_directions_in_their_cone_and_area_keeps_starts_inside() {
        let e =
            Emitter { rate: 6000.0, spread: 30.0, area: Vec3::new(2.0, 0.0, 4.0), max: 10_000, ..Emitter::default() };
        let s = run(e, 1);
        assert_eq!(s.particles.len(), 100);
        let cos30 = 30f32.to_radians().cos() - 1e-5;
        for p in &s.particles {
            assert!(p.velocity.normalize().dot(Vec3::UP) >= cos30, "{:?}", p.velocity);
            let start = p.at - p.velocity * p.age;
            assert!(start.x.abs() <= 1.0 && start.y.abs() <= 1e-5 && start.z.abs() <= 2.0, "{start:?}");
        }
        let ball = run(Emitter { area_shape: Area::Ball, speed: [0.0, 0.0], ..e }, 1);
        assert!(ball.particles.iter().all(|p| (p.at.x / 2.0).powi(2) + (p.at.z / 4.0).powi(2) <= 0.25 + 1e-5));
    }

    #[test]
    fn bursts_max_and_bad_lives_are_kept_in_bounds() {
        let mut s = Swarm::new("b", Emitter { rate: 0.0, burst: 50, max: 80, ..Emitter::default() });
        s.step(Mat4::IDENTITY, DT, DT);
        assert_eq!(s.particles.len(), 50, "the start's burst");
        s.burst();
        s.burst();
        s.step(Mat4::IDENTITY, 2.0 * DT, DT);
        assert_eq!(s.particles.len(), 80, "never past max");
        let none = run(Emitter { rate: 600.0, life: [0.0, 0.0], ..Emitter::default() }, 10);
        assert!(none.particles.is_empty(), "a life of 0 makes nothing");
        let off = run(Emitter { on: false, rate: 600.0, burst: 9, ..Emitter::default() }, 10);
        assert!(off.particles.is_empty(), "off: no flow and no start burst");
        let huge = run(Emitter { rate: 1.0e9, max: MAX_COUNT, ..Emitter::default() }, 1);
        assert_eq!(huge.particles.len(), MAX_COUNT as usize, "a huge rate stops at the cap");
    }

    #[test]
    fn world_particles_stay_behind_and_local_ones_ride() {
        let e = Emitter { rate: 0.0, burst: 1, speed: [0.0, 0.0], life: [9.0, 9.0], ..Emitter::default() };
        let mut world = Swarm::new("w", e);
        world.step(Mat4::translation(Vec3::new(5.0, 0.0, 0.0)), DT, DT);
        let moved = Mat4::translation(Vec3::new(9.0, 0.0, 0.0));
        assert_eq!(place(&world, &moved, &world.particles[0], 0.0).0, Vec3::new(5.0, 0.0, 0.0));
        let mut local = Swarm::new("l", Emitter { space: Space::Local, ..e });
        local.step(Mat4::translation(Vec3::new(5.0, 0.0, 0.0)), DT, DT);
        assert_eq!(place(&local, &moved, &local.particles[0], 0.0).0, Vec3::new(9.0, 0.0, 0.0));
    }
}
