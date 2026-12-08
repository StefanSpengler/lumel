//! The inside test for a triangle's edges ([`EdgeFn`]) and, from it, the
//! exact run of columns of one row that lies inside a triangle ([`row_span`]).

use super::ScreenVertex;

/// The inside test for one edge of a triangle. Both triangles that share the
/// edge store the same start point and direction (whichever endpoint sorts
/// first by y, then x), so they compute the same raw value for every pixel;
/// only `forward` differs, which also decides who owns pixels exactly on it.
#[derive(Clone, Copy, Debug)]
pub struct EdgeFn {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) dx: f32,
    pub(super) dy: f32,
    /// True if the triangle walks the edge from the stored start point.
    pub(super) forward: bool,
}

impl EdgeFn {
    /// The edge `from -> to` of a triangle whose inside is on its left (positive `raster::edge`).
    pub fn new(from: &ScreenVertex, to: &ScreenVertex) -> Self {
        let forward = (from.y, from.x) < (to.y, to.x);
        let (p, q) = if forward { (from, to) } else { (to, from) };
        Self { x: p.x, y: p.y, dx: q.x - p.x, dy: q.y - p.y, forward }
    }

    /// The part of the edge value that only depends on the row (`py` = pixel centre).
    #[inline]
    pub(super) fn row_part(&self, py: f32) -> f32 {
        self.dx * (py - self.y)
    }

    /// The raw edge value at column centre `px` of the row whose [`EdgeFn::row_part`] is `row`.
    /// Same operations in the same order as the full formula, so the same bits.
    #[inline]
    pub(super) fn raw(&self, row: f32, px: f32) -> f32 {
        row - self.dy * (px - self.x)
    }

    /// True if a pixel with this raw value is on this triangle's side of the edge.
    #[inline]
    pub(super) fn inside(&self, raw: f32) -> bool {
        if self.forward {
            raw >= 0.0
        } else {
            raw < 0.0
        }
    }

    /// The edge value of a pixel on this triangle's side (never negative).
    #[inline]
    pub(super) fn weight(&self, raw: f32) -> f32 {
        if self.forward {
            raw
        } else {
            -raw
        }
    }
}

/// Triangles at most this many pixels wide skip [`row_span`].
pub(super) const NARROW: usize = 8;

/// The columns of one row inside all three `edges` of a triangle whose box
/// spans columns `x0..x1`, as `start..end` (empty if none), given each
/// edge's [`EdgeFn::row_part`] for that row.
///
/// Exact, not an estimate: along a row the raw edge value can only fall as
/// x grows (`dy` is never negative, and rounding never reverses the order of
/// a subtraction or multiplication), so each edge's inside part of the row is
/// one run that starts at the bbox's left side or ends at its right side.
/// Each run's end is guessed from the edge's line and then corrected by
/// stepping with the exact per-pixel test, which usually takes one or two steps.
#[inline]
pub(super) fn row_span((x0, x1): (usize, usize), edges: &[EdgeFn; 3], rows: &[f32; 3], py: f32) -> (usize, usize) {
    let (mut start, mut end) = (x0, x1);
    for (e, &row) in edges.iter().zip(rows) {
        let inside = |px: usize| e.inside(e.raw(row, px as f32 + 0.5));
        if e.dy == 0.0 {
            // A horizontal edge: the same answer for the whole row.
            if !inside(start) {
                return (start, start);
            }
            continue;
        }
        // Where the edge crosses this row, as a column index.
        let guess = (e.x + e.dx * (py - e.y) / e.dy - 0.5) as usize;
        if e.forward {
            end = first(start, end, guess, |px| !inside(px));
        } else {
            start = first(start, end, guess, inside);
        }
        if start >= end {
            return (start, start);
        }
    }
    (start, end)
}

/// The first column in `start..end` where `test` holds, or `end` if none,
/// for a `test` that never goes from true back to false as columns grow.
/// Starts looking at `guess`.
#[inline]
fn first(start: usize, end: usize, guess: usize, test: impl Fn(usize) -> bool) -> usize {
    let mut px = guess.clamp(start, end);
    while px > start && test(px - 1) {
        px -= 1;
    }
    while px < end && !test(px) {
        px += 1;
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_finds_the_switch_from_any_guess() {
        for guess in [0, 2, 3, 4, 9, 10, 500] {
            assert_eq!(first(0, 10, guess, |px| px >= 3), 3, "guess {guess}");
            assert_eq!(first(0, 10, guess, |_| false), 10, "never true");
            assert_eq!(first(0, 10, guess, |_| true), 0, "always true");
            assert_eq!(first(5, 10, guess, |px| px >= 3), 5, "true before the range");
        }
    }
}
