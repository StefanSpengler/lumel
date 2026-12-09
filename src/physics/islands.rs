//! The soft step per island, islands on every core. Bodies that touch
//! (through other bodies; a still solid joins nothing) form an island, and
//! the solver (`solver.rs`) only ever changes a constraint's own two bodies
//! and each awake body on its own, so solving each island alone, with its
//! constraints in their order and its bodies in theirs, gives every body
//! and constraint the same bits as solving all together. Islands are
//! copied out (each its bodies and constraints, renumbered), solved on the
//! worker threads in batches of about even work, and copied back.

use super::body::Body;
use super::solver::{self, Constraint, NONE};
use crate::math::Vec3;

/// Fewer awake bodies than this, or one island: all on the step's thread.
const SPLIT_FROM: usize = 32;
/// Batches per thread, so a big island doesn't leave the rest idle.
const BATCHES_PER_THREAD: usize = 4;

/// One island: its bodies' indices (ascending), which of them are awake
/// (by place in that list) and its constraints' indices (ascending).
#[derive(Default)]
struct Island {
    bodies: Vec<u32>,
    awake: Vec<u32>,
    constraints: Vec<u32>,
}

/// [`solver::solve`] over `bodies`, island by island on up to `threads` threads.
pub(super) fn solve(
    bodies: &mut [Body],
    awake: &[u32],
    constraints: &mut [Constraint],
    (gravity, dt): (Vec3, f32),
    threads: usize,
) {
    if threads < 2 || awake.len() < SPLIT_FROM {
        return solver::solve(bodies, awake, constraints, gravity, dt);
    }
    let islands = islands(bodies.len(), awake, constraints);
    if islands.len() < 2 {
        return solver::solve(bodies, awake, constraints, gravity, dt);
    }
    // Each body's place in its island.
    let mut local = vec![NONE; bodies.len()];
    for island in &islands {
        for (k, &b) in island.bodies.iter().enumerate() {
            local[b as usize] = k as u32;
        }
    }
    let work = |i: &Island| i.bodies.len() + 4 * i.constraints.len();
    let goal = islands.iter().map(work).sum::<usize>().div_ceil(threads * BATCHES_PER_THREAD).max(1);
    let mut batches: Vec<Vec<&Island>> = vec![Vec::new()];
    let mut sum = 0;
    for island in &islands {
        if sum >= goal {
            batches.push(Vec::new());
            sum = 0;
        }
        sum += work(island);
        batches.last_mut().expect("one batch at least").push(island);
    }
    let (shared_bodies, shared_constraints, local) = (&*bodies, &*constraints, &local);
    let solved = crate::render::parallel::run_each(batches, threads, |batch| {
        batch
            .into_iter()
            .map(|island| {
                let mut b: Vec<Body> = island.bodies.iter().map(|&i| shared_bodies[i as usize].clone()).collect();
                let renumber = |i: u32| if i == NONE { NONE } else { local[i as usize] };
                let mut c: Vec<Constraint> = island
                    .constraints
                    .iter()
                    .map(|&k| {
                        let mut c = shared_constraints[k as usize].clone();
                        (c.a, c.b) = (renumber(c.a), renumber(c.b));
                        c
                    })
                    .collect();
                solver::solve(&mut b, &island.awake, &mut c, gravity, dt);
                (island, b, c)
            })
            .collect::<Vec<_>>()
    });
    for (island, b, c) in solved.into_iter().flatten() {
        for (&i, body) in island.bodies.iter().zip(b) {
            bodies[i as usize] = body;
        }
        for (&k, mut solved) in island.constraints.iter().zip(c) {
            let was = &constraints[k as usize];
            (solved.a, solved.b) = (was.a, was.b);
            constraints[k as usize] = solved;
        }
    }
}

/// The islands of the awake bodies and every body a constraint joins to
/// them, in order of their lowest body.
fn islands(count: usize, awake: &[u32], constraints: &[Constraint]) -> Vec<Island> {
    let mut parent: Vec<u32> = (0..count as u32).collect();
    for c in constraints.iter().filter(|c| c.b != NONE) {
        let (ra, rb) = (root(&mut parent, c.a), root(&mut parent, c.b));
        parent[ra.max(rb) as usize] = ra.min(rb);
    }
    // Which island each root is (by first body), and every body in one.
    let mut which = vec![NONE; count];
    let mut member = vec![false; count];
    for &i in awake {
        member[i as usize] = true;
    }
    for c in constraints {
        for i in [c.a, c.b].into_iter().filter(|&i| i != NONE) {
            member[i as usize] = true;
        }
    }
    let mut islands: Vec<Island> = Vec::new();
    for i in (0..count as u32).filter(|&i| member[i as usize]) {
        let r = root(&mut parent, i) as usize;
        if which[r] == NONE {
            which[r] = islands.len() as u32;
            islands.push(Island::default());
        }
        islands[which[r] as usize].bodies.push(i);
    }
    let mut place = vec![0u32; count];
    for island in &islands {
        for (k, &b) in island.bodies.iter().enumerate() {
            place[b as usize] = k as u32;
        }
    }
    for &i in awake {
        let island = &mut islands[which[root(&mut parent, i) as usize] as usize];
        island.awake.push(place[i as usize]);
    }
    for (k, c) in constraints.iter().enumerate() {
        islands[which[root(&mut parent, c.a) as usize] as usize].constraints.push(k as u32);
    }
    islands
}

/// The root of `i`'s set, halving the path on the way.
fn root(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let up = parent[parent[i as usize] as usize];
        parent[i as usize] = up;
        i = up;
    }
    i
}
