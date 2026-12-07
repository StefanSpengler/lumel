//! One step of the walking body, in a fixed order:
//!
//! 1. Carry: if it stood on something last step, it moves with it (see
//!    [`carry`](super::carry())); the caller works that out, since only it
//!    knows where the platform was.
//! 2. Squeeze: if it now overlaps something (a platform rose into it), it is
//!    pushed out the shortest way, at most [`TRIES`](super::push::TRIES)
//!    times; if it is still inside, it goes back to the last safe place.
//! 3. Walk: across with steps climbed, then up or down, each sliding along
//!    what it meets ([`slide`](super::slide())).
//! 4. Ground: felt for just below ([`ground`]). If it stood on the ground
//!    last step and is not going up, it sticks to it ([`stick`]): down a
//!    step, or down a slope the across pass walked off flat, as far as a
//!    step plus the steepest walkable slope's drop over the sideways move.
//!    Further down than that, it falls.
//!
//! The velocity comes in already worked out (input, jump, gravity); the step
//! takes from it whatever pushes into a surface and gives it back. Leaving a
//! platform adds the platform's velocity, so a jump off a moving one keeps
//! its speed.

use super::slide::{ground, slide, step_up, stick, Pass, Settings, Touched};
use super::{overlaps, push_out, Capsule, Carry, Shape, Solids, FALL_LIMIT};
use crate::math::{Aabb, Vec3};
use crate::scene::Object;

/// What the walking body needs from its world.
pub trait Ground {
    /// The solid objects.
    fn solids(&self) -> &Solids;
    /// A slot's shape at animation time `time`; `None` if it is gone or not solid.
    fn shape(&self, slot: u32, time: f32) -> Option<Shape>;
    /// A slot's object (to ride it); `None` if it is gone.
    fn object(&self, slot: u32) -> Option<&Object>;
    /// How the slot's object carries `point` from animation time `from` to
    /// `to` ([`carry`](super::carry())); a world with physics bodies says
    /// how a body carries it instead (by its last step).
    fn carry(&self, slot: u32, point: Vec3, from: f32, to: f32) -> Carry {
        self.object(slot).map_or(Carry::default(), |o| super::carry(o, point, from, to))
    }
}

/// A world with nothing solid in it.
pub struct NoGround(Solids);

impl NoGround {
    pub fn new() -> NoGround {
        NoGround(Solids::new(Vec::new()))
    }
}

impl Default for NoGround {
    fn default() -> Self {
        NoGround::new()
    }
}

impl Ground for NoGround {
    fn solids(&self) -> &Solids {
        &self.0
    }
    fn shape(&self, _: u32, _: f32) -> Option<Shape> {
        None
    }
    fn object(&self, _: u32) -> Option<&Object> {
        None
    }
}

/// The walking body between steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub capsule: Capsule,
    /// Metres a second, as the last step left it.
    pub velocity: Vec3,
    /// The slot it stands on, if it is on the ground.
    pub standing_on: Option<u32>,
    /// The last place it overlapped nothing: where a squeeze sends it back to.
    pub safe: Capsule,
    /// The velocity of what it stood on in the last step (metres a second).
    pub platform_velocity: Vec3,
}

/// What one step did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stepped {
    /// Slots it touched while moving, in the order first touched.
    pub touched: Touched,
    /// It was stuck between solids and went back to its last safe place.
    pub squeezed: bool,
    /// It fell below [`FALL_LIMIT`]: the caller sends it to the start.
    pub fell: bool,
    /// How far a spinning platform turned it, in radians.
    pub yaw: f32,
    /// The velocity it wanted before anything stopped it (metres a second):
    /// how hard it pushes physics bodies it walks into.
    pub wanted: Vec3,
}

impl Body {
    /// A body standing still, its capsule `capsule`.
    pub fn new(capsule: Capsule) -> Body {
        Body { capsule, velocity: Vec3::ZERO, standing_on: None, safe: capsule, platform_velocity: Vec3::ZERO }
    }

    pub fn on_ground(&self) -> bool {
        self.standing_on.is_some()
    }

    /// The point at the bottom of the body (what a platform carries).
    pub fn feet(&self) -> Vec3 {
        self.capsule.a - Vec3::new(0.0, self.capsule.radius, 0.0)
    }

