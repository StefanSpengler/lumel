//! Collision for a walking player: the shapes solid objects collide as, and
//! the questions the player's step asks of them. The player is a capsule (a
//! segment with a radius). For each shape this answers: do they overlap
//! ([`overlaps`]), when does a moving capsule first touch it ([`sweep()`]), and
//! the shortest way out of everything it overlaps ([`push_out`]). A
//! [`Broadphase`] finds the solid objects that never move near a place
//! without testing every one; there are two, [`Bvh`] and [`Grid`], measured
//! against each other (see `tests/collision_speed.rs`). The tree is the one
//! to use: it stays fast on worlds of very mixed sizes, where the grid slows
//! down, and has no cell size to tune. [`Solids`] puts every solid of a
//! world in one tree, spinners and movers too.
//!
//! On top of those, the walking body's step ([`Body::step`]): carried by a
//! platform ([`carry()`]), squeezed out, moved and slid ([`slide()`]), steps
//! climbed and the ground felt for.
//!
//! Rules every query keeps: one contact distance, [`CONTACT_EPS`]; ties go to
//! the earliest hit, then the lowest index; f32 math in a fixed order, no
//! hashing, nothing that depends on threads. So the same moves give the
//! same results on any machine.
//!
//! Files: `mod.rs` (Capsule: the body, radius 0.35, height 1.8, eyes 1.6;
//! Shape: Box, Sphere, Rect from an Object; CollideAs; `CONTACT_EPS`, 0.001 m;
//! separation/overlaps; Broadphase + brute_force), `distance.rs` (exact
//! closest points, segment to box, no iteration), `sweep.rs` (sweep /
//! sweep_all: first touch by exact formulas for ball, side, face, edge,
//! corner; ties to the earliest then the lowest index), `push.rs` (push_out:
//! deepest first, 4 tries, else Squeezed), `bvh.rs` (Bvh: a tree of boxes),
//! `grid.rs` (Grid: cells over x/z; both are a Broadphase), `solids.rs`
//! (Solids: one Bvh over each solid's reach, the box it can never leave
//! while spinning or sliding; exact shapes per query at the step's time),
//! `cells.rs` (Cells: the solids added later, by place on wrapped x/z cells),
//! `slide.rs` (move-and-slide, pure: first_hit, slide with an across and an
//! up-down pass, step_up, ground: the 0.05 m probe, footing: the most upward
//! face at edges), `carry.rs` (what a moving or spinning platform does to a
//! point), `body.rs` (Body: capsule + velocity; Ground: what the walker
//! stands in, solids, shapes, objects, `Game` is one and NoGround is empty;
//! `Body::walk`: carry, squeeze (push out, else back to the last safe place),
//! across, up/down, probe), `tests.rs` (edges, corners, touching, sweeps
//! against stepping, push-out, both broadphases against brute force),
//! `walk_tests.rs` (one test per walking behaviour: steps, slopes, corners,
//! platforms, squeezes, 1,200 steps twice the same), `ray.rs` (rays against
//! boxes, balls and triangles, robust at edges and corners; Touch),
//! `cast.rs` (moving balls and boxes against shapes and triangles, still
//! overlaps, the nearest point of a triangle): what `game::queries` asks;
//! `cast_tests.rs` (its awkward cases: flat shapes, faces of no area),
//! `cast_random_tests.rs` (3,000 random casts against stepping along),
//! `filter.rs` (Filter: which pairs collide, by layers and masks).
//! Query speed per
//! broadphase: `cargo test --release --test collision_speed -- --ignored --nocapture`.

mod body;
mod bvh;
mod carry;
pub mod cast;
#[cfg(test)]
mod cast_random_tests;
#[cfg(test)]
mod cast_tests;
mod cells;
mod distance;
mod filter;
mod grid;
mod push;
pub mod ray;
mod slide;
mod solids;
mod sweep;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod walk_tests;

pub use body::{Body, Ground, NoGround, Stepped};
pub use bvh::Bvh;
pub use carry::{carry, Carry};
pub use filter::Filter;
pub use grid::Grid;
pub use push::{push_out, Squeezed};
pub use slide::{first_hit, footing, ground, slide, step_up, Near, Pass, Settings, Touched, ITERATIONS};
pub use solids::{reach, Solids};
pub use sweep::{sweep, sweep_all, Hit};

use crate::math::{Aabb, Vec3};
use crate::scene::Object;

/// How close counts as touching, in metres: a sweep stops this far from what
/// it hits, and a push-out leaves this much room.
pub const CONTACT_EPS: f32 = 0.001;

/// The walking player's body: a capsule this wide (radius) and tall, in metres.
pub const BODY_RADIUS: f32 = 0.35;
pub const BODY_HEIGHT: f32 = 1.8;
/// The eyes (the camera) above the feet, in metres.
pub const EYE_HEIGHT: f32 = 1.6;
/// Below this height a walking player has fallen out of the world.
pub const FALL_LIMIT: f32 = -50.0;

/// A segment from `a` to `b` with a radius: every point within `radius` of it.
/// The player's body is one standing upright.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

impl Capsule {
    /// An upright capsule whose bottom touches `feet`, `height` tall in all.
    pub fn standing(feet: Vec3, radius: f32, height: f32) -> Capsule {
        let up = (height - 2.0 * radius).max(0.0);
        let a = feet + Vec3::new(0.0, radius, 0.0);
        Capsule { a, b: a + Vec3::new(0.0, up, 0.0), radius }
    }

