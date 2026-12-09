//! The solids added after the start (walkers, spawned copies, things a
//! command moved), found without testing each: square cells over the
//! ground (x and z), wrapped onto a fixed table of [`SIDE`] x [`SIDE`]
//! buckets, so the world needs no bounds and moving a box only touches the
//! buckets it leaves and enters. Boxes far apart may share a bucket; every
//! candidate is tested against the query's box exactly, so the answer is
//! the same set the full list gives (callers sort it). A box covering more
//! than [`SIDE`] cells along x or z (or inside out, or not finite) goes in a list every
//! query tests, and a query covering more than [`MOST`] buckets tests
//! everything. No hashing: where a box goes is plain arithmetic.

use super::boxes_meet;
use crate::math::Aabb;

/// A cell's side, in metres: about a walker's reach in one step.
const CELL: f32 = 4.0;
/// Buckets along x and along z.
const SIDE: i64 = 64;
/// Most buckets a query visits before it tests everything instead.
const MOST: i64 = 64;

#[derive(Default)]
pub(super) struct Cells {
    /// `SIDE * SIDE` buckets of (slot, box), made at the first box.
    buckets: Vec<Vec<(u32, Aabb)>>,
    /// Boxes too wide (or too strange) for the buckets.
    wide: Vec<(u32, Aabb)>,
}

/// The cells a box covers along x and z, `None` when wider than the table,
/// inside out (min past max) or not finite. Cells are saturated to the
/// `i64` range, so a huge box can't overflow the width.
fn span(b: &Aabb) -> Option<[i64; 4]> {
    let finite = [b.min.x, b.min.z, b.max.x, b.max.z].iter().all(|v| v.is_finite());
    let cell = |v: f32| (v / CELL).floor() as i64;
    let s = [cell(b.min.x), cell(b.max.x), cell(b.min.z), cell(b.max.z)];
    let fits = |lo: i64, hi: i64| hi.checked_sub(lo).is_some_and(|d| (0..SIDE).contains(&d));
    (finite && fits(s[0], s[1]) && fits(s[2], s[3])).then_some(s)
}

fn bucket(x: i64, z: i64) -> usize {
    (x.rem_euclid(SIDE) * SIDE + z.rem_euclid(SIDE)) as usize
}

impl Cells {
    /// Puts `slot`'s box `now`, taking out its box `before` first if it had one.
    pub(super) fn put(&mut self, slot: u32, before: Option<&Aabb>, now: Aabb) {
        if let Some(b) = before {
            self.each(b, |list| {
                if let Some(i) = list.iter().position(|(s, _)| *s == slot) {
                    list.swap_remove(i);
                }
            });
        }
        if self.buckets.is_empty() {
            self.buckets.resize_with((SIDE * SIDE) as usize, Vec::new);
        }
        self.each(&now, |list| list.push((slot, now)));
    }

    /// Calls `f` on each list `b` is kept in.
    fn each(&mut self, b: &Aabb, mut f: impl FnMut(&mut Vec<(u32, Aabb)>)) {
        let Some([x0, x1, z0, z1]) = span(b) else { return f(&mut self.wide) };
        for x in x0..=x1 {
            for z in z0..=z1 {
                f(&mut self.buckets[bucket(x, z)]);
            }
        }
    }

    /// Adds the slot of every box that meets `area` to `out` (a slot once
    /// per bucket it is in), or returns false, adding nothing, when `area`
    /// covers too many buckets to be worth it.
    pub(super) fn near(&self, area: &Aabb, out: &mut Vec<u32>) -> bool {
        let Some([x0, x1, z0, z1]) = span(area).filter(|s| (s[1] - s[0] + 1) * (s[3] - s[2] + 1) <= MOST) else {
            return false;
        };
        let meets = |(_, b): &&(u32, Aabb)| boxes_meet(b, area);
        out.extend(self.wide.iter().filter(meets).map(|(slot, _)| *slot));
        if self.buckets.is_empty() {
            return true;
        }
        for x in x0..=x1 {
            for z in z0..=z1 {
                out.extend(self.buckets[bucket(x, z)].iter().filter(meets).map(|(slot, _)| *slot));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    #[test]
    fn finds_what_the_full_list_finds_as_boxes_move() {
        // Boxes of many sizes all over (some far apart sharing buckets, one huge,
        // one not finite) moving step by step, asked about from many places.
        let mut n = 7u64;
        let mut next = || {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (n >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut all: Vec<(u32, Aabb)> = Vec::new();
        let mut cells = Cells::default();
        for step in 0..60 {
            for k in 0..150u32 {
                let size = if k == 3 { 900.0 } else { 0.2 + next() * 6.0 };
                let at = Vec3::new(next() * 1200.0 - 600.0, next() * 4.0, next() * 1200.0 - 600.0);
                let mut b = Aabb::new(at, at + Vec3::splat(size));
                if k == 5 {
                    b.max.x = f32::INFINITY;
                }
                if k == 6 {
                    b.max.x = 4e19; // past the i64 cells: must not overflow or hang
                }
                if k == 7 {
                    (b.min.z, b.max.z) = (b.max.z, b.min.z - 1.0); // inside out, still meets some areas
                }
                if (k + step) % 3 == 0 || step == 0 {
                    let before = all.iter().position(|(s, _)| *s == k);
                    cells.put(k, before.map(|i| &all[i].1), b);
                    match before {
                        Some(i) => all[i].1 = b,
                        None => all.push((k, b)),
                    }
                }
            }
            for _ in 0..40 {
                let at = Vec3::new(next() * 1200.0 - 600.0, next() * 4.0, next() * 1200.0 - 600.0);
                let area = Aabb::new(at, at + Vec3::new(next() * 20.0, 3.0, next() * 20.0));
                let mut found = Vec::new();
                assert!(cells.near(&area, &mut found));
                found.sort_unstable();
                found.dedup();
                let mut want: Vec<u32> = all.iter().filter(|(_, b)| boxes_meet(b, &area)).map(|(s, _)| *s).collect();
                want.sort_unstable();
                assert_eq!(found, want, "step {step}");
            }
        }
        let huge = Aabb::new(Vec3::splat(-500.0), Vec3::splat(500.0));
        assert!(!cells.near(&huge, &mut Vec::new()), "a wide question tests everything instead");
        let past = Aabb::new(Vec3::splat(-1.0), Vec3::new(4e19, 1.0, 1.0));
        assert!(!cells.near(&past, &mut Vec::new()), "so does one past the i64 cells");
    }
}
