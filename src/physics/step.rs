//! One world step, in this order:
//! 1. wake: sleeping bodies that a moving solid or a moving player reaches;
//!    with nothing awake the step ends here (a world asleep costs nothing);
//! 2. find contacts: pairs of bodies (a grid or sort and sweep, `broad.rs`; at least one awake;
//!    many pairs are tested on every core, each on its own, kept in pair
//!    order) and each awake body against the solids near it, only pairs
//!    whose layers and masks meet (`collision::Filter`), each box grown by
//!    how far it may go this step; points carry last step's impulses by
//!    their ids; sleeping bodies keep the contacts they fell asleep with;
//! 3. a sleeping body touched by an awake one wakes, with its group;
//! 4. solve (`solver.rs`), the player's push last, capped;
//! 5. keep the impulses, note new pushes as hits (by pair), and put still
//!    groups to sleep (`sleep.rs`).

use super::body::Body;
use super::collide::{collide, Manifold};
use super::solver::{Anchor, Constraint, NONE, SUBSTEPS};
use super::{broad, sleep, Contact, Hit, Pusher, Statics, World, SPECULATIVE};
use crate::collision::separation;
use crate::math::{Aabb, Vec3};

/// Lists kept between steps so a step allocates little.
#[derive(Default)]
pub(super) struct Scratch {
    boxes: Vec<(Aabb, bool)>,
    margins: Vec<f32>,
    broad: broad::Scratch,
    pairs: Vec<(u32, u32)>,
    slots: Vec<u32>,
    movers: Vec<Aabb>,
}

/// Body pairs a task tests for contact (fewer pairs in all: one thread).
const PAIRS_PER_TASK: usize = 256;

fn grown(b: Aabb, by: f32) -> Aabb {
    Aabb::new(b.min - Vec3::splat(by), b.max + Vec3::splat(by))
}

pub(super) fn run(w: &mut World, dt: f32, statics: &dyn Statics, player: Option<Pusher>) {
    w.hits.clear();
    w.solved.clear();
    if w.bodies.is_empty() {
        return;
    }
    let mut s = std::mem::take(&mut w.scratch);
    s.movers.clear();
    statics.moving(&mut s.movers);
    if s.movers.len() >= 16 && w.bodies.len() >= 64 {
        // Index the smaller-lived mover bounds once. Each sleeper needs
        // just one overlapping mover to wake its entire group.
        let tree = crate::collision::Bvh::new(s.movers.iter().enumerate().map(|(i, b)| (i as u32, *b)).collect());
        let mut groups = Vec::new();
        for b in w.bodies.iter().filter(|b| !b.awake) {
            let area = b.bounds();
            let hit = std::cell::Cell::new(false);
            tree.visit(&|a| !hit.get() && crate::collision::boxes_meet(a, &area), &mut |_| hit.set(true));
            if hit.get() {
                groups.push(b.group);
            }
        }
        w.wake_groups(&groups);
    } else {
        for area in &s.movers {
            w.wake_where(area);
        }
    }
    if let Some(p) = player.filter(|p| p.velocity != Vec3::ZERO) {
        w.wake_where(&grown(p.capsule.bounds(), SPECULATIVE));
    }
    if w.bodies.iter().any(|b| b.awake) {
        find_contacts(w, &mut s, dt, statics);
        solve(w, dt, statics, player);
    }
    w.scratch = s;
}

