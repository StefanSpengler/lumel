//! Asking the world questions: what a ray, a moving ball or a moving box
//! hits first (or everything a ray passes through), what overlaps a ball or
//! a box, and what is nearest a point. Every object with a shape answers
//! (`query_index.rs` says as what), not only physics bodies; templates and
//! objects going this step don't.
//!
//! Answers are the live world at the step's time: a question right after a
//! script moved, spawned or destroyed something in the same step sees it.
//! A [`Found`] gives the object, the point, the surface's normal (facing the
//! question), the distance and whether it started inside (then distance 0,
//! normal against the direction, point the start). Ties are broken by
//! object ID, so the same world gives the same answers in the same order:
//! hits nearest first then by ID, overlaps by ID. A [`Filter`] keeps
//! objects with any of `tags`, drops those with any of `without`, keeps
//! only solid (or not solid) ones and only those in any of `layers` (a
//! question's mask against each object's layers, `layers.rs`; a layer name
//! the scene doesn't have is an error), and leaves out `ignore`.
//!
//! The index is made at the first question ([`Game::ask`]), so a game that
//! never asks pays for nothing.

use super::query_index::{Form, Index};
use super::{Game, ObjectId, TagSet};
use crate::collision::cast::{
    ball_shape, ball_triangle, box_shape, box_triangle, closest_on_shape, closest_on_triangle,
};
use crate::collision::ray::{ray_shape, ray_triangle, Touch};
use crate::collision::Shape;
use crate::control::command::ObjectValue;
use crate::math::{Aabb, Vec3};
use crate::scene::{Layers, ALL_LAYERS};

/// One question.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// The first thing along a ray (`dir` any length but 0).
    Ray { from: Vec3, dir: Vec3, max: f32 },
    /// Everything along a ray, nearest first.
    RayAll { from: Vec3, dir: Vec3, max: f32 },
    /// The first thing a ball moving along `dir` touches.
    Ball { from: Vec3, radius: f32, dir: Vec3, max: f32 },
    /// The first thing a box (lined up with the world, half size `half`) moving along `dir` touches.
    Box { from: Vec3, half: Vec3, dir: Vec3, max: f32 },
    /// Everything a ball overlaps (touching counts), by ID.
    OverlapBall { center: Vec3, radius: f32 },
    /// Everything a box overlaps (touching counts), by ID.
    OverlapBox { center: Vec3, half: Vec3 },
    /// The thing nearest a point, within `max`.
    Nearest { point: Vec3, max: f32 },
}

/// Which objects a question may find.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Keep only objects with any of these tags (none given: any object).
    pub tags: Vec<String>,
    /// Leave out objects with any of these tags.
    pub without: Vec<String>,
    /// Keep only solid objects (`Some(true)`) or only not solid ones.
    pub solid: Option<bool>,
    pub ignore: Vec<ObjectId>,
    /// Keep only objects in any of these layers (none given: any layer;
    /// `default` and the scene's layer names, `layers.rs`).
    pub layers: Vec<String>,
}

/// One answer (see the module doc).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub id: ObjectId,
    pub point: Vec3,
    pub normal: Vec3,
    pub distance: f32,
    pub inside: bool,
}

/// What a question cost: answers, and how many exact tests it made (one per
/// shape, one per triangle of a mesh).
#[derive(Debug)]
pub struct Answer {
    pub found: Vec<Found>,
    pub tested: usize,
}

/// Whether the ray `from + dir t`, t from 0 to `max`, meets `b` grown by `grow`.
fn ray_meets(from: Vec3, inv: [f32; 3], dir: [f32; 3], max: f32, b: &Aabb, grow: Vec3) -> bool {
    let (lo, hi, o) = (b.min - grow, b.max + grow, [from.x, from.y, from.z]);
    let (lo, hi) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    let (mut enter, mut exit) = (0.0f32, max);
    for i in 0..3 {
        if dir[i].abs() < 1e-20 {
            if o[i] < lo[i] || o[i] > hi[i] {
                return false;
            }
            continue;
        }
        let (a, c) = ((lo[i] - o[i]) * inv[i], (hi[i] - o[i]) * inv[i]);
        let (near, far) = if a <= c { (a, c) } else { (c, a) };
        enter = enter.max(near);
        exit = exit.min(far * (1.0 + 1e-6));
        if enter > exit {
            return false;
        }
    }
    true
}

