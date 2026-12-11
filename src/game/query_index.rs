//! Where the world's questions look (`queries.rs` asks them): every live
//! object with a shape, found fast, made only when the first question is
//! asked, so a game that never asks pays nothing but a branch per move.
//!
//! Two trees of boxes ([`Bvh`]). The still tree holds, by slot, the box each
//! object can never leave (`collision::reach`: its spin and its whole slide
//! included), built once. Whatever changes after that (moved, turned or sized
//! by a command, a tween, a track or its parent; spawned; removed) is marked,
//! and from then on the still tree's entry for that slot is ignored and the
//! slot lives in the moving tree instead, with its box now. Physics bodies,
//! which move every step, are always in the moving tree. The moving tree is
//! rebuilt only when a question comes and something changed since the last
//! build (its version), so a step that asks a hundred questions builds it
//! once, and a question right after a move in the same step sees the move.
//! When more than a quarter of the still objects have moved, the still
//! tree is built again from scratch (it would only be searched for nothing).
//!
//! What an object is answered as ([`Form`]): a solid object as what a
//! walking player collides with (its box, ball or flat grid); anything else
//! as what is drawn: a box mesh as its turned box, a ball mesh sized the
//! same along every axis as a ball, every other mesh (rings, models,
//! stretched balls, grids) as its triangles.

use super::{Game, Thing};
use crate::collision::{reach, Bvh, CollideAs, Shape};
use crate::math::{Aabb, Mat4, Vec3};
use crate::mesh::Mesh;

/// What an object answers questions as, at the step's time.
pub(super) enum Form<'a> {
    Shape(Shape),
    /// A mesh placed by its model matrix.
    Mesh(&'a Mesh, Mat4),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Box,
    Ball,
    Triangles,
}

/// A mesh that is exactly its box (12 triangles, every corner on the box),
/// a ball (every vertex as far from the centre), or triangles.
fn kind(mesh: &Mesh) -> Kind {
    let Some(b) = mesh.bounds() else { return Kind::Triangles };
    let edge = |v: f32, lo: f32, hi: f32| v == lo || v == hi;
    let on_corner = |p: Vec3| edge(p.x, b.min.x, b.max.x) && edge(p.y, b.min.y, b.max.y) && edge(p.z, b.min.z, b.max.z);
    if mesh.triangles.len() == 12 && mesh.vertices.iter().all(|v| on_corner(v.pos)) {
        return Kind::Box;
    }
    // Centred, as wide every way, every vertex at that distance (to rounding).
    let r = b.max.x.max(b.max.y).max(b.max.z);
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-4 * r;
    let centred = near(b.min.x, -b.max.x) && near(b.min.y, -b.max.y) && near(b.min.z, -b.max.z);
    let even = near(b.max.x, r) && near(b.max.y, r) && near(b.max.z, r);
    let on_ball = mesh.vertices.iter().all(|v| near(v.pos.length(), r));
    if r > 0.0 && centred && even && on_ball && mesh.triangles.len() >= 8 {
        return Kind::Ball;
    }
    Kind::Triangles
}

/// The box an object can never leave, if it can be asked about (a shape, in
/// the world). A physics body keeps its turn apart from its object's
/// (`physics.rs`): its box is its turned shape's at `time`, as it is now.
fn reach_of(t: &Thing, time: f32) -> Option<Aabb> {
    match (&t.object, t.local_box, t.template) {
        (Some(object), Some(local), false) if t.is_body() => {
            Some(t.shape(time).unwrap_or_else(|| Shape::of(object, local, CollideAs::Box, time)).bounds())
        }
        (Some(object), Some(local), false) => Some(reach(object, local)),
        _ => None,
    }
}

pub(super) struct Index {
    still: Bvh,
    /// Objects in the still tree.
    still_count: usize,
    /// By slot: changed since the still tree was built (look in the moving tree).
    marked: Vec<bool>,
    /// Marked slots that are not bodies, as marked (may repeat, may be gone).
    moved: Vec<u32>,
    /// Slots of physics bodies (always in the moving tree).
    bodies: Vec<u32>,
    moving: Bvh,
    // Small edits override leaves until a structural rebuild pays off.
    patches: std::collections::BTreeMap<u32, Option<Aabb>>,
    dirty: Vec<u32>,
    moved_bodies: bool,
    /// Bumped by every change; the moving tree is for `built`.
    version: u64,
    built: Option<u64>,
    /// Each mesh's kind, by mesh index, as the scene was when the index was made.
    kinds: Vec<Kind>,
    // Shared by all placements of a mesh. A revised mesh falls back to
    // the direct path rather than rebuilding a tree every animation step.
    triangles: Vec<std::sync::OnceLock<([u64; 2], Bvh)>>,
}

