//! Walkers' steps worked out on every core, with the same result as
//! stepping them one by one in slot order (`walkers.rs`).
//!
//! One by one, a walker meets the walkers before it where they went this
//! step and the rest where they were. Ahead, every walker steps at once
//! against the world as the step began, and also says where its step can
//! look at all (its reach). A step that starts overlapping nothing (no
//! push out, no going back to safety) only looks along its move: its start
//! grown by the move, a step up and the stick or probe below ([`along`]);
//! sweeps skip any solid whose box misses that, and a solid whose box
//! misses the start by [`MARGIN`] can't overlap it. Any other step may look
//! as far as `collision::Body::step_by` gathers solids from ([`anywhere`]).
//! Then, one by one in slot order, a guess is kept only if no walker before
//! it that moved had its shape in its reach, before or after its move (nor
//! the box the solids find it by, when that changed), and it doesn't stand
//! on one: then the step saw the same solids it would have
//! seen one by one, so it is the same step, bit for bit. Any other walker
//! steps again, one by one, as before.

use super::physics::{carry_in, Bodies};
use super::walkers::PLAYER_SLOT;
use super::{Slot, Thing};
use crate::collision::{overlaps, Capsule, Carry, Filter, Ground, Shape, Solids};
use crate::control::walk_body::{WalkBody, WalkerPart};
use crate::control::STEP;
use crate::math::{Aabb, Vec3};
use crate::scene::Object;
use std::cell::Cell;

/// One walker's step worked out ahead.
pub(super) struct Ahead {
    pub body: WalkBody,
    /// Where its centre starts and ends.
    pub centre: Vec3,
    pub to: Vec3,
    /// Its shape before and after.
    pub before: Option<Shape>,
    pub after: Option<Shape>,
    /// Where its step may look ([`along`] or [`anywhere`] around its start).
    pub reach: Aabb,
    /// What it stood on as the step began (it is carried by that).
    pub on: Option<u32>,
}

/// The world as one walker meets it ahead: the step's start, read only.
struct View<'a> {
    slots: &'a [Slot],
    solids: &'a Solids,
    physics: Option<&'a Bodies>,
    me: u32,
    player: Option<Shape>,
    /// Its layers and what it collides with (as `walkers.rs`'s `Others`).
    filter: Filter,
    /// How what it stands on carried it, once asked.
    carried: Cell<Option<Vec3>>,
}

impl Ground for View<'_> {
    fn solids(&self) -> &Solids {
        self.solids
    }
    fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
        match slot {
            PLAYER_SLOT => self.player.filter(|_| self.filter.meets(super::layers::PLAYER)),
            s if s == self.me => None,
            s => {
                let other = self.slots.get(s as usize)?.thing.as_ref()?;
                self.filter.meets(other.filter()).then(|| other.shape(time)).flatten()
            }
        }
    }
    fn object(&self, slot: u32) -> Option<&Object> {
        self.slots.get(slot as usize)?.thing.as_ref()?.object.as_ref()
    }
    fn carry(&self, slot: u32, point: Vec3, from: f32, to: f32) -> Carry {
        let c = carry_in(self.slots, self.physics, slot, point, from, to);
        self.carried.set(Some(c.moved));
        c
    }
}

/// The world's state a walker steps ahead in.
pub(super) struct Start<'a> {
    pub slots: &'a [Slot],
    pub solids: &'a Solids,
    pub physics: Option<&'a Bodies>,
    pub player: Option<Shape>,
    pub kinds: &'a [WalkerPart],
    pub times: (f32, f32),
}

impl Start<'_> {
    /// The step of walker `slot` with `body`, ahead (`None`: it doesn't step).
    pub(super) fn step(&self, slot: u32, mut body: WalkBody) -> Option<Ahead> {
        let t: &Thing = self.slots[slot as usize].thing.as_ref()?;
        let (o, part) = (t.object.as_ref()?, self.kinds.get(t.walker as usize - 1)?);
        let (since, time) = self.times;
        let centre = o.position_at(time);
        let on = body.body.standing_on;
        let started = body;
        let view = View {
            slots: self.slots,
            solids: self.solids,
            physics: self.physics,
            me: slot,
            player: self.player,
            filter: t.filter(),
            carried: Cell::new(None),
        };
        let (to, _) = body.step(part, centre, &view, (since, time));
        // Its shape there: a copy of its object, without its name (no name to copy).
        let mut object = o.renamed(crate::scene::Name::default());
        super::walkers::place(&mut object, centre, to, since, time);
        let (before, after) = (t.shape(time), t.shape_with(&object, time));
        // Where the collision step starts: where its object is or where its
        // body was (`WalkBody::step` picks), carried by what it stands on.
        let (here, was) = (part.capsule(centre), started.body.capsule);
        let moved = view.carried.get().unwrap_or(Vec3::ZERO);
        let starts = [here, was, here.moved(moved), was.moved(moved)];
        // Overlapping nothing there, nothing pushes it out (and it is never
        // sent back to its last safe place): it only looks along its move.
        let area = grown(bounds(&starts), MARGIN);
        let near = self.solids.near(&area, &|s| view.shape(s, time));
        let clear = near.iter().all(|(_, s)| starts.iter().all(|c| !overlaps(c, s)));
        let reach = match clear {
            true => grown(bounds(&starts), along(part, &started)),
            false => grown(
                bounds(&[here, was, started.body.safe, here.moved(moved), was.moved(moved)]),
                anywhere(part, &started),
            ),
        };
        Some(Ahead { body, centre, to, before, after, reach, on })
    }
}