/// The farthest a question reaches, and the biggest ball or box it moves, in metres.
pub const MAX_REACH: f32 = 100_000.0;
pub const MAX_SIZE: f32 = 10_000.0;

/// `ask` with its direction made unit length, or what is wrong with its numbers.
fn checked(ask: &Ask) -> Result<Ask, String> {
    let point = |p: Vec3, what: &str| match [p.x, p.y, p.z].iter().all(|v| v.is_finite() && v.abs() <= MAX_REACH) {
        true => Ok(p),
        false => Err(format!("{what} needs finite numbers within {MAX_REACH}")),
    };
    let reach = |m: f32| match m.is_finite() && (0.0..=MAX_REACH).contains(&m) {
        true => Ok(m),
        false => Err(format!("the longest distance must be 0 to {MAX_REACH} metres, got {m}")),
    };
    let size = |s: f32| match s.is_finite() && (0.0..=MAX_SIZE).contains(&s) {
        true => Ok(s),
        false => Err(format!("a radius or half size must be 0 to {MAX_SIZE} metres, got {s}")),
    };
    let dir = |d: Vec3| {
        let d = point(d, "a direction")?;
        match d.length() {
            l if l > 0.0 && l.is_finite() => Ok(d * (1.0 / l)),
            _ => Err("a direction can't be vec(0, 0, 0)".to_string()),
        }
    };
    let half = |h: Vec3| Ok::<Vec3, String>(Vec3::new(size(h.x)?, size(h.y)?, size(h.z)?));
    Ok(match *ask {
        Ask::Ray { from, dir: d, max } => Ask::Ray { from: point(from, "the start")?, dir: dir(d)?, max: reach(max)? },
        Ask::RayAll { from, dir: d, max } => {
            Ask::RayAll { from: point(from, "the start")?, dir: dir(d)?, max: reach(max)? }
        }
        Ask::Ball { from, radius, dir: d, max } => {
            Ask::Ball { from: point(from, "the start")?, radius: size(radius)?, dir: dir(d)?, max: reach(max)? }
        }
        Ask::Box { from, half: h, dir: d, max } => {
            Ask::Box { from: point(from, "the start")?, half: half(h)?, dir: dir(d)?, max: reach(max)? }
        }
        Ask::OverlapBall { center, radius } => {
            Ask::OverlapBall { center: point(center, "the centre")?, radius: size(radius)? }
        }
        Ask::OverlapBox { center, half: h } => Ask::OverlapBox { center: point(center, "the centre")?, half: half(h)? },
        Ask::Nearest { point: p, max } => Ask::Nearest { point: point(p, "the point")?, max: reach(max)? },
    })
}

impl Game {
    /// Answers `ask` for the objects `filter` lets through (see the module
    /// doc); an error for a zero direction or numbers out of range.
    pub fn ask(&mut self, ask: &Ask, filter: &Filter) -> Result<Answer, String> {
        let ask = checked(ask)?;
        let layers = match filter.layers.is_empty() {
            true => ALL_LAYERS,
            false => super::layers::bits_of(&self.scene.layers, ObjectValue::CollidesWith, &filter.layers.join(" "))
                .map_err(|e| e.replacen("collides-with", "the filter's layers", 1))?,
        };
        let mut index = self.queries.take().unwrap_or_else(|| Box::new(Index::new(self)));
        index.refresh(self);
        let answer = self.answer(&index, &ask, filter, layers);
        self.queries = Some(index);
        Ok(answer)
    }

