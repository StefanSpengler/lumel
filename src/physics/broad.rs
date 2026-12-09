//! Which bodies might touch. A pair counts if the boxes meet and at least
//! one body is awake (two sleeping bodies stay as they were). Pairs come
//! out as (lower index, higher), sorted: the same list however they are found.
//!
//! Many boxes: a grid with cells as wide as the widest box. Each box goes in
//! the cell of its lowest corner, so two boxes that meet are in the same or
//! neighbouring cells; each cell's boxes are tested with each other and
//! with the boxes of the 13 neighbours ahead of it, so each two are tested
//! once. A box over twice as wide as the middle box is tested against every
//! box. Few boxes, or any not finite: sort and sweep. The boxes are
//! sorted along the axis their centres spread most on (ties by index), then
//! swept; each box is tested against the boxes still open along that axis.

use crate::collision::boxes_meet;
use crate::math::{Aabb, Vec3};

/// Fewer boxes than this: sort and sweep.
const GRID_FROM: usize = 64;
/// Bits of each cell coordinate in a cell's key (wrapping: a shared key
/// only means more boxes tested).
const BITS: u32 = 21;
const MASK: u64 = (1 << BITS) - 1;

/// The neighbours ahead of a cell: the 13 of the 26 after it in (x, y, z) order.
const AHEAD: [[i64; 3]; 13] = [
    [0, 0, 1],
    [0, 1, -1],
    [0, 1, 0],
    [0, 1, 1],
    [1, -1, -1],
    [1, -1, 0],
    [1, -1, 1],
    [1, 0, -1],
    [1, 0, 0],
    [1, 0, 1],
    [1, 1, -1],
    [1, 1, 0],
    [1, 1, 1],
];

/// Lists kept between steps.
#[derive(Default)]
pub struct Scratch {
    order: Vec<u32>,
    open: Vec<u32>,
    sizes: Vec<f32>,
    /// (cell key, box): each grid box in the cell of its lowest corner.
    cells: Vec<(u64, u32)>,
    /// Each cell's run of `cells`: (key, start, end).
    runs: Vec<(u64, u32, u32)>,
    /// Open addressing over `runs`: run + 1, 0 empty.
    table: Vec<u32>,
    /// Boxes too big for the grid.
    big: Vec<u32>,
    packed: Vec<u64>,
}

fn widest(b: &Aabb) -> f32 {
    let d = b.max - b.min;
    d.x.max(d.y).max(d.z)
}

fn key(c: [i64; 3]) -> u64 {
    (c[0] as u64 & MASK) << (2 * BITS) | (c[1] as u64 & MASK) << BITS | (c[2] as u64 & MASK)
}

/// The key of the cell `d` on from the cell keyed `k` (wrapping like `key`).
fn moved(k: u64, d: [i64; 3]) -> u64 {
    let part = |shift: u32, d: i64| ((k >> shift) & MASK).wrapping_add(d as u64) & MASK;
    part(2 * BITS, d[0]) << (2 * BITS) | part(BITS, d[1]) << BITS | part(0, d[2])
}

/// The pairs among `boxes` (each a body's box and whether it is awake).
pub fn pairs(boxes: &[(Aabb, bool)], s: &mut Scratch, out: &mut Vec<(u32, u32)>) {
    out.clear();
    if boxes.len() < 2 {
        return;
    }
    let finite = |b: &Aabb| [b.min, b.max].iter().all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
    if boxes.len() < GRID_FROM || !boxes.iter().all(|(b, _)| finite(b)) {
        sweep(boxes, &mut s.order, &mut s.open, out);
    } else {
        grid(boxes, s, out);
    }
    // Sorted as one number each (the same order, faster).
    s.packed.clear();
    s.packed.extend(out.iter().map(|&(i, j)| (i as u64) << 32 | j as u64));
    s.packed.sort_unstable();
    out.clear();
    out.extend(s.packed.iter().map(|&p| ((p >> 32) as u32, p as u32)));
}

