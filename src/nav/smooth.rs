//! Straightening a route of cells: a walker may go straight from one point
//! to a later one when the line between them crosses only cells that
//! connect one to the next (floors within `climb`), none on a slot `avoid` names
//! and none dearer than the dearest cell of the stretch it replaces. The
//! line visits every column it passes through; where it passes exactly
//! through a corner both columns beside the corner must connect, so a
//! straightened route never cuts a corner the cells don't allow. Exact
//! whole-number steps decide which column comes next, no rounding.
//!
//! Straightening asks about a line from the last kept point to every later
//! cell, so a long route crosses the same columns many times. Each column of
//! the route's box is looked at once ([`Flat`]): one cell at the route's
//! first height, not avoided, and its cost; a line over only such columns
//! needs just the costs. Any other line is walked as above. The points are
//! the same either way.

use super::WalkMap;
use crate::math::Vec3;

impl WalkMap {
    /// Whether a walker on node `a` can go straight to node `b` over cells
    /// costing at most `most`, none of them named by `avoid`.
    pub(super) fn sees(&self, a: u32, b: u32, most: u8, avoid: &dyn Fn(u32) -> bool) -> bool {
        let (from, to) = (self.column_at(a), self.column_at(b));
        let (dx, dz) = (to.0 as i64 - from.0 as i64, to.1 as i64 - from.1 as i64);
        let (sx, sz) = (dx.signum() as i32, dz.signum() as i32);
        let (nx, nz) = (dx.unsigned_abs(), dz.unsigned_abs());
        let (mut ix, mut iz) = (0u64, 0u64);
        let (mut at, mut node) = (from, a);
        // Onto the cell of `col` from the current one, if it connects and is allowed.
        let onto = |col: (u32, u32), node: u32| {
            let n = self.step_to(col, self.cell(node).y)?;
            (!avoid(self.cell(n).owner) && self.cell(n).cost <= most).then_some(n)
        };
        while ix < nx || iz < nz {
            // The line crosses the next x boundary at (2ix+1)/(2nx) of the way, the next z one at (2iz+1)/(2nz).
            let x_next = if ix < nx { (2 * ix + 1) * nz } else { u64::MAX };
            let z_next = if iz < nz { (2 * iz + 1) * nx } else { u64::MAX };
            if x_next == z_next {
                // Through a corner: both columns beside it, then the diagonal one.
                let side_x = self.beside(at, (sx, 0)).and_then(|c| onto(c, node));
                let side_z = self.beside(at, (0, sz)).and_then(|c| onto(c, node));
                if side_x.is_none() || side_z.is_none() {
                    return false;
                }
                (ix, iz) = (ix + 1, iz + 1);
                at = match self.beside(at, (sx, sz)) {
                    Some(c) => c,
                    None => return false,
                };
            } else if x_next < z_next {
                ix += 1;
                at = match self.beside(at, (sx, 0)) {
                    Some(c) => c,
                    None => return false,
                };
            } else {
                iz += 1;
                at = match self.beside(at, (0, sz)) {
                    Some(c) => c,
                    None => return false,
                };
            }
            node = match onto(at, node) {
                Some(n) => n,
                None => return false,
            };
        }
        node == b
    }

    /// [`WalkMap::sees`] where every column the line crosses is flat ([`Flat`]):
    /// then each step lands on that column's one cell, so it sees if every
    /// cost is at most `most`. `None` when a column isn't flat (or `a` isn't
    /// at the flat height): only the full walk knows.
    fn sees_flat(&self, a: u32, b: u32, most: u8, flat: &mut Flat, avoid: &dyn Fn(u32) -> bool) -> Option<bool> {
        let (from, to) = (self.column_at(a), self.column_at(b));
        // A line within one column ends where it starts (the full walk says whether that is `b`).
        if self.cell(a).y != flat.y || from == to {
            return None;
        }
        let (dx, dz) = (to.0 as i64 - from.0 as i64, to.1 as i64 - from.1 as i64);
        let (sx, sz) = (dx.signum() as i32, dz.signum() as i32);
        let (nx, nz) = (dx.unsigned_abs(), dz.unsigned_abs());
        let (mut ix, mut iz) = (0u64, 0u64);
        let mut at = from;
        // The same columns, in the same order, as `sees` visits.
        let mut onto = |col: (u32, u32)| flat.cost(self, col, avoid).filter(|&c| c <= most).map(|_| ());
        while ix < nx || iz < nz {
            let x_next = if ix < nx { (2 * ix + 1) * nz } else { u64::MAX };
            let z_next = if iz < nz { (2 * iz + 1) * nx } else { u64::MAX };
            if x_next == z_next {
                onto(self.beside(at, (sx, 0))?)?;
                onto(self.beside(at, (0, sz))?)?;
                (ix, iz) = (ix + 1, iz + 1);
                at = self.beside(at, (sx, sz))?;
            } else if x_next < z_next {
                ix += 1;
                at = self.beside(at, (sx, 0))?;
            } else {
                iz += 1;
                at = self.beside(at, (0, sz))?;
            }
            onto(at)?;
        }
        // The last column's one cell is `b`'s.
        Some(true)
    }