fn find_contacts(w: &mut World, s: &mut Scratch, dt: f32, statics: &dyn Statics) {
    s.boxes.clear();
    s.margins.clear();
    for b in &w.bodies {
        let margin = if b.awake { SPECULATIVE + b.velocity.length() * dt } else { 0.0 };
        s.margins.push(margin);
        s.boxes.push((grown(b.bounds(), margin), b.awake));
    }
    broad::pairs(&s.boxes, &mut s.broad, &mut s.pairs);
    let old = std::mem::take(&mut w.contacts);
    let mut new = Vec::with_capacity(old.len() + 8);
    let threads = crate::render::parallel::default_threads().min(w.threads);
    pair_contacts(&w.bodies, &s.pairs, &old, dt, threads, &mut new);
    for (i, b) in w.bodies.iter().enumerate().filter(|(_, b)| b.awake) {
        statics.near(&s.boxes[i].0, &mut s.slots);
        let shape = b.shape();
        for &slot in &s.slots {
            if !b.filter.meets(statics.filter(slot)) {
                continue;
            }
            let Some(other) = statics.shape(slot) else { continue };
            let m = collide(&shape, &other, s.margins[i]);
            if m.count > 0 {
                new.push(carried(b.slot, slot, false, m, &old));
            }
        }
    }
    // Sleeping bodies keep the contacts they fell asleep with.
    let awake = |slot: u32| w.body(slot).is_some_and(|b| b.awake);
    new.extend(old.into_iter().filter(|c| !awake(c.a) && !(c.b_body && awake(c.b))));
    new.sort_by_key(Contact::key);
    // Touching a sleeping body wakes it and everything it sleeps with.
    let groups: Vec<u32> = new
        .iter()
        .filter(|c| c.b_body && awake(c.a) != awake(c.b))
        .filter_map(|c| [c.a, c.b].into_iter().find_map(|s| w.body(s).filter(|b| !b.awake).map(|b| b.group)))
        .collect();
    w.contacts = new;
    w.wake_groups(&groups);
}

/// The contacts of body `pairs` (warm started from `old`) onto `out`, in
/// pair order; each pair on its own, so many pairs share `threads` threads.
pub(super) fn pair_contacts(
    bodies: &[Body],
    pairs: &[(u32, u32)],
    old: &[Contact],
    dt: f32,
    threads: usize,
    out: &mut Vec<Contact>,
) {
    let pair = |&(i, j): &(u32, u32)| {
        let (a, b) = (&bodies[i as usize], &bodies[j as usize]);
        if !a.filter.meets(b.filter) {
            return None;
        }
        let margin = SPECULATIVE + (a.velocity - b.velocity).length() * dt;
        let m = collide(&a.shape(), &b.shape(), margin);
        (m.count > 0).then(|| carried(a.slot, b.slot, true, m, old))
    };
    if threads < 2 || pairs.len() < 2 * PAIRS_PER_TASK {
        out.extend(pairs.iter().filter_map(pair));
        return;
    }
    let chunks: Vec<&[(u32, u32)]> = pairs.chunks(PAIRS_PER_TASK).collect();
    let found = crate::render::parallel::run_each(chunks, threads, |c| c.iter().filter_map(pair).collect::<Vec<_>>());
    out.extend(found.into_iter().flatten());
}

/// A new contact, warm started from the same pair's points last step (same features, same ids).
fn carried(a: u32, b: u32, b_body: bool, manifold: Manifold, old: &[Contact]) -> Contact {
    let mut c = Contact { a, b, b_body, manifold, impulses: [(0.0, [0.0; 2]); 4], pushing: false };
    if let Ok(k) = old.binary_search_by_key(&c.key(), Contact::key) {
        let was = &old[k];
        c.pushing = was.pushing;
        if was.manifold.key == manifold.key {
            for (p, impulse) in manifold.points().iter().zip(c.impulses.iter_mut()) {
                if let Some(at) = was.manifold.points().iter().position(|q| q.id == p.id) {
                    *impulse = was.impulses[at];
                }
            }
        }
    }
    c
}

