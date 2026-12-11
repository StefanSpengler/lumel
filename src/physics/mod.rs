//! Physics bodies: objects that fall, push, bounce, stack and sleep. A
//! [`World`] holds every body by its object's slot; the game adds and
//! removes them with their objects and calls [`World::step`] once per world
//! step. Everything else solid is a still (or moving: spinners, movers)
//! collider the world asks about through [`Statics`]; the walking player is
//! a kinematic capsule ([`Pusher`]) that pushes bodies with a capped force
//! and is never pushed back.
//!
//! # How it works
//!
//! One step (`step.rs` has the order): wake what moving solids and the
//! moving player reach; find contacts (sort and sweep between bodies, the
//! game's solids tree for the rest, every box grown by how far it can go
//! this step, so fast bodies get speculative contacts instead of tunnelling);
//! solve them with Box2D v3's soft step (`solver.rs`: 4 substeps of one
//! soft solve and one relax, warm started, then a restitution pass); then
//! sleep (`sleep.rs`). Contacts are manifolds of up to 4 points
//! (`collide.rs` for balls, `boxes.rs` for box-box clipping), each point
//! with a feature id so the next step starts from its impulse: that is what
//! lets a 10-box stack stand without creeping. Shapes: balls, and turned
//! boxes for everything else (models, rings, stretched balls); still solids
//! are boxes, balls or flat rectangles (grids). Mixing: friction
//! sqrt(a x b), bounce the higher. The player pushes through the body's
//! middle height (a shove slides a crate rather than tipping it), at the
//! velocity it wanted, at most `push` newtons, and with no friction.
//!
//! Rules: f32, a fixed order everywhere (bodies by slot, pairs sorted,
//! contacts by (lower slot, higher slot)), no `HashMap`, no sines or
//! exponentials in the step (turns integrate as quaternions, `quat.rs`).
//! Work shared between cores is work whose order can't matter: pairs tested
//! each on its own, and islands (bodies that touch, through bodies) solved
//! each on its own, in the same order within (`islands.rs`). Same inputs
//! give the same bits on any number of cores: `World::state_hash` and the
//! pinned hashes in `tests.rs` and `game::physics_tests` check it.
//!
//! Files: `mod.rs` (World, Statics, Pusher, Hit, State, the constants),
//! `body.rs` (Body, Part: a scene object's lines, Desc, Form, mass_of),
//! `quat.rs` (Quat, Mat3), `collide.rs` (Manifold, Point, balls),
//! `boxes.rs` (separating axes, clipping, cutting to four), `broad.rs` (sort
//! and sweep), `solver.rs` (the soft step), `islands.rs` (the soft step
//! per island, islands on every core), `step.rs` (one step), `sleep.rs`
//! (groups, sleep and waking), `tests.rs` (falling against the closed form,
//! a 10-box stack for 10 s, bounce, friction on a ramp, sleep and waking,
//! the capped push, hits, a pinned hash). The game's side (bodies from
//! scene objects, poses into objects, the player) is `game/physics.rs`.
//!
//! # How to tune
//!
//! - Stiffer or softer contacts: `CONTACT_HERTZ` and `DAMPING_RATIO`
//!   (`solver.rs`).
//! - Steadier tall stacks: more `SUBSTEPS` (each costs one solve and relax).
//! - Bodies fall asleep sooner or later: `SLEEP_SPEED`, `SLEEP_TIME`.
//! - Games set gravity, push, mass, bounce, friction, each body's
//!   `max-speed` and `push-out-speed` (an overlap is pushed out at most the
//!   lower of the pair's) and which pairs collide (layers and masks,
//!   [`Filter`]) in their scene files (`lumel help scene`), never here.
//!
//! # How to add a body shape
//!
//! 1. A `Form` variant with its mass and inertia in `mass_of` and its world
//!    shape in `Body::shape` (add a `collision::Shape` variant if none fits).
//! 2. Its contacts against every other shape in `collide::collide`, normal
//!    from the first to the second, with stable point ids.
//! 3. The game picks it in `Thing::body_desc` (`game/physics.rs`); test it
//!    in `tests.rs` (rests, rolls or slides, sleeps).
//!
//! # How to read contacts (for events)
//!
//! `World::hits` (and `Game::hits`, by object ID) lists the pairs that
//! started pushing in the last step, sorted by (lower, higher), with point,
//! normal (lower to higher) and the step's normal impulse.

mod body;
mod boxes;
mod broad;
mod collide;
mod islands;
pub mod quat;
mod sleep;
mod solver;
mod step;
#[cfg(test)]
mod tests;

pub use body::{mass_of, Desc, Form, Part};
pub use collide::{collide, Manifold, Point};
pub use quat::Quat;

use crate::collision::{Capsule, Filter, Shape};
use crate::math::{Aabb, Vec3};
use body::Body;
use collide::Manifold as Contacted;

