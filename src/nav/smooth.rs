//! Straightening a route of cells: a walker may go straight from one point
//! to a later one when the line between them crosses only cells that
//! connect one to the next (floors within `climb`), none on a slot `avoid` names
//! and none dearer than the dearest cell of the stretch it replaces. The
//! line visits every column it passes through; where it passes exactly
//! through a corner both columns beside the corner must connect, so a
//! straightened route never cuts a corner the cells don't allow. Exact
//! whole-number steps decide which column comes next, no rounding.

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

    /// The points of a cell path with every point dropped that a straight
    /// line can skip (see the module doc); the first and last always stay.
    pub(super) fn straighten(&self, path: &[u32], avoid: &dyn Fn(u32) -> bool) -> Vec<Vec3> {
        let Some((&first, rest)) = path.split_first() else { return Vec::new() };
        let mut points = vec![self.point(first)];
        let (mut anchor, mut most) = (first, self.cell(first).cost);
        for (i, &n) in rest.iter().enumerate() {
            let Some(&next) = rest.get(i + 1) else { break };
            let dearest = most.max(self.cell(n).cost).max(self.cell(next).cost);
            if self.sees(anchor, next, dearest, avoid) {
                most = dearest;
                continue;
            }
            points.push(self.point(n));
            (anchor, most) = (n, self.cell(n).cost.max(self.cell(next).cost));
        }
        if let Some(&last) = rest.last() {
            points.push(self.point(last));
        }
        points
    }
}