/// Room for rounding around what a step looks at, metres.
const MARGIN: f32 = 0.01;

/// How far beyond its start a step that pushes nothing out may look: the
/// move across and up or down, a step up, and the stick (a step and the
/// steepest slope's drop) or probe below (`collision::slide`), with room to spare.
fn along(part: &WalkerPart, body: &WalkBody) -> f32 {
    let wanted = (body.wanted.x * body.wanted.x + body.wanted.z * body.wanted.z).sqrt();
    // At least the move across plus the move up or down (`WalkBody::step`'s travel).
    let travel = STEP * (wanted + body.body.velocity.y.abs() + part.gravity * STEP);
    let s = part.settings();
    (travel + s.stick_reach(STEP * wanted) + s.probe) * 1.01 + MARGIN
}

/// How far beyond its start (or its last safe place) any step may look:
/// [`along`] and a push out as long as the body (`collision::Body::step_by`'s box).
fn anywhere(part: &WalkerPart, body: &WalkBody) -> f32 {
    along(part, body) + (part.height + 2.0 * part.radius) * 1.01
}

fn bounds(capsules: &[Capsule]) -> Aabb {
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for c in capsules {
        let b = c.bounds();
        (lo, hi) = (lo.min(b.min), hi.max(b.max));
    }
    Aabb::new(lo, hi)
}

fn grown(b: Aabb, by: f32) -> Aabb {
    Aabb::new(b.min - Vec3::splat(by), b.max + Vec3::splat(by))
}

/// The walkers that moved so far in this step: their shapes' boxes before
/// and after, in a wrapped table of square cells over the ground, so
/// asking whether a box meets any costs a few cells. Kept between steps.
#[derive(Default)]
pub(super) struct Moved {
    /// `SIDE * SIDE` lists of boxes, made at the first box.
    cells: Vec<Vec<Aabb>>,
    /// The cells filled this step (to empty them for the next).
    used: Vec<u32>,
    /// Boxes too wide for the cells (or not finite).
    wide: Vec<Aabb>,
    /// The slots that moved, and whether each slot did (by slot).
    slots: Vec<u32>,
    did: Vec<bool>,
}

const CELL: f32 = 4.0;
const SIDE: i64 = 64;

/// The cells a box covers along x and z, `None` when it covers more than
/// four across (or isn't finite).
fn span(b: &Aabb) -> Option<[i64; 4]> {
    let finite = [b.min.x, b.min.z, b.max.x, b.max.z].iter().all(|v| v.is_finite());
    let cell = |v: f32| (v / CELL).floor() as i64;
    let s = [cell(b.min.x), cell(b.max.x), cell(b.min.z), cell(b.max.z)];
    let fits = |lo: i64, hi: i64| hi.checked_sub(lo).is_some_and(|d| (0..4).contains(&d));
    (finite && fits(s[0], s[1]) && fits(s[2], s[3])).then_some(s)
}

fn cell(x: i64, z: i64) -> usize {
    (x.rem_euclid(SIDE) * SIDE + z.rem_euclid(SIDE)) as usize
}

impl Moved {
    /// Starts a step with nothing moved (keeping the lists' room).
    pub(super) fn clear(&mut self) {
        for &c in &self.used {
            self.cells[c as usize].clear();
        }
        self.used.clear();
        self.wide.clear();
        for &s in &self.slots {
            self.did[s as usize] = false;
        }
        self.slots.clear();
    }

    /// The walker in `slot` moved: `boxes` are where it was and is (its
    /// shape's boxes, and the boxes the solids find it by).
    pub(super) fn add(&mut self, slot: u32, boxes: impl Iterator<Item = Aabb>) {
        self.slots.push(slot);
        if self.did.len() <= slot as usize {
            self.did.resize(slot as usize + 1, false);
        }
        self.did[slot as usize] = true;
        if self.cells.is_empty() {
            self.cells.resize_with((SIDE * SIDE) as usize, Vec::new);
        }
        for b in boxes {
            let Some([x0, x1, z0, z1]) = span(&b) else {
                self.wide.push(b);
                continue;
            };
            for x in x0..=x1 {
                for z in z0..=z1 {
                    let c = cell(x, z);
                    if self.cells[c].is_empty() {
                        self.used.push(c as u32);
                    }
                    self.cells[c].push(b);
                }
            }
        }
    }

    /// Whether a guess made for `reach`, standing on `on`, still holds:
    /// no moved walker's box meets `reach`, and it doesn't stand on one.
    pub(super) fn keeps(&self, reach: &Aabb, on: Option<u32>) -> bool {
        if on.is_some_and(|s| self.did.get(s as usize).copied().unwrap_or(false)) {
            return false;
        }
        let meets = |b: &Aabb| crate::collision::boxes_meet(b, reach);
        if self.wide.iter().any(meets) {
            return false;
        }
        if self.cells.is_empty() {
            return true;
        }
        // A reach wider than the table checks every cell (all boxes are in one).
        let Some([x0, x1, z0, z1]) = span(reach) else {
            return !self.used.iter().any(|&c| self.cells[c as usize].iter().any(meets));
        };
        (x0..=x1).all(|x| (z0..=z1).all(|z| !self.cells[cell(x, z)].iter().any(meets)))
    }
}