fn grid(boxes: &[(Aabb, bool)], s: &mut Scratch, out: &mut Vec<(u32, u32)>) {
    // Boxes over twice the middle box's widest side are big; cells are as
    // wide as the widest of the rest.
    s.sizes.clear();
    s.sizes.extend(boxes.iter().map(|(b, _)| widest(b)));
    let middle = s.sizes.len() / 2;
    let limit = 2.0 * *s.sizes.select_nth_unstable_by(middle, f32::total_cmp).1;
    let cell = boxes.iter().map(|(b, _)| widest(b)).filter(|&w| w <= limit).fold(1e-3, f32::max);
    let at = |v: Vec3| [(v.x / cell).floor() as i64, (v.y / cell).floor() as i64, (v.z / cell).floor() as i64];
    s.cells.clear();
    s.big.clear();
    for (i, (b, _)) in boxes.iter().enumerate() {
        let (lo, hi) = (at(b.min), at(b.max));
        // Its far corner at most one cell on (rounding could make it two).
        if widest(b) > limit || (0..3).any(|k| hi[k].saturating_sub(lo[k]) > 1) {
            s.big.push(i as u32);
        } else {
            s.cells.push((key(lo), i as u32));
        }
    }
    // Many big boxes (sizes far apart): the sweep does better.
    if s.big.len() > GRID_FROM {
        return sweep(boxes, &mut s.order, &mut s.open, out);
    }
    s.cells.sort_unstable();
    // The runs of one cell, and a table finding a run by its cell's key.
    s.runs.clear();
    let mut start = 0;
    while start < s.cells.len() {
        let k = s.cells[start].0;
        let end = start + s.cells[start..].iter().position(|c| c.0 != k).unwrap_or(s.cells.len() - start);
        s.runs.push((k, start as u32, end as u32));
        start = end;
    }
    let bits = (2 * s.runs.len()).next_power_of_two().trailing_zeros().max(1);
    let slot = |k: u64| (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - bits)) as usize;
    s.table.clear();
    s.table.resize(1 << bits, 0);
    for (r, &(k, _, _)) in s.runs.iter().enumerate() {
        let mut t = slot(k);
        while s.table[t] != 0 {
            t = (t + 1) & ((1 << bits) - 1);
        }
        s.table[t] = r as u32 + 1;
    }
    let find = |k: u64| {
        let mut t = slot(k);
        loop {
            match s.table[t] {
                0 => return None,
                r if s.runs[r as usize - 1].0 == k => return Some(s.runs[r as usize - 1]),
                _ => t = (t + 1) & ((1 << bits) - 1),
            }
        }
    };
    // A box's corner cell and a box it meets differ by at most one cell
    // along each axis: each cell meets itself and the half of its
    // neighbours ahead of it, so each two boxes are tested once.
    let test = |i: u32, j: u32, out: &mut Vec<(u32, u32)>| {
        let ((bi, awake_i), (bj, awake_j)) = (&boxes[i as usize], &boxes[j as usize]);
        if (*awake_i || *awake_j) && boxes_meet(bi, bj) {
            out.push((i.min(j), i.max(j)));
        }
    };
    for &(k, a0, a1) in &s.runs {
        let here = &s.cells[a0 as usize..a1 as usize];
        for (n, &(_, i)) in here.iter().enumerate() {
            for &(_, j) in &here[n + 1..] {
                test(i, j, out);
            }
        }
        for d in AHEAD {
            let Some((_, b0, b1)) = find(moved(k, d)) else { continue };
            for &(_, i) in here {
                for &(_, j) in &s.cells[b0 as usize..b1 as usize] {
                    test(i, j, out);
                }
            }
        }
    }
    // Big boxes against every box (against other big ones once; `big` is ascending).
    for &i in &s.big {
        let (bi, awake_i) = &boxes[i as usize];
        let others =
            boxes.iter().enumerate().filter(|&(j, _)| j as u32 > i || s.big.binary_search(&(j as u32)).is_err());
        for (j, (bj, awake_j)) in others {
            if (*awake_i || *awake_j) && boxes_meet(bi, bj) {
                out.push((i.min(j as u32), i.max(j as u32)));
            }
        }
    }
}