    /// One step of `dt` seconds wanting to move at `velocity`. `carried` is
    /// how the slot it stood on moved since the last step ([`carry`](super::carry())),
    /// zero if it stood on nothing or something still. `shape` gives each
    /// slot's shape at this step's time, `None` if it is gone.
    pub fn step(
        &mut self,
        velocity: Vec3,
        dt: f32,
        carried: Carry,
        solids: &Solids,
        shape: &dyn Fn(u32) -> Option<Shape>,
        settings: &Settings,
    ) -> Stepped {
        self.step_by(velocity * dt, velocity, dt, carried, solids, shape, settings)
    }

    /// One step on `ground` from animation time `from` to `to`: carried by
    /// what it stood on, then [`Body::step_by`].
    pub fn walk(
        &mut self,
        travel: Vec3,
        velocity: Vec3,
        ground: &dyn Ground,
        (from, to): (f32, f32),
        settings: &Settings,
    ) -> Stepped {
        let feet = self.feet();
        let carried = self.standing_on.map_or(Carry::default(), |slot| ground.carry(slot, feet, from, to));
        let shape = |slot: u32| ground.shape(slot, to);
        self.step_by(travel, velocity, to - from, carried, ground.solids(), &shape, settings)
    }

    /// [`Body::step`] moving by `travel` this step (the walk maths' exact
    /// distance) while ending at `velocity`.
    #[allow(clippy::too_many_arguments)]
    pub fn step_by(
        &mut self,
        travel: Vec3,
        velocity: Vec3,
        dt: f32,
        carried: Carry,
        solids: &Solids,
        shape: &dyn Fn(u32) -> Option<Shape>,
        settings: &Settings,
    ) -> Stepped {
        let mut done = Stepped { yaw: carried.yaw, wanted: velocity, ..Stepped::default() };
        let was_on = self.standing_on;
        let mut c = self.capsule.moved(carried.moved);
        // Everything this step can reach, found once: as far as the move, a
        // step up, the probe down, or a push out (at most the body's size).
        let across = Vec3::new(travel.x, 0.0, travel.z);
        let reach = travel.length()
            + settings.stick_reach(across.length())
            + settings.probe
            + (c.b - c.a).length()
            + 2.0 * c.radius;
        let (here, safe) = (c.bounds(), self.safe.bounds());
        let area = Aabb::new(here.min.min(safe.min) - Vec3::splat(reach), here.max.max(safe.max) + Vec3::splat(reach));
        let near = solids.near(&area, shape);
        let near = near.as_slice();
        // Squeeze: out of anything it overlaps, or back to safety. A way out
        // counts only if it ends clear of everything, not just what it was in.
        let shapes: Vec<Shape> = near.iter().map(|(_, s)| *s).collect();
        let out = push_out(&c, &shapes).ok().map(|out| c.moved(out));
        match out.filter(|o| !shapes.iter().any(|s| overlaps(o, s))) {
            Some(o) => c = o,
            None => {
                c = self.safe;
                done.squeezed = true;
            }
        }
        let mut v = velocity;
        let from = c;
        c = slide(near, c, across, &mut v, Pass::Across, settings, &mut done.touched);
        if was_on.is_some() {
            c = step_up(near, from, across, c, &mut v, settings, &mut done.touched);
        }
        c = slide(near, c, Vec3::new(0.0, travel.y, 0.0), &mut v, Pass::UpDown, settings, &mut done.touched);
        self.standing_on = None;
        if v.y <= 0.0 {
            let (snapped, mut on) = ground(near, c, settings);
            let mut snapped = on.is_some().then_some(snapped);
            if on.is_none() && was_on.is_some() && velocity.y <= 0.0 && travel.y <= 0.0 {
                let sideways = Vec3::new(c.a.x - from.a.x, 0.0, c.a.z - from.a.z).length();
                if let Some((stuck, slot)) = stick(near, c, sideways, settings) {
                    (snapped, on) = (Some(stuck), Some(slot));
                }
            }
            if let Some(snapped) = snapped {
                c = snapped;
                v.y = 0.0;
            }
            self.standing_on = on;
        }
        // Stepping off a platform keeps its speed; standing on one, it is the platform's job.
        let platform = if dt > 0.0 { carried.moved * (1.0 / dt) } else { Vec3::ZERO };
        if was_on.is_some() && self.standing_on.is_none() {
            v += platform;
        }
        self.platform_velocity = platform;
        self.capsule = c;
        self.velocity = v;
        if !done.squeezed {
            self.safe = c;
        }
        done.fell = self.feet().y < FALL_LIMIT;
        done
    }
}
