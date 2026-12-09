//! The solid objects of a world, found fast. Every solid gets a box it can
//! never leave, at any time: its own box if it stands still, a ball around
//! its centre if it spins, stretched over its whole path if it slides. Those
//! boxes go in one [`Bvh`] built once per world, so spinners and movers need
//! no rebuilding. A query asks the tree, then works out the exact shape of
//! each candidate at the step's time (the caller's job, so a mover started by
//! a trigger or a removed object is always current). Objects added later
//! (spawned copies, walkers, things a command moved) are kept by slot and
//! found by place (`cells.rs`), and physics
//! bodies (which go anywhere) in a list of their boxes now, set after each
//! physics step.

use super::cells::Cells;
use super::{boxes_meet, Broadphase, Bvh, Shape};
use crate::math::{Aabb, Vec3};
use crate::scene::Object;

pub struct Solids {
    /// The slot of each box in the tree, by its position.
    slots: Vec<u32>,
    tree: Bvh,
    /// Solids added after the tree was built, by slot.
    extra: Vec<(u32, Aabb)>,
    /// The same, found by place (`cells.rs`), so many moving every step stay cheap to ask.
    cells: Cells,
    /// Physics bodies and their boxes now, replaced after every physics step.
    bodies: Vec<(u32, Aabb)>,
    /// Test every solid instead of asking the tree (only to show the tree's worth).
    every: bool,
}

/// The box `object` (with mesh box `local`) can never leave.
pub fn reach(object: &Object, local: Aabb) -> Aabb {
    let at = |position: Vec3| {
        if object.spin == Vec3::ZERO {
            let mut still = object.clone();
            still.slide = None;
            still.position = position;
            return local.transformed(&still.model_matrix(0.0));
        }
        // Spinning: every corner stays as far from the centre as it is now.
        let mut far = 0.0f32;
        for c in local.corners() {
            far = far.max((c * object.scale).length());
        }
        Aabb::new(position - Vec3::splat(far), position + Vec3::splat(far))
    };
    let here = at(object.position);
    match &object.slide {
        None => here,
        Some(slide) => {
            let there = at(slide.to);
            Aabb::new(here.min.min(there.min), here.max.max(there.max))
        }
    }
}

impl Solids {
    /// Solids from their slots and the boxes they never leave ([`reach`]).
    pub fn new(solids: Vec<(u32, Aabb)>) -> Solids {
        let slots = solids.iter().map(|(slot, _)| *slot).collect();
        let boxes = solids.iter().enumerate().map(|(i, (_, b))| (i as u32, *b)).collect();
        let (extra, cells) = (Vec::new(), Cells::default());
        Solids { slots, tree: Bvh::build(boxes), extra, cells, bodies: Vec::new(), every: false }
    }

    /// Sets the physics bodies, each a slot and its box now (they move every
    /// step, so they live outside the tree).
    pub fn set_bodies(&mut self, bodies: Vec<(u32, Aabb)>) {
        self.bodies = bodies;
    }

    /// The bodies' list to refill (cleared) and give back with [`Solids::set_bodies`].
    pub fn take_bodies(&mut self) -> Vec<(u32, Aabb)> {
        let mut bodies = std::mem::take(&mut self.bodies);
        bodies.clear();
        bodies
    }

    /// Adds a solid made after the start (a spawned copy, or one a command
    /// moved), replacing what was added for its slot before. The added ones
    /// are kept by slot, so finding one is quick when many move each step.
    pub fn add(&mut self, slot: u32, reach: Aabb) {
        match self.extra.binary_search_by_key(&slot, |(s, _)| *s) {
            Ok(i) => {
                self.cells.put(slot, Some(&self.extra[i].1), reach);
                self.extra[i].1 = reach;
            }
            Err(i) => {
                self.cells.put(slot, None, reach);
                self.extra.insert(i, (slot, reach));
            }
        }
    }

    /// The box last [added](Solids::add) for `slot`, if any.
    pub fn added(&self, slot: u32) -> Option<Aabb> {
        self.extra.binary_search_by_key(&slot, |(s, _)| *s).ok().map(|i| self.extra[i].1)
    }

    /// The same solids, but every query tests all of them: the slowdown the
    /// step-time test plants to show it would notice a broken tree.
    pub fn testing_every_one(mut self) -> Solids {
        self.every = true;
        self
    }

    /// Every solid whose shape now meets `area`, as (slot, shape), by slot.
    /// `shape` gives a slot's shape at the step's time, `None` if it is gone.
    pub fn near(&self, area: &Aabb, shape: &dyn Fn(u32) -> Option<Shape>) -> Vec<(u32, Shape)> {
        let mut found = Vec::new();
        self.slots_near(area, true, &mut found);
        found
            .into_iter()
            .filter_map(|slot| shape(slot).map(|s| (slot, s)))
            .filter(|(_, s)| boxes_meet(&s.bounds(), area))
            .collect()
    }

    /// The slots of every solid whose box (the one it never leaves, or a
    /// body's box now) meets `area`, ascending, into `out` (cleared first).
    /// Without `bodies` the physics bodies are left out (what bodies collide
    /// with besides each other).
    pub fn slots_near(&self, area: &Aabb, bodies: bool, out: &mut Vec<u32>) {
        if self.every {
            out.clear();
            out.extend(self.slots.iter().copied());
        } else {
            self.tree.query(area, out);
            for i in out.iter_mut() {
                *i = self.slots[*i as usize];
            }
        }
        let meets = |(_, b): &&(u32, Aabb)| self.every || boxes_meet(b, area);
        if self.every || !self.cells.near(area, out) {
            out.extend(self.extra.iter().filter(meets).map(|(slot, _)| *slot));
        }
        if bodies {
            out.extend(self.bodies.iter().filter(meets).map(|(slot, _)| *slot));
        }
        out.sort_unstable();
        out.dedup();
    }
}