fn sweep(boxes: &[(Aabb, bool)], order: &mut Vec<u32>, open: &mut Vec<u32>, out: &mut Vec<(u32, u32)>) {
    let axis = widest_axis(boxes);
    let low = |i: u32| {
        let b = &boxes[i as usize].0;
        [b.min.x, b.min.y, b.min.z][axis]
    };
    let high = |i: u32| {
        let b = &boxes[i as usize].0;
        [b.max.x, b.max.y, b.max.z][axis]
    };
    order.clear();
    order.extend(0..boxes.len() as u32);
    order.sort_unstable_by(|&a, &b| low(a).total_cmp(&low(b)).then(a.cmp(&b)));
    open.clear();
    for &i in order.iter() {
        let start = low(i);
        open.retain(|&j| high(j) >= start);
        let (bi, awake_i) = &boxes[i as usize];
        for &j in open.iter() {
            let (bj, awake_j) = &boxes[j as usize];
            if (*awake_i || *awake_j) && boxes_meet(bi, bj) {
                out.push((i.min(j), i.max(j)));
            }
        }
        open.push(i);
    }
}

/// The axis (0 x, 1 y, 2 z) along which the boxes' centres spread most.
fn widest_axis(boxes: &[(Aabb, bool)]) -> usize {
    let (mut lo, mut hi) = (boxes[0].0.center(), boxes[0].0.center());
    for (b, _) in boxes {
        let c = b.center();
        (lo, hi) = (lo.min(c), hi.max(c));
    }
    let s = hi - lo;
    if s.x >= s.y && s.x >= s.z {
        0
    } else if s.z >= s.y {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every meeting pair with one awake, one by one.
    fn every(boxes: &[(Aabb, bool)]) -> Vec<(u32, u32)> {
        let mut want = Vec::new();
        for i in 0..boxes.len() as u32 {
            for j in i + 1..boxes.len() as u32 {
                let (a, b) = (&boxes[i as usize], &boxes[j as usize]);
                if (a.1 || b.1) && boxes_meet(&a.0, &b.0) {
                    want.push((i, j));
                }
            }
        }
        want
    }

    #[test]
    fn finds_exactly_the_meeting_pairs_with_one_awake() {
        // A row of unit boxes 0.9 apart (each meets its neighbours), every third asleep.
        let boxes: Vec<(Aabb, bool)> = (0..30)
            .map(|i| {
                let c = Vec3::new(i as f32 * 0.9, (i % 4) as f32 * 0.1, 0.0);
                (Aabb::new(c - Vec3::splat(0.5), c + Vec3::splat(0.5)), i % 3 != 0)
            })
            .collect();
        let mut got = Vec::new();
        pairs(&boxes, &mut Scratch::default(), &mut got);
        assert_eq!(got, every(&boxes));
        assert!(!got.is_empty());
    }

    #[test]
    fn the_grid_finds_the_same_pairs_as_testing_every_two() {
        // Boxes of many sizes, some touching exactly on cell lines, a few
        // huge, some far apart (keys wrap), some asleep; then the same with
        // one not finite (sort and sweep).
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut boxes = Vec::new();
        for i in 0..900 {
            let quarter = |v: f32| (v * 4.0).round() / 4.0;
            let c = Vec3::new(quarter(next() * 30.0), quarter(next() * 6.0), quarter(next() * 30.0));
            let size = match i % 50 {
                0 => 40.0,
                1..=2 => 3.0,
                _ => 0.25 + next() * 0.75,
            };
            let far = if i % 97 == 0 { Vec3::splat(1e6) } else { Vec3::ZERO };
            let half = Vec3::splat(size / 2.0);
            boxes.push((Aabb::new(c - half + far, c + half + far), i % 4 != 0));
        }
        // Exactly touching (both sides at 0.5 = a cell line for some sizes).
        boxes.push((Aabb::new(Vec3::ZERO, Vec3::splat(0.5)), true));
        boxes.push((Aabb::new(Vec3::splat(0.5), Vec3::splat(1.0)), false));
        let mut got = Vec::new();
        let mut s = Scratch::default();
        pairs(&boxes, &mut s, &mut got);
        let want = every(&boxes);
        // Big boxes went against all, and not so many that it swept instead.
        assert!((1..=GRID_FROM).contains(&s.big.len()), "{} big", s.big.len());
        assert!(want.len() > 2000, "{} pairs", want.len());
        assert_eq!(got, want);
        boxes[3].0.max.x = f32::NAN;
        pairs(&boxes, &mut s, &mut got);
        let mut swept = Vec::new();
        sweep(&boxes, &mut Vec::new(), &mut Vec::new(), &mut swept);
        swept.sort_unstable();
        assert_eq!(got, swept);
    }
}
