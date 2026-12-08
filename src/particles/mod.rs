//! Particles: many small, short-lived dots a game sets up from properties
//! (smoke, sparks, dust, fire, rain and magic are all made of the same
//! knobs in scene files; none is built in). An [`Emitter`] is what an
//! object's `particles` and `particle-...` lines say; a [`Swarm`] is one
//! emitter's live particles, which the game steps and the renderers draw
//! (`render::particles` on the CPU, `gpu/particles.rs` on the card).
//!
//! # The design, and why (research 2026-12-08)
//!
//! - **Simulated on the processor, in the fixed step.** The CPU renderer is
//!   the exact reference and the card must draw the same picture; a card
//!   simulation would need a second, bit-matching copy of the maths. A
//!   particle costs a few multiply-adds a step, so 100,000 live ones cost
//!   well under the step's budget. Particles move only in the world's step
//!   (60 a second); a frame between steps moves each along its velocity
//!   for the time since (`Swarm::time`), so motion stays smooth.
//! - **Random numbers from a counter, never from a sequence or the clock.**
//!   Particle number `n` of an emitter gets its numbers from a hash of
//!   (seed, n, which number) ([`random`]; the counter-based generators of
//!   Salmon et al., "Parallel random numbers: as easy as 1, 2, 3", SC'11).
//!   No state carries between particles, so the same scene and step give
//!   the same particles whatever came before. The seed mixes the
//!   object's name with `particle-seed`, so copies of a template differ.
//! - **One blend for both kinds of light: premultiplied alpha.** Each
//!   particle adds `color * opacity` and keeps `1 - opacity * (1 - blend)`
//!   of what is behind it: `blend 0` covers like smoke, `blend 1` adds like
//!   fire or sparks, and between is both (Porter and Duff; the one-pass
//!   particle blend Forsyth argued for). One draw, one blend state, and
//!   additive particles need no sorting among themselves.
//! - **Camera-facing sprites, or stretched along their motion.** A particle
//!   is a square facing the picture, or (`particle-stretch`) a rectangle
//!   drawn out along its on-screen velocity (sparks, rain). Both are built
//!   in screen space, so the two renderers interpolate the same flat shape.
//!   Mesh particles are left out: an object with a shape already is one.
//! - **Sorted with see-through objects by the same keys.** An emitter sorts
//!   among see-through objects by its object's `order`, then the camera's
//!   distance to its particles' centre; its own particles draw far to near.
//! - **Soft against geometry.** A particle fades over `particle-soft` metres
//!   in front of opaque surfaces (NVIDIA's "Soft Particles", Lorach 2007),
//!   so it never shows a hard line where it cuts into the ground.
//! - **Lit or glowing, with fog.** Each particle's colour is worked out once
//!   on the processor at its centre: `particle-lit` blends from its own
//!   colour (glow) to that colour lit by the sun and the sky's fill (no
//!   shadows), and fog fades it like a surface at that distance. It goes
//!   into the light buffer before the tone map, so exposure applies.
//! - **Curves of four keys.** Size and opacity over a particle's life are
//!   four keys at 0, 1/3, 2/3 and 1 of it, straight lines between; colour
//!   goes from `particle-color` to `particle-color-end`.
//!
//! Limits, on purpose: no shadows cast or received, no point lights on
//! particles, no collisions, no images on them (a soft round dot). An
//! emitter holds at most `particle-max` particles (up to [`MAX_COUNT`]).
//!
//! # Files
//!
//! - `mod.rs`: Emitter (the settings), Swarm (live particles), Particle
//! - `random.rs`: the counter-based random numbers
//! - `step.rs`: one fixed step of a swarm: age, move, emit; curves (`keys`)

pub mod random;
mod step;

pub use step::{keys, place};

use crate::math::{Mat4, Vec3};

/// The most particles one emitter can hold.
pub const MAX_COUNT: u32 = 1_000_000;

/// The shape particles start in, around the object's centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// Anywhere in a box of `area` metres.
    Box,
    /// Anywhere in a ball (an egg shape for unequal sizes) `area` metres across.
    Ball,
}

impl Area {
    pub const WORDS: &'static [&'static str] = &["box", "ball"];

    pub fn name(self) -> &'static str {
        match self {
            Area::Box => "box",
            Area::Ball => "ball",
        }
    }

    pub fn from_name(word: &str) -> Option<Area> {
        [Area::Box, Area::Ball].into_iter().find(|a| a.name() == word)
    }
}

/// Where particles live once born.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// In the world: they stay where they were born as the object moves on.
    World,
    /// In the object's frame (its place and turn): they move and turn with it.
    Local,
}

impl Space {
    pub const WORDS: &'static [&'static str] = &["world", "local"];

    pub fn name(self) -> &'static str {
        match self {
            Space::World => "world",
            Space::Local => "local",
        }
    }

    pub fn from_name(word: &str) -> Option<Space> {
        [Space::World, Space::Local].into_iter().find(|s| s.name() == word)
    }
}