    /// The points of a cell path with every point dropped that a straight
    /// line can skip (see the module doc); the first and last always stay.
    /// `room` is kept between calls.
    pub(super) fn straighten(&self, path: &[u32], avoid: &dyn Fn(u32) -> bool, room: &mut Vec<u8>) -> Vec<Vec3> {
        let Some((&first, rest)) = path.split_first() else { return Vec::new() };
        let mut flat = Flat::over(self, path, std::mem::take(room));
        let mut points = vec![self.point(first)];
        let (mut anchor, mut most) = (first, self.cell(first).cost);
        for (i, &n) in rest.iter().enumerate() {
            let Some(&next) = rest.get(i + 1) else { break };
            let dearest = most.max(self.cell(n).cost).max(self.cell(next).cost);
            let fast = if flat.on { self.sees_flat(anchor, next, dearest, &mut flat, avoid) } else { None };
            if fast.unwrap_or_else(|| self.sees(anchor, next, dearest, avoid)) {
                most = dearest;
                continue;
            }
            points.push(self.point(n));
            (anchor, most) = (n, self.cell(n).cost.max(self.cell(next).cost));
        }
        if let Some(&last) = rest.last() {
            points.push(self.point(last));
        }
        *room = flat.memo;
        points
    }
}

/// What straightening one path learned about the columns around it: which
/// are flat (one cell, at the path's first height, not avoided) and what
/// stepping onto each costs, looked up once per column instead of once per line.
pub(super) struct Flat {
    /// Whether the quick look is on (off when the map can't promise a level step).
    on: bool,
    /// The flat height.
    y: f32,
    /// The columns of the path's box: its lowest corner and size.
    lo: (u32, u32),
    size: (u32, u32),
    /// Per column: 0 not looked at yet, 1 not flat, else its cost + 2.
    memo: Vec<u8>,
}

/// Most columns a path's box may have for the quick look.
const MOST_COLUMNS: u64 = 1 << 20;

impl Flat {
    fn over(map: &WalkMap, path: &[u32], mut memo: Vec<u8>) -> Flat {
        let (mut lo, mut hi) = ((u32::MAX, u32::MAX), (0, 0));
        for &n in path {
            let (x, z) = map.column_at(n);
            (lo, hi) = ((lo.0.min(x), lo.1.min(z)), (hi.0.max(x), hi.1.max(z)));
        }
        let size = (hi.0 - lo.0 + 1, hi.1 - lo.1 + 1);
        // A step to the same height must always be allowed (`step_to`).
        let on = (size.0 as u64 * size.1 as u64) <= MOST_COLUMNS && map.settings.climb >= 0.0;
        memo.clear();
        if on {
            memo.resize((size.0 * size.1) as usize, 0);
        }
        Flat { on, y: map.cell(path[0]).y, lo, size, memo }
    }

    /// The cost of column `col`'s one cell when the column is flat.
    fn cost(&mut self, map: &WalkMap, col: (u32, u32), avoid: &dyn Fn(u32) -> bool) -> Option<u8> {
        let (dx, dz) = (col.0.wrapping_sub(self.lo.0), col.1.wrapping_sub(self.lo.1));
        if dx >= self.size.0 || dz >= self.size.1 {
            return None;
        }
        let k = (dz * self.size.0 + dx) as usize;
        if self.memo[k] == 0 {
            let cells = map.column(col);
            let one = (cells.len() == 1).then(|| map.cell(cells.start));
            self.memo[k] = match one {
                Some(c) if c.y == self.y && c.cost <= 253 && !avoid(c.owner) => c.cost + 2,
                _ => 1,
            };
        }
        (self.memo[k] != 1).then(|| self.memo[k] - 2)
    }
}