impl Index {
    pub(super) fn triangle_tree(&self, game: &Game, thing: &Thing) -> Option<&Bvh> {
        let id = thing.object.as_ref()?.mesh.index();
        let cache = self.triangles.get(id)?;
        let rev = game.scene.revisions()[id];
        let mesh = &game.scene.meshes()[id];
        if mesh.triangles.len() < 256 || rev[0] != rev[1] {
            return None;
        }
        let (version, tree) = cache.get_or_init(|| {
            let boxes = mesh
                .triangles
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let points = t.map(|k| mesh.vertices[k as usize].pos);
                    (i as u32, Aabb::around(points).expect("three vertices"))
                })
                .collect();
            (rev, Bvh::new(boxes))
        });
        (*version == rev).then_some(tree)
    }

    /// The index of the world as it is now.
    pub(super) fn new(game: &Game) -> Index {
        let mut still = Vec::new();
        let mut bodies = Vec::new();
        for (id, t) in game.things() {
            match reach_of(t, game.rules.time) {
                Some(_) if t.is_body() => bodies.push(id.index),
                Some(b) => still.push((id.index, b)),
                None => {}
            }
        }
        let mut marked = vec![false; game.slots.len()];
        for &slot in &bodies {
            marked[slot as usize] = true;
        }
        let kinds: Vec<_> = game.scene.meshes().iter().map(kind).collect();
        Index {
            still_count: still.len(),
            still: Bvh::new(still),
            marked,
            moved: Vec::new(),
            bodies,
            moving: Bvh::new(Vec::new()),
            patches: Default::default(),
            dirty: Vec::new(),
            moved_bodies: false,
            version: 0,
            built: None,
            triangles: (0..kinds.len()).map(|_| Default::default()).collect(),
            kinds,
        }
    }

    /// The object in `slot` moved, came or went.
    pub(super) fn changed(&mut self, slot: u32, body: bool) {
        let i = slot as usize;
        if i >= self.marked.len() {
            self.marked.resize(i + 1, false);
        }
        if body {
            if let Err(at) = self.bodies.binary_search(&slot) {
                self.bodies.insert(at, slot);
            }
        } else if !self.marked[i] {
            self.moved.push(slot);
        }
        if self.dirty.len() <= 128 {
            self.dirty.push(slot);
        }
        self.marked[i] = true;
        self.version += 1;
    }

    /// The physics bodies moved.
    pub(super) fn bodies_moved(&mut self) {
        self.moved_bodies = true;
        self.version += 1;
    }

    /// Makes the moving tree current (and the still one, after many moves).
    pub(super) fn refresh(&mut self, game: &Game) {
        if self.built == Some(self.version) {
            return;
        }
        if self.moved.len() > 64 && self.moved.len() * 4 > self.still_count {
            let version = self.version;
            *self = Index::new(game);
            self.version = version;
        }
        let time = game.rules.time;
        let live = |&slot: &u32| Some((slot, reach_of(game.slots.get(slot as usize)?.thing.as_ref()?, time)?));
        if self.built.is_some()
            && !self.moved_bodies
            && self.patches.len() + self.dirty.len() <= 128
            && self.moved.len() + self.bodies.len() >= 256
        {
            for slot in self.dirty.drain(..) {
                self.patches.insert(slot, live(&slot).map(|(_, b)| b));
            }
            self.built = Some(self.version);
            return;
        }
        self.patches.clear();
        self.dirty.clear();
        self.moved_bodies = false;
        let boxes: Vec<(u32, Aabb)> = self.moved.iter().chain(&self.bodies).filter_map(live).collect();
        let mut boxes = boxes;
        boxes.sort_unstable_by_key(|(slot, _)| *slot);
        boxes.dedup_by_key(|(slot, _)| *slot);
        self.moving = Bvh::new(boxes);
        self.built = Some(self.version);
    }

    /// Every slot whose box `reaches` accepts, each once, in no set order
    /// (the caller sorts): the still tree's unchanged ones, then the moving tree's.
    pub(super) fn visit(&self, reaches: &dyn Fn(&Aabb) -> bool, visit: &mut dyn FnMut(u32)) {
        let marked = &self.marked;
        self.still.visit(reaches, &mut |slot| {
            if !marked.get(slot as usize).copied().unwrap_or(false) {
                visit(slot);
            }
        });
        self.moving.visit(reaches, &mut |slot| {
            if !self.patches.contains_key(&slot) {
                visit(slot);
            }
        });
        for (&slot, b) in &self.patches {
            if b.as_ref().is_some_and(reaches) {
                visit(slot);
            }
        }
    }

    /// What `t` answers questions as at `time`.
    pub(super) fn form<'g>(&self, game: &'g Game, t: &Thing, time: f32) -> Option<Form<'g>> {
        if let Some(shape) = t.shape(time) {
            return Some(Form::Shape(shape));
        }
        let (object, local) = (t.object.as_ref()?, t.local_box?);
        let mesh = game.scene.mesh(object.mesh);
        let kind = self.kinds.get(object.mesh.index()).copied().unwrap_or_else(|| kind(mesh));
        let s = object.scale;
        let even = s.x.abs() == s.y.abs() && s.y.abs() == s.z.abs();
        Some(match kind {
            Kind::Box => Form::Shape(Shape::of(object, local, CollideAs::Box, time)),
            Kind::Ball if even => Form::Shape(Shape::of(object, local, CollideAs::Sphere, time)),
            _ => Form::Mesh(mesh, object.model_matrix(time)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_and_balls_are_told_from_other_meshes() {
        assert_eq!(kind(&Mesh::cube(1.0)), Kind::Box);
        assert_eq!(kind(&Mesh::uv_sphere(1.0, 8, 16)), Kind::Ball);
        assert_eq!(kind(&Mesh::uv_sphere(1.0, 32, 64)), Kind::Ball);
        assert_eq!(kind(&Mesh::torus(1.0, 0.3, 16, 8)), Kind::Triangles);
        assert_eq!(kind(&Mesh::grid(1.0, 4)), Kind::Triangles);
    }
}
