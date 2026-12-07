//! Sleep: a body that stays slower than [`SLEEP_SPEED`] (its far points
//! too) counts how long; touching bodies form a group (union-find over this
//! step's contacts, the lowest index as the group's root), and a group whose
//! every body has been still for [`SLEEP_TIME`] falls asleep together. A
//! sleeping body costs nothing until something wakes its group: an awake
//! body touching it, a moving solid or the moving player reaching it, or
//! something it touches going away.

use super::solver::{Constraint, NONE};
use super::{World, SLEEP_SPEED, SLEEP_TIME};
use crate::math::Vec3;

/// After the solve: counts still time and puts still groups to sleep.
/// `pushed` are bodies the player pushed this step (they stay awake).
pub(super) fn update(w: &mut World, constraints: &[Constraint], awake: &[u32], pushed: &[u32], dt: f32) {
    for &i in awake {
        let b = &mut w.bodies[i as usize];
        let speed = b.velocity.length().max(b.extent() * b.spin.length());
        b.still_for = if speed > SLEEP_SPEED { 0.0 } else { b.still_for + dt };
    }
    for &i in pushed {
        w.bodies[i as usize].still_for = 0.0;
    }
    let mut parent: Vec<u32> = (0..w.bodies.len() as u32).collect();
    for c in constraints.iter().filter(|c| c.a != NONE && c.b != NONE && c.count > 0) {
        let (ra, rb) = (root(&mut parent, c.a), root(&mut parent, c.b));
        let (lo, hi) = (ra.min(rb), ra.max(rb));
        parent[hi as usize] = lo;
    }
    let mut least = vec![f32::INFINITY; w.bodies.len()];
    for &i in awake {
        let r = root(&mut parent, i) as usize;
        least[r] = least[r].min(w.bodies[i as usize].still_for);
    }
    for &i in awake {
        let r = root(&mut parent, i);
        if least[r as usize] >= SLEEP_TIME {
            let group = w.bodies[r as usize].slot;
            let b = &mut w.bodies[i as usize];
            (b.awake, b.velocity, b.spin, b.group) = (false, Vec3::ZERO, Vec3::ZERO, group);
        }
    }
}

/// The root of `i`'s group, halving the path on the way.
fn root(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let up = parent[parent[i as usize] as usize];
        parent[i as usize] = up;
        i = up;
    }
    i
}