/// Real gravity, metres a second squared (a scene's `gravity` line changes it).
pub const DEFAULT_GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);
/// How hard the walking player pushes, newtons (a scene's `push` line).
pub const DEFAULT_PUSH: f32 = 800.0;
/// Kilograms a cubic metre when no `mass` line says: a hollow wooden crate.
pub const DEFAULT_DENSITY: f32 = 100.0;
pub const DEFAULT_FRICTION: f32 = 0.6;
pub const DEFAULT_BOUNCE: f32 = 0.0;
/// Fastest a body may go, metres a second (its `max-speed` line).
pub const DEFAULT_MAX_SPEED: f32 = 200.0;
/// Fastest an overlap is pushed out, metres a second (its `push-out-speed` line).
pub const DEFAULT_PUSH_OUT_SPEED: f32 = 3.0;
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
    /// Its layers and what it collides with (a body meets it only if both
    /// sides want each other: [`Filter::meets`]).
    fn filter(&self, _slot: u32) -> Filter {
        Filter::DEFAULT
    }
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
    /// Its layers and mask: it pushes only bodies it collides with.
    pub filter: Filter,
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
    /// Most threads a step uses (1: all on the step's thread; the tests that compare set it).
    pub(super) threads: usize,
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
            threads: usize::MAX,
        }
    }

    /// Adds a body for the object in `slot` (replacing one there), awake.
    pub fn add(&mut self, slot: u32, desc: &Desc) {
        // Scene load visits slots in order. With no contacts there's nothing
        // to forget and no earlier index changes when we append.
        if self.contacts.is_empty() && self.bodies.last().map_or(true, |b| b.slot < slot) {
            self.index.resize(slot as usize + 1, u32::MAX);
            self.index[slot as usize] = self.bodies.len() as u32;
            self.bodies.push(Body::new(slot, desc));
            return;
        }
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
        self.wake_groups(&groups);
        self.contacts.retain(|c| c.a != slot && c.b != slot);
        if let Some(i) = self.find(slot) {
            self.bodies.remove(i);
            self.reindex();
        }
    }

    /// Remove one destruction batch after its events have all run.
    pub(crate) fn forget_many(&mut self, gone: &std::collections::HashSet<u32>) -> bool {
        let mut groups = Vec::new();
        for c in &self.contacts {
            for (a, b) in [(c.a, c.b), (c.b, c.a)] {
                if gone.contains(&a) {
                    groups.extend(self.body(b).filter(|b| !b.awake).map(|b| b.group));
                }
            }
        }
        self.wake_groups(&groups);
        self.contacts.retain(|c| !gone.contains(&c.a) && !gone.contains(&c.b));
        let old = self.bodies.len();
        self.bodies.retain(|b| !gone.contains(&b.slot));
        if self.bodies.len() == old {
            return false;
        }
        self.reindex();
        true
    }

    /// Wakes every sleeping body whose box meets `area` (and all it sleeps with).
    pub fn wake_where(&mut self, area: &Aabb) {
        let groups: Vec<u32> = self
            .bodies
            .iter()
            .filter(|b| !b.awake && crate::collision::boxes_meet(&b.bounds(), area))
            .map(|b| b.group)
            .collect();
        self.wake_groups(&groups);
    }

    /// Sets the body in `slot` moving at `velocity` (m/s), awake with all it
    /// sleeps with; nothing if `slot` has no body.
    pub fn set_velocity(&mut self, slot: u32, velocity: Vec3) {
        let Some(i) = self.find(slot) else { return };
        self.bodies[i].velocity = velocity;
        self.wake_body(i);
    }

    /// Gives the body in `slot` an `impulse` (newton seconds: its velocity
    /// changes by impulse / mass), awake; nothing if `slot` has no body.
    pub fn impulse(&mut self, slot: u32, impulse: Vec3) {
        let Some(i) = self.find(slot) else { return };
        let b = &mut self.bodies[i];
        b.velocity += impulse * b.inv_mass;
        self.wake_body(i);
    }

    /// Changes the body in `slot` to `part`'s mass, bounce and friction (its
    /// shape and motion stay), awake; nothing if `slot` has no body.
    pub fn set_part(&mut self, slot: u32, part: Part) {
        let Some(i) = self.find(slot) else { return };
        let b = &mut self.bodies[i];
        let (mass, inertia) = mass_of(b.form, part.mass);
        let inv = |v: f32| if v > 0.0 { 1.0 / v } else { 0.0 };
        b.mass = mass;
        b.inv_mass = inv(mass);
        b.inv_inertia = Vec3::new(inv(inertia.x), inv(inertia.y), inv(inertia.z));
        (b.friction, b.bounce) = (part.friction, part.bounce);
        (b.max_speed, b.push_out_speed) = (part.max_speed, part.push_out_speed);
        self.wake_body(i);
    }

    /// Sets which layers the body in `slot` is in and collides with (from
    /// the next step), awake; nothing if `slot` has no body.
    pub fn set_filter(&mut self, slot: u32, filter: Filter) {
        let Some(i) = self.find(slot) else { return };
        self.bodies[i].filter = filter;
        self.wake_body(i);
    }

    /// Wakes body `i` (and its sleeping group), its stillness counted again.
    fn wake_body(&mut self, i: usize) {
        let b = &mut self.bodies[i];
        b.still_for = 0.0;
        if !b.awake {
            let group = b.group;
            self.wake_group(group);
        }
    }

    /// One scan even when a moving solid reaches a whole pile.
    fn wake_groups(&mut self, groups: &[u32]) {
        match groups {
            [] => return,
            [one] => return self.wake_group(*one),
            _ => {}
        }
        // Group IDs are slots. A sparse world may have very few bodies
        // compared with its highest slot, so bound the scratch space.
        let mut marked = std::collections::HashSet::with_capacity(groups.len());
        marked.extend(groups.iter().copied());
        for b in &mut self.bodies {
            if !b.awake && marked.contains(&b.group) {
                (b.awake, b.still_for) = (true, 0.0);
            }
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