    fn answer(&self, index: &Index, ask: &Ask, filter: &Filter, layers: Layers) -> Answer {
        let tags = self.tags_named(&filter.tags);
        let without = self.tags_named(&filter.without);
        let going = self.going();
        let keeps = |slot: u32| {
            let Some(t) = self.slots[slot as usize].thing.as_ref() else { return false };
            let id = ObjectId { index: slot, generation: self.slots[slot as usize].generation };
            let has = self.tags.set_of(slot);
            (filter.tags.is_empty() || has.meets(&tags))
                && !has.meets(&without)
                && (layers == ALL_LAYERS || t.filter().layers & layers != 0)
                && filter.solid.map_or(true, |s| s == t.solid.is_some())
                && !filter.ignore.contains(&id)
                && going.binary_search(&slot).is_err()
        };
        let (mut found, mut tested) = (Vec::new(), 0);
        let time = self.rules.time;
        let mut test = |slot: u32, limit: f32| -> Option<Found> {
            if !keeps(slot) {
                return None;
            }
            let t = self.slots[slot as usize].thing.as_ref()?;
            let id = ObjectId { index: slot, generation: self.slots[slot as usize].generation };
            let form = index.form(self, t, time)?;
            // A mesh costs what it does: one test per triangle.
            tested += match &form {
                Form::Mesh(mesh, _) => mesh.triangles.len(),
                Form::Shape(_) => 1,
            };
            // Preserve the existing script budget charge and triangle tie order.
            let mut candidates = Vec::new();
            let subset = if let Form::Mesh(_, m) = &form {
                if let Some(tree) = index.triangle_tree(self, t) {
                    let reaches = |b: &Aabb| {
                        let b = b.transformed(m);
                        match *ask {
                            Ask::Ray { from, dir, .. }
                            | Ask::RayAll { from, dir, .. }
                            | Ask::Ball { from, dir, .. }
                            | Ask::Box { from, dir, .. } => {
                                let grow = match *ask {
                                    Ask::Ball { radius, .. } => Vec3::splat(radius),
                                    Ask::Box { half, .. } => half,
                                    _ => Vec3::ZERO,
                                };
                                let pad = Vec3::splat(1e-5 * (1.0 + from.length() + limit + grow.length()));
                                ray_meets(
                                    from,
                                    [1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z],
                                    [dir.x, dir.y, dir.z],
                                    limit,
                                    &b,
                                    grow + pad,
                                )
                            }
                            _ => {
                                let (p, r) = match *ask {
                                    Ask::OverlapBox { center, half } => (center, half),
                                    Ask::OverlapBall { center, radius } => (center, Vec3::splat(radius)),
                                    Ask::Nearest { point, max } => (point, Vec3::splat(max)),
                                    _ => unreachable!(),
                                };
                                let r = r + Vec3::splat(1e-5 * (1.0 + p.length() + r.length()));
                                crate::collision::boxes_meet(&b, &Aabb::new(p - r, p + r))
                            }
                        }
                    };
                    tree.visit(&reaches, &mut |i| candidates.push(i));
                    if candidates.is_empty() {
                        return None;
                    }
                    candidates.sort_unstable();
                    Some(candidates.as_slice())
                } else {
                    None
                }
            } else {
                None
            };
            exact(ask, &form, limit, subset).map(|(point, normal, distance, inside)| Found {
                id,
                point,
                normal,
                distance,
                inside,
            })
        };
        match *ask {
            Ask::Ray { from, dir, max } | Ask::Ball { from, dir, max, .. } | Ask::Box { from, dir, max, .. } => {
                let grow = match *ask {
                    Ask::Ball { radius, .. } => Vec3::splat(radius),
                    Ask::Box { half, .. } => half,
                    _ => Vec3::ZERO,
                };
                // The nearest so far bounds the search; ties stay in, then go by ID.
                let best: std::cell::Cell<Option<Found>> = std::cell::Cell::new(None);
                let (d, inv) = ([dir.x, dir.y, dir.z], [1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z]);
                let limit = || best.get().map_or(max, |b| b.distance);
                let reaches = |b: &Aabb| ray_meets(from, inv, d, limit(), b, grow);
                index.visit(&reaches, &mut |slot| {
                    if let Some(f) = test(slot, limit()) {
                        let better = best.get().map_or(true, |b| (f.distance, f.id.index) < (b.distance, b.id.index));
                        if better {
                            best.set(Some(f));
                        }
                    }
                });
                found.extend(best.get());
            }
            Ask::RayAll { from, dir, max } => {
                let (d, inv) = ([dir.x, dir.y, dir.z], [1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z]);
                index
                    .visit(&|b| ray_meets(from, inv, d, max, b, Vec3::ZERO), &mut |slot| found.extend(test(slot, max)));
                found.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.id.index.cmp(&b.id.index)));
            }
            Ask::OverlapBall { center, radius: r } => {
                let area = Aabb::new(center - Vec3::splat(r), center + Vec3::splat(r));
                let meets = |b: &Aabb| crate::collision::boxes_meet(b, &area);
                index.visit(&meets, &mut |slot| found.extend(test(slot, 0.0)));
                found.sort_by_key(|f| f.id.index);
            }
            Ask::OverlapBox { center, half } => {
                let area = Aabb::new(center - half, center + half);
                let meets = |b: &Aabb| crate::collision::boxes_meet(b, &area);
                index.visit(&meets, &mut |slot| found.extend(test(slot, 0.0)));
                found.sort_by_key(|f| f.id.index);
            }
            Ask::Nearest { point, max } => {
                let area = Aabb::new(point - Vec3::splat(max), point + Vec3::splat(max));
                let meets = |b: &Aabb| crate::collision::boxes_meet(b, &area);
                index.visit(&meets, &mut |slot| found.extend(test(slot, max)));
                let best =
                    found.iter().min_by(|a, b| a.distance.total_cmp(&b.distance).then(a.id.index.cmp(&b.id.index)));
                found = best.copied().into_iter().collect();
            }
        }
        Answer { found, tested }
    }

    /// The tags among `names` the game knows (unknown ones carry nothing).
    fn tags_named(&self, names: &[String]) -> TagSet {
        let mut set = TagSet::default();
        for tag in names.iter().filter_map(|n| self.tags.find(n)) {
            set.put(tag, true);
        }
        set
    }

    /// The question index was told what changed (nothing without one).
    #[inline]
    pub(super) fn query_changed(&mut self, slot: u32) {
        if let Some(index) = self.queries.as_mut() {
            let body = self.slots.get(slot as usize).and_then(|s| s.thing.as_ref()).is_some_and(|t| t.is_body());
            index.changed(slot, body);
        }
    }
}

