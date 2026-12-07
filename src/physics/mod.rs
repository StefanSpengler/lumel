//! Physics bodies: objects that fall, push, bounce, stack and sleep. A
//! [`World`] holds every body by its object's slot; the game adds and
//! removes them with their objects and calls [`World::step`] once per world
//! step. Everything else solid is a still (or moving: spinners, movers)
//! collider the world asks about through [`Statics`]; the walking player is
//! a kinematic capsule ([`Pusher`]) that pushes bodies with a capped force
//! and is never pushed back.
//!
//! (notes are filled in below)

mod body;
mod boxes;
mod broad;
mod collide;
pub mod quat;
mod sleep;
mod solver;
mod step;
#[cfg(test)]
mod tests;

pub use body::{mass_of, Desc, Form, Part};
pub use collide::{collide, Manifold, Point};
pub use quat::Quat;

use crate::collision::{Capsule, Shape};
use crate::math::{Aabb, Vec3};
use body::Body;
use collide::Manifold as Contacted;

/// Real gravity, metres a second squared (a level's `gravity` line changes it).
pub const DEFAULT_GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);
/// How hard the walking player pushes, newtons (a level's `push` line).
pub const DEFAULT_PUSH: f32 = 800.0;
/// Kilograms a cubic metre when no `mass` line says: a hollow wooden crate.
pub const DEFAULT_DENSITY: f32 = 100.0;
pub const DEFAULT_FRICTION: f32 = 0.6;
pub const DEFAULT_BOUNCE: f32 = 0.0;
/// Overlap allowed to stay (metres): contacts keep bodies this close.
pub const LINEAR_SLOP: f32 = 0.005;
/// Contacts are found this far apart before they touch (plus each step's travel).
pub const SPECULATIVE: f32 = 4.0 * LINEAR_SLOP;
/// A body slower than this (m/s, its far points included) for [`SLEEP_TIME`] seconds,
/// with everything it touches, falls asleep.
pub const SLEEP_SPEED: f32 = 0.05;
pub const SLEEP_TIME: f32 = 0.5;

/// What the world asks about everything solid that is not a body.
pub trait Statics {
    /// The slots of solids whose box may meet `area`, ascending, into `out` (cleared first).
    fn near(&self, area: &Aabb, out: &mut Vec<u32>);
    /// A solid's shape at this step's time; `None` if it is gone.
    fn shape(&self, slot: u32) -> Option<Shape>;
    /// Its friction and bounce.
    fn surface(&self, slot: u32) -> (f32, f32);
    /// How fast its point `point` moves this step (zero for still ones).
    fn velocity(&self, slot: u32, point: Vec3) -> Vec3;
    /// The boxes of solids that moved this step, into `out` (they wake sleeping bodies they meet).
    fn moving(&self, out: &mut Vec<Aabb>);
}

/// A world without solids (for tests and for bodies alone).
pub struct Empty;

impl Statics for Empty {
    fn near(&self, _: &Aabb, out: &mut Vec<u32>) {
        out.clear();
    }
    fn shape(&self, _: u32) -> Option<Shape> {
        None
    }
    fn surface(&self, _: u32) -> (f32, f32) {
        (DEFAULT_FRICTION, DEFAULT_BOUNCE)
    }
    fn velocity(&self, _: u32, _: Vec3) -> Vec3 {
        Vec3::ZERO
    }
    fn moving(&self, _: &mut Vec<Aabb>) {}
}

/// The walking player as the bodies feel it: its capsule now and the
/// velocity it pushes with (where it wanted to go across, its own up and down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pusher {
    pub capsule: Capsule,
    pub velocity: Vec3,
}

/// Two objects that started touching this step: the lower slot first, the
/// normal from it to the other, where (weighted by impulse), and how hard
/// (the step's normal impulse, newton seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub a: u32,
    pub b: u32,
    pub point: Vec3,
    pub normal: Vec3,
    pub impulse: f32,
}

/// A body as others may read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub slot: u32,
    /// Its centre of mass and turn now, and at the start of the last step.
    pub center: Vec3,
    pub turn: Quat,
    pub before: (Vec3, Quat),
    pub velocity: Vec3,
    pub spin: Vec3,
    pub mass: f32,
    pub awake: bool,
}

/// One contact kept between steps: body `a` and body or solid `b`.
#[derive(Clone, Debug)]
struct Contact {
    a: u32,
    b: u32,
    b_body: bool,
    manifold: Contacted,
    /// Per point: the normal and two friction impulses (per small step).
    impulses: [(f32, [f32; 2]); 4],
    /// It pushed in the last step it was solved (a new push is a hit).
    pushing: bool,
}

impl Contact {
    /// Contacts sort by their pair, lower slot first.
    fn key(&self) -> (u32, u32) {
        (self.a.min(self.b), self.a.max(self.b))
    }
}

