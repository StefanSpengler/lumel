//! One of the two broadphases: a flat grid over the ground (x and z)
//! holding the boxes of solid objects that never move, built once per
//! level. A query visits only the cells its box covers. Objects that cover
//! very many cells (a floor) are kept in one list that every query checks,
//! so they don't fill every cell.

use super::{boxes_meet, Broadphase};
use crate::math::Aabb;

/// Smallest cell side, in metres.
const MIN_CELL: f32 = 4.0;
/// Most cells along x or z; a bigger world gets bigger cells.
const MAX_CELLS: usize = 256;
/// An object covering more cells than this goes in the list every query checks.
const BIG: usize = 256;

pub struct Grid {
    /// Every box, by the index it was given.
    boxes: Vec<(u32, Aabb)>,
    origin: (f32, f32),
    cell: f32,
    size: (usize, usize),
    /// Cell `c` holds `items[starts[c]..starts[c + 1]]` (positions in `boxes`).
    starts: Vec<u32>,
    items: Vec<u32>,
    /// Positions in `boxes` of the objects every query checks.
    big: Vec<u32>,
}

impl Grid {
    /// A grid over `boxes`: each an object's index and its box. Indices should be unique.
    pub fn new(boxes: Vec<(u32, Aabb)>) -> Grid {
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for (_, b) in &boxes {
            lo = (lo.0.min(b.min.x), lo.1.min(b.min.z));
            hi = (hi.0.max(b.max.x), hi.1.max(b.max.z));
        }
        if boxes.is_empty() {
            (lo, hi) = ((0.0, 0.0), (0.0, 0.0));
        }
        let extent = (hi.0 - lo.0).max(hi.1 - lo.1);
        let cell = MIN_CELL.max(extent / MAX_CELLS as f32);
        let count = |span: f32| ((span / cell) as usize + 1).min(MAX_CELLS);
        let size = (count(hi.0 - lo.0), count(hi.1 - lo.1));
        let mut grid = Grid { boxes, origin: lo, cell, size, starts: Vec::new(), items: Vec::new(), big: Vec::new() };
        // Count, then fill: one flat list, cells in order, positions ascending in each.
        let mut counts = vec![0u32; size.0 * size.1 + 1];
        let mut covering = Vec::new();
        for (pos, (_, b)) in grid.boxes.iter().enumerate() {
            let (x0, x1, z0, z1) = grid.range(b);
            if (x1 - x0 + 1) * (z1 - z0 + 1) > BIG {
                grid.big.push(pos as u32);
                continue;
            }
            for z in z0..=z1 {
                for x in x0..=x1 {
                    counts[z * size.0 + x] += 1;
                    covering.push((z * size.0 + x, pos as u32));
                }
            }
        }
        let mut starts = vec![0u32; counts.len()];
        let mut total = 0;
        for (c, n) in counts.iter().enumerate() {
            starts[c] = total;
            total += n;
        }
        let mut next = starts.clone();
        let mut items = vec![0u32; total as usize];
        for (c, pos) in covering {
            items[next[c] as usize] = pos;
            next[c] += 1;
        }
        (grid.starts, grid.items) = (starts, items);
        grid
    }

    /// The cells a box covers: x from..to, z from..to (clamped to the grid).
    fn range(&self, b: &Aabb) -> (usize, usize, usize, usize) {
        let cell = |v: f32, origin: f32, n: usize| (((v - origin) / self.cell).floor().max(0.0) as usize).min(n - 1);
        (
            cell(b.min.x, self.origin.0, self.size.0),
            cell(b.max.x, self.origin.0, self.size.0),
            cell(b.min.z, self.origin.1, self.size.1),
            cell(b.max.z, self.origin.1, self.size.1),
        )
    }
}

impl Broadphase for Grid {
    fn build(boxes: Vec<(u32, Aabb)>) -> Grid {
        Grid::new(boxes)
    }

    fn query(&self, area: &Aabb, out: &mut Vec<u32>) {
        out.clear();
        if self.boxes.is_empty() {
            return;
        }
        // Positions in `boxes` first (an object in several cells shows up once per cell).
        let (x0, x1, z0, z1) = self.range(area);
        for z in z0..=z1 {
            for x in x0..=x1 {
                let c = z * self.size.0 + x;
                out.extend_from_slice(&self.items[self.starts[c] as usize..self.starts[c + 1] as usize]);
            }
        }
        out.extend_from_slice(&self.big);
        out.sort_unstable();
        out.dedup();
        out.retain(|&pos| boxes_meet(&self.boxes[pos as usize].1, area));
        for pos in out.iter_mut() {
            *pos = self.boxes[*pos as usize].0;
        }
        out.sort_unstable();
    }
}