/// The answer of one object (its `form`) to `ask`, at most `limit` away:
/// (point, normal, distance, inside).
fn exact(ask: &Ask, form: &Form, limit: f32, subset: Option<&[u32]>) -> Option<(Vec3, Vec3, f32, bool)> {
    let tris = |mesh: &crate::mesh::Mesh, m: &crate::math::Mat4| {
        let v: Vec<Vec3> = mesh.vertices.iter().map(|v| m.transform_point(v.pos)).collect();
        mesh.triangles.iter().map(|t| [v[t[0] as usize], v[t[1] as usize], v[t[2] as usize]]).collect::<Vec<_>>()
    };
    // The first touch of a moving thing, and the triangle (if any) it touched.
    let first = |hit: &dyn Fn(&[Vec3; 3]) -> Option<Touch>, shape: &dyn Fn() -> Option<Touch>| match form {
        Form::Shape(_) => shape().map(|t| (t, None)),
        Form::Mesh(mesh, m) => {
            let mut best: Option<(Touch, Option<[Vec3; 3]>)> = None;
            let mut check = |tri| {
                if let Some(t) = hit(&tri) {
                    if best.map_or(true, |(b, _)| t.t < b.t) {
                        best = Some((t, Some(tri)));
                    }
                }
            };
            if let Some(ids) = subset {
                for &id in ids {
                    check(mesh.triangles[id as usize].map(|i| m.transform_point(mesh.vertices[i as usize].pos)));
                }
            } else {
                for tri in tris(mesh, m) {
                    check(tri);
                }
            }
            best
        }
    };
    let nearest = |p: Vec3| -> Vec3 {
        match form {
            Form::Shape(s) => closest_on_shape(p, s),
            Form::Mesh(mesh, m) => {
                if let Some(ids) = subset {
                    return ids
                        .iter()
                        .map(|&i| {
                            closest_on_triangle(
                                p,
                                mesh.triangles[i as usize].map(|j| m.transform_point(mesh.vertices[j as usize].pos)),
                            )
                        })
                        .min_by(|a, b| (*a - p).length().total_cmp(&(*b - p).length()))
                        .expect("nonempty candidates");
                }
                let points = tris(mesh, m).into_iter().map(|t| closest_on_triangle(p, t));
                points.min_by(|a, b| (*a - p).length().total_cmp(&(*b - p).length())).unwrap_or(p)
            }
        }
    };
    let shape = || match form {
        Form::Shape(s) => Some(*s),
        Form::Mesh(..) => None,
    };
    match *ask {
        Ask::Ray { from, dir, .. } | Ask::RayAll { from, dir, .. } => {
            let (t, _) =
                first(&|tri| ray_triangle(from, dir, limit, *tri), &|| ray_shape(from, dir, limit, &shape()?))?;
            Some((from + dir * t.t, t.normal, t.t, t.inside))
        }
        Ask::Ball { from, radius, dir, .. } => {
            let hit = |tri: &[Vec3; 3]| ball_triangle(from, radius, dir, limit, *tri);
            let (t, _) = first(&hit, &|| ball_shape(from, radius, dir, limit, &shape()?))?;
            let point = if t.inside { from } else { from + dir * t.t - t.normal * radius };
            Some((point, t.normal, t.t, t.inside))
        }
        Ask::Box { from, half, dir, .. } => {
            let hit = |tri: &[Vec3; 3]| box_triangle(from, half, dir, limit, *tri);
            let (t, tri) = first(&hit, &|| box_shape(from, half, dir, limit, &shape()?))?;
            // Where they touch: on a ball, the box's point nearest its centre;
            // else where both are nearest each other: the point of each nearest
            // the other in turn (alternating projections onto two convex
            // shapes), until it stays put, at most 64 times.
            let at = from + dir * t.t;
            let on_box = |p: Vec3| p.max(at - half).min(at + half);
            let touching = |on_it: &dyn Fn(Vec3) -> Vec3| {
                let mut p = on_it(at);
                for _ in 0..64 {
                    let next = on_it(on_box(p));
                    if next == p {
                        break;
                    }
                    p = next;
                }
                p
            };
            let point = match (t.inside, tri, form) {
                (true, ..) => from,
                (false, _, Form::Shape(Shape::Sphere { center, .. })) => on_box(*center),
                (false, Some(tri), _) => touching(&|p| closest_on_triangle(p, tri)),
                (false, None, _) => touching(&nearest),
            };
            Some((point, t.normal, t.t, t.inside))
        }
        Ask::OverlapBall { center, radius } => {
            let p = nearest(center);
            ((p - center).length() <= radius).then_some((p, Vec3::ZERO, 0.0, true))
        }
        Ask::OverlapBox { center, half } => {
            let none = Vec3::ZERO;
            let hit = |tri: &[Vec3; 3]| box_triangle(center, half, none, 0.0, *tri);
            first(&hit, &|| box_shape(center, half, none, 0.0, &shape()?))?;
            Some((center, none, 0.0, true))
        }
        Ask::Nearest { point, .. } => {
            let p = nearest(point);
            let distance = (p - point).length();
            let normal = if distance > 0.0 { (point - p) * (1.0 / distance) } else { Vec3::ZERO };
            (distance <= limit).then_some((p, normal, distance, distance == 0.0))
        }
    }
}