/// Every body and the contacts between steps. See the module doc.
pub struct World {
    bodies: Vec<Body>,
    /// For each slot, its body's place in `bodies` (or `u32::MAX`).
    index: Vec<u32>,
    contacts: Vec<Contact>,
    pub gravity: Vec3,
    /// The player's push, newtons.
    pub push: f32,
    hits: Vec<Hit>,
    /// The bodies solved in the last step (the ones whose pose may have changed), by index.
    solved: Vec<u32>,
    scratch: step::Scratch,
}

impl Default for World {
    fn default() -> Self {
        World::new()
    }
}

impl World {
    pub fn new() -> World {
        World {
            bodies: Vec::new(),
            index: Vec::new(),
            contacts: Vec::new(),
            gravity: DEFAULT_GRAVITY,
            push: DEFAULT_PUSH,
            hits: Vec::new(),
            solved: Vec::new(),
            scratch: step::Scratch::default(),
        }
    }

    /// Adds a body for the object in `slot` (replacing one there), awake.
    pub fn add(&mut self, slot: u32, desc: &Desc) {
        self.forget(slot);
        let at = self.bodies.partition_point(|b| b.slot < slot);
        self.bodies.insert(at, Body::new(slot, desc));
        self.reindex();
    }

    /// The object in `slot` is gone: a body leaves, and whatever touched it
    /// (body or solid) wakes up.
    pub fn forget(&mut self, slot: u32) {
        let mut groups = Vec::new();
        for c in self.contacts.iter().filter(|c| c.a == slot || c.b == slot) {
            for s in [c.a, c.b].into_iter().filter(|&s| s != slot) {
                groups.extend(self.body(s).filter(|b| !b.awake).map(|b| b.group));
            }
        }
        for g in groups {
            self.wake_group(g);
        }
        self.contacts.retain(|c| c.a != slot && c.b != slot);
        if let Some(i) = self.find(slot) {
            self.bodies.remove(i);
            self.reindex();
        }
    }

    /// Wakes every sleeping body whose box meets `area` (and all it sleeps with).
    pub fn wake_where(&mut self, area: &Aabb) {
        let groups: Vec<u32> = self
            .bodies
            .iter()
            .filter(|b| !b.awake && crate::collision::boxes_meet(&b.bounds(), area))
            .map(|b| b.group)
            .collect();
        for g in groups {
            self.wake_group(g);
        }
    }

    fn wake_group(&mut self, group: u32) {
        for b in self.bodies.iter_mut().filter(|b| !b.awake && b.group == group) {
            (b.awake, b.still_for) = (true, 0.0);
        }
    }

    fn reindex(&mut self) {
        self.index.clear();
        let top = self.bodies.last().map_or(0, |b| b.slot as usize + 1);
        self.index.resize(top, u32::MAX);
        for (i, b) in self.bodies.iter().enumerate() {
            self.index[b.slot as usize] = i as u32;
        }
    }

    fn find(&self, slot: u32) -> Option<usize> {
        self.index.get(slot as usize).filter(|&&i| i != u32::MAX).map(|&i| i as usize)
    }

    fn body(&self, slot: u32) -> Option<&Body> {
        self.find(slot).map(|i| &self.bodies[i])
    }

    /// Whether the object in `slot` is a body.
    pub fn is_body(&self, slot: u32) -> bool {
        self.find(slot).is_some()
    }

    /// The body in `slot`, if there is one.
    pub fn state(&self, slot: u32) -> Option<State> {
        self.body(slot).map(state)
    }

    /// Every body, by slot.
    pub fn states(&self) -> impl Iterator<Item = State> + '_ {
        self.bodies.iter().map(state)
    }

    /// The bodies the last step moved (or may have), by slot.
    pub fn moved(&self) -> impl Iterator<Item = State> + '_ {
        self.solved.iter().map(|&i| state(&self.bodies[i as usize]))
    }

    /// The contacts that started pushing in the last step, sorted by (lower
    /// slot, higher slot): what a `hit` event will be made from.
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// A hash of every body's exact state (positions, turns, speeds,
    /// sleep), by slot: two runs are the same run if these match.
    pub fn state_hash(&self) -> u64 {
        let mut words = Vec::with_capacity(self.bodies.len() * 15);
        for b in &self.bodies {
            let q = b.turn;
            words.push(b.slot);
            words.push(u32::from(b.awake));
            for v in [b.center, b.velocity, b.spin] {
                words.extend([v.x, v.y, v.z].map(f32::to_bits));
            }
            words.extend([q.x, q.y, q.z, q.w].map(f32::to_bits));
        }
        // 64-bit FNV-1a over the words' bytes.
        let bytes = words.iter().flat_map(|w| w.to_le_bytes());
        bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    /// One step of `dt` seconds. `player` is the walking player, if any.
    pub fn step(&mut self, dt: f32, statics: &dyn Statics, player: Option<Pusher>) {
        step::run(self, dt, statics, player);
    }
}

fn state(b: &Body) -> State {
    State {
        slot: b.slot,
        center: b.center,
        turn: b.turn,
        before: b.before,
        velocity: b.velocity,
        spin: b.spin,
        mass: b.mass,
        awake: b.awake,
    }
}