    /// The walking player's body with its eyes at `eyes`.
    pub fn body(eyes: Vec3) -> Capsule {
        Capsule::standing(eyes - Vec3::new(0.0, EYE_HEIGHT, 0.0), BODY_RADIUS, BODY_HEIGHT)
    }

    /// The same capsule moved by `by`.
    pub fn moved(&self, by: Vec3) -> Capsule {
        Capsule { a: self.a + by, b: self.b + by, ..*self }
    }

    /// The box around it.
    pub fn bounds(&self) -> Aabb {
        let r = Vec3::splat(self.radius);
        Aabb::new(self.a.min(self.b) - r, self.a.max(self.b) + r)
    }

    /// The box around everything it passes through while moving by `by`.
    pub fn swept_bounds(&self, by: Vec3) -> Aabb {
        let (from, to) = (self.bounds(), self.moved(by).bounds());
        Aabb::new(from.min.min(to.min), from.max.max(to.max))
    }
}

/// A box turned in space: its centre, its three unit axes and half its size
/// along each. With a half size of 0 along one axis it is a flat rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obb {
    pub center: Vec3,
    pub axes: [Vec3; 3],
    pub half: Vec3,
}

/// What a solid object collides as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Boxes, and models and stretched balls (as the box around them).
    Box(Obb),
    /// A ball with the same size along every axis.
    Sphere { center: Vec3, radius: f32 },
    /// A grid: its flat rectangle (the box's half size is 0 across it).
    Rect(Obb),
}

/// Which [`Shape`] an object collides as (the scene file's solid rules pick it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollideAs {
    Box,
    Sphere,
    Rect,
}

impl Shape {
    /// The shape of `object` at animation time `time`; `local` is the box
    /// around its mesh before placing (`Mesh::bounds`).
    pub fn of(object: &Object, local: Aabb, as_: CollideAs, time: f32) -> Shape {
        let turn = object.turn_matrix(time);
        let axes = [0, 1, 2].map(|c| Vec3::new(turn.m[0][c], turn.m[1][c], turn.m[2][c]));
        let s = object.scale;
        let half = local.size() * 0.5 * Vec3::new(s.x.abs(), s.y.abs(), s.z.abs());
        let center = object.model_matrix(time).transform_point(local.center());
        let obb = Obb { center, axes, half };
        match as_ {
            CollideAs::Box => Shape::Box(obb),
            CollideAs::Rect => Shape::Rect(obb),
            // A ball's corners lie on a sphere around its origin, and its
            // poles always reach it; at low detail the box is narrower or off
            // centre, so the box would cut corners that are drawn.
            CollideAs::Sphere => {
                Shape::Sphere { center: object.position_at(time), radius: local.max.y.max(-local.min.y) * s.x.abs() }
            }
        }
    }

    /// The box, lined up with the world axes, around the shape.
    pub fn bounds(&self) -> Aabb {
        match self {
            Shape::Box(o) | Shape::Rect(o) => {
                let reach = |k: usize| {
                    let axis = |i: usize| [o.axes[i].x, o.axes[i].y, o.axes[i].z][k].abs();
                    o.half.x * axis(0) + o.half.y * axis(1) + o.half.z * axis(2)
                };
                let r = Vec3::new(reach(0), reach(1), reach(2));
                Aabb::new(o.center - r, o.center + r)
            }
            Shape::Sphere { center, radius } => {
                Aabb::new(*center - Vec3::splat(*radius), *center + Vec3::splat(*radius))
            }
        }
    }
}

/// How a capsule and a shape lie: the gap between their surfaces (negative
/// when they overlap), the direction from the shape towards the capsule at
/// the closest points (zero when the capsule's segment is inside the shape),
/// and the closest point of the shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Separation {
    pub gap: f32,
    pub normal: Vec3,
    pub point: Vec3,
}

/// How `capsule` and `shape` lie (see [`Separation`]).
pub fn separation(capsule: &Capsule, shape: &Shape) -> Separation {
    let (seg_point, shape_point) = distance::closest(capsule.a, capsule.b, shape);
    let between = seg_point - shape_point;
    let dist = between.length();
    let normal = if dist > 0.0 { between * (1.0 / dist) } else { Vec3::ZERO };
    Separation { gap: dist - capsule.radius, normal, point: shape_point }
}

/// Whether they overlap. Touching (a gap of 0 or more) is not overlapping.
pub fn overlaps(capsule: &Capsule, shape: &Shape) -> bool {
    separation(capsule, shape).gap < 0.0
}

/// Finds which of a fixed set of boxes meet a given box, faster than
/// testing each. Every broadphase must give exactly [`brute_force`]'s answer.
pub trait Broadphase {
    /// Built once over `boxes`: each an object's index and its box. Indices should be unique.
    fn build(boxes: Vec<(u32, Aabb)>) -> Self
    where
        Self: Sized;
    /// The indices of every box that meets `area` (touching counts),
    /// ascending, into `out` (cleared first).
    fn query(&self, area: &Aabb, out: &mut Vec<u32>);
}

/// What a [`Broadphase`] query must find, by testing every box.
pub fn brute_force(boxes: &[(u32, Aabb)], area: &Aabb, out: &mut Vec<u32>) {
    out.clear();
    out.extend(boxes.iter().filter(|(_, b)| boxes_meet(b, area)).map(|(id, _)| *id));
    out.sort_unstable();
}

/// Whether two boxes overlap or touch.
pub fn boxes_meet(a: &Aabb, b: &Aabb) -> bool {
    a.min.x <= b.max.x
        && b.min.x <= a.max.x
        && a.min.y <= b.max.y
        && b.min.y <= a.max.y
        && a.min.z <= b.max.z
        && b.min.z <= a.max.z
}