/// What an object's particle lines say. Every field is one property
/// (`control/particle_value.rs` has their names, ranges and meanings).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    /// Making new particles now (`particles on`); live ones go on either way.
    pub on: bool,
    /// New particles a second while on.
    pub rate: f32,
    /// Particles a burst makes (when it turns on, and each `particles burst`).
    pub burst: u32,
    /// Seconds each lives, picked between the two.
    pub life: [f32; 2],
    /// Metres a second each starts with, picked between the two.
    pub speed: [f32; 2],
    /// The way they start moving, in the object's turn (zero: up).
    pub direction: Vec3,
    /// Degrees from `direction` they may start: 0 all along it, 180 every way.
    pub spread: f32,
    /// Metres a second squared that pulls them (in the world, or the object's frame in local space).
    pub gravity: Vec3,
    /// How fast they slow down: the speed shrinks by `1 / (1 + drag * step)` each step.
    pub drag: f32,
    /// Size in metres at 0, 1/3, 2/3 and 1 of the life.
    pub size: [f32; 4],
    /// Colour when born (linear, 0 to 1).
    pub color: Vec3,
    /// Colour when it dies; `None` stays `color`.
    pub color_end: Option<Vec3>,
    /// The colour's light is times this (glow above 1).
    pub brightness: f32,
    /// 0: its colour is its own light; 1: lit by the sun and sky like a matte dot.
    pub lit: f32,
    /// Opacity at 0, 1/3, 2/3 and 1 of the life.
    pub opacity: [f32; 4],
    /// 0: covers what is behind (smoke); 1: adds its light (fire); between: both.
    pub blend: f32,
    /// The size of the area they start in, metres along the object's X, Y, Z.
    pub area: Vec3,
    pub area_shape: Area,
    pub space: Space,
    /// At most this many alive; new ones past it are not made.
    pub max: u32,
    /// Mixed with the object's name into the random numbers.
    pub seed: u32,
    /// Drawn this many seconds of its motion long (0: a square).
    pub stretch: f32,
    /// Metres over which it fades in front of opaque surfaces (0: a hard cut).
    pub soft: f32,
}

impl Default for Emitter {
    fn default() -> Self {
        Emitter {
            on: true,
            rate: 10.0,
            burst: 0,
            life: [1.0, 1.0],
            speed: [1.0, 1.0],
            direction: Vec3::UP,
            spread: 0.0,
            gravity: Vec3::ZERO,
            drag: 0.0,
            size: [0.2; 4],
            color: Vec3::ONE,
            color_end: None,
            brightness: 1.0,
            lit: 0.0,
            opacity: [1.0, 1.0, 1.0, 0.0],
            blend: 0.0,
            area: Vec3::ZERO,
            area_shape: Area::Box,
            space: Space::World,
            max: 1000,
            seed: 0,
            stretch: 0.0,
            soft: 0.3,
        }
    }
}

/// One live particle: 32 bytes. Place and velocity are in the world, or
/// in the object's frame in local space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub at: Vec3,
    pub age: f32,
    pub velocity: Vec3,
    pub life: f32,
}

/// One emitter's live particles, as the last step left them.
#[derive(Clone, Debug, PartialEq)]
pub struct Swarm {
    /// Its object's name, for reports.
    pub name: Box<str>,
    pub emitter: Emitter,
    /// Its object's frame (place and turn, no size) at the last step.
    pub frame: Mat4,
    /// The drawn object (index in `Scene::objects`) a local swarm rides
    /// at each frame's own time; `None`: `frame`.
    pub ride: Option<u32>,
    /// The animation time of the last step.
    pub time: f32,
    /// Its object's layer bits (`scene::Layers`) and see-through `order`.
    pub layers: u16,
    pub order: f32,
    /// Not drawn (its object is hidden or a template); it still steps.
    pub hidden: bool,
    /// The random numbers' key (its name and `seed`; [`random::key`]).
    pub key: u64,
    /// Particles made so far: the next one's number.
    pub born: u64,
    /// The part of a particle the rate owes from earlier steps.
    pub carry: f32,
    /// Bursts asked for since the last step, in particles.
    pub bursts: u32,
    pub particles: Vec<Particle>,
}

impl Swarm {
    /// No particles yet; a burst waits if the emitter starts on.
    pub fn new(name: &str, emitter: Emitter) -> Swarm {
        let key = random::key(name, emitter.seed);
        let bursts = if emitter.on { emitter.burst } else { 0 };
        Swarm {
            name: name.into(),
            emitter,
            frame: Mat4::IDENTITY,
            ride: None,
            time: 0.0,
            layers: 0,
            order: 0.0,
            hidden: false,
            key,
            born: 0,
            carry: 0.0,
            bursts,
            particles: Vec::new(),
        }
    }

    /// Asks for one burst of the emitter's `burst` particles, made in the next step.
    pub fn burst(&mut self) {
        self.bursts = self.bursts.saturating_add(self.emitter.burst).min(MAX_COUNT);
    }
}