fn solve(w: &mut World, dt: f32, statics: &dyn Statics, player: Option<Pusher>) {
    let awake: Vec<u32> = (0..w.bodies.len() as u32).filter(|&i| w.bodies[i as usize].awake).collect();
    let mut constraints = Vec::with_capacity(w.contacts.len() + 4);
    let mut from = Vec::with_capacity(w.contacts.len());
    for (k, c) in w.contacts.iter().enumerate() {
        let ia = w.find(c.a).expect("contacts name live bodies");
        let a = &w.bodies[ia];
        if !a.awake {
            continue;
        }
        let (ib, surface, push_out) = if c.b_body {
            let ib = w.find(c.b).expect("contacts name live bodies");
            let other = &w.bodies[ib];
            (ib as u32, (other.friction, other.bounce), a.push_out_speed.min(other.push_out_speed))
        } else {
            (NONE, statics.surface(c.b), a.push_out_speed)
        };
        let mut anchors = [Anchor::default(); 4];
        for (p, (anchor, &(normal, tangent))) in c.manifold.points().iter().zip(anchors.iter_mut().zip(&c.impulses)) {
            anchor.ra = p.pos - a.center;
            anchor.rb = if c.b_body { p.pos - w.bodies[ib as usize].center } else { Vec3::ZERO };
            anchor.kinematic = if c.b_body { Vec3::ZERO } else { statics.velocity(c.b, p.pos) };
            (anchor.separation, anchor.normal, anchor.tangent) = (p.separation, normal, tangent);
        }
        let friction = (a.friction * surface.0).sqrt();
        let bounce = a.bounce.max(surface.1);
        constraints.push(Constraint::new(ia as u32, ib, &c.manifold, anchors, (friction, bounce, push_out)));
        from.push(k);
    }
    let contacts = constraints.len();
    if let Some(p) = player {
        let reach = grown(p.capsule.bounds(), SPECULATIVE);
        for &i in &awake {
            let b = &w.bodies[i as usize];
            if !p.filter.meets(b.filter) || !crate::collision::boxes_meet(&b.bounds(), &reach) {
                continue;
            }
            let sep = separation(&p.capsule, &b.shape());
            if sep.gap > SPECULATIVE || sep.normal == Vec3::ZERO {
                continue;
            }
            // Pushed at the height of its middle, so a shove slides a crate
            // rather than tipping it (a push off to one side still turns it).
            let ra = Vec3::new(sep.point.x - b.center.x, 0.0, sep.point.z - b.center.z);
            let mut anchors = [Anchor::default(); 4];
            (anchors[0].ra, anchors[0].separation, anchors[0].kinematic) = (ra, sep.gap, p.velocity);
            let m = Manifold { normal: sep.normal, count: 1, ..Manifold::default() };
            let mut c = Constraint::new(i, NONE, &m, anchors, (0.0, 0.0, b.push_out_speed));
            (c.cap, c.presses) = (w.push * dt / SUBSTEPS as f32, true);
            constraints.push(c);
        }
    }
    let threads = crate::render::parallel::default_threads();
    super::islands::solve(&mut w.bodies, &awake, &mut constraints, (w.gravity, dt), threads.min(w.threads));
    for (c, &k) in constraints[..contacts].iter().zip(&from) {
        let contact = &mut w.contacts[k];
        for (impulse, anchor) in contact.impulses.iter_mut().zip(&c.anchors[..c.count]) {
            *impulse = (anchor.normal, anchor.tangent);
        }
        let total: f32 = c.anchors[..c.count].iter().map(|p| p.total).sum();
        let pushing = total > 0.0;
        if pushing && !contact.pushing {
            let points = contact.manifold.points().iter().zip(&c.anchors);
            let point = points.fold(Vec3::ZERO, |sum, (p, anchor)| sum + p.pos * (anchor.total / total));
            let lower_first = contact.a < contact.b;
            let normal = if lower_first { contact.manifold.normal } else { -contact.manifold.normal };
            let (lo, hi) = contact.key();
            w.hits.push(Hit { a: lo, b: hi, point, normal, impulse: total });
        }
        contact.pushing = pushing;
    }
    let pushed: Vec<u32> = constraints[contacts..].iter().filter(|c| c.anchors[0].total > 0.0).map(|c| c.a).collect();
    sleep::update(w, &constraints, &awake, &pushed, dt);
    w.solved = awake;
}
