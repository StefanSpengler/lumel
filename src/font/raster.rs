//! Turning a glyph outline into pixel coverage: the exact area of each pixel
//! inside the outline, at an exact pixel size, with no hinting.
//!
//! How: every quadratic segment is cut where it crosses a pixel row or column,
//! so each piece lies in one pixel. A piece adds the signed area between
//! itself and the pixel's right edge to its pixel, and the rest of its height
//! to the pixel after it (the integral of a quadratic is exact, so curves are
//! not flattened into lines). A running sum along each row then gives every
//! pixel's covered area; its size, capped at 1, is the coverage (non-zero
//! winding: overlapping contours of the same direction stay fully covered).
//! Only `+ - * /`, `sqrt` and `floor` on f64 are used, which give the same
//! bits on every PC, so the same glyph gives the same coverage everywhere.

use super::glyf::Outline;

/// A glyph's coverage: `width` x `height` bytes (0 = empty, 255 = fully
/// covered), rows from the top. Its top-left pixel sits `left`, `top` pixels
/// from the pen on the baseline (y down, so `top` is negative above it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub left: i32,
    pub top: i32,
    pub coverage: Vec<u8>,
}

/// The largest glyph bitmap side, in pixels; bigger glyphs come back empty.
pub const MAX_SIDE: usize = 4096;

/// Draws `outline` (font units, y up) with an em of `px` pixels in a font of
/// `units_per_em`, with the pen at a whole pixel corner. (A unit is
/// `units * px / units_per_em` pixels, multiplied first so whole units at
/// whole sizes land exactly.)
pub fn rasterize(outline: &Outline, px: f32, units_per_em: u16) -> Bitmap {
    let (px, em) = (px as f64, units_per_em as f64);
    let to_px = |p: (f32, f32)| (p.0 as f64 * px / em, -(p.1 as f64) * px / em);
    let Some((x0, y0, x1, y1)) = outline.bounds() else { return Bitmap::default() };
    let (a, b) = (to_px((x0, y1)), to_px((x1, y0)));
    let (left, top) = (a.0.floor(), a.1.floor());
    let (w, h) = (b.0.ceil() - left, b.1.ceil() - top);
    // A glyph bigger than MAX_SIDE pixels either way draws nothing (and asks for no memory).
    if !(w <= MAX_SIDE as f64 && h <= MAX_SIDE as f64) {
        return Bitmap::default();
    }
    let (width, height) = (w as usize, h as usize);
    if width == 0 || height == 0 {
        return Bitmap { left: left as i32, top: top as i32, ..Bitmap::default() };
    }
    let stride = width + 2;
    let mut acc = vec![0.0f64; stride * height];
    for seg in outline.segments() {
        let p = seg.map(|q| {
            let (x, y) = to_px(q);
            (x - left, y - top)
        });
        add_curve(&mut acc, stride, width, height, p);
    }
    let mut coverage = vec![0u8; width * height];
    for y in 0..height {
        let mut sum = 0.0;
        for x in 0..width {
            sum += acc[y * stride + x];
            let c = sum.abs().min(1.0);
            coverage[y * width + x] = (c * 255.0 + 0.5).floor() as u8;
        }
    }
    Bitmap { width, height, left: left as i32, top: top as i32, coverage }
}

type P = (f64, f64);

/// The coverage (0..=255 a pixel, rows from the top) of closed polygons in
/// pixels on a `width` x `height` bitmap, by the same exact-area rule as
/// glyphs (non-zero winding). Polygons may reach outside the bitmap: each
/// edge is cut at the top and bottom, and what lies left of it is pushed
/// onto its left edge, which leaves every pixel inside as it would be.
pub fn fill_polygons(polygons: &[Vec<P>], width: usize, height: usize) -> Vec<u8> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Vec::new();
    }
    let stride = width + 2;
    let mut acc = vec![0.0f64; stride * height];
    let (h, w) = (height as f64, width as f64);
    for poly in polygons {
        for (i, &a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            // Cut to 0 <= y <= h.
            let (mut a, mut b) = (a, b);
            if (a.1 < 0.0 && b.1 < 0.0) || (a.1 > h && b.1 > h) || a.1 == b.1 {
                continue;
            }
            let cut = |p: P, q: P, y: f64| (p.0 + (q.0 - p.0) * (y - p.1) / (q.1 - p.1), y);
            for edge in [0.0, h] {
                if (a.1 - edge) * (b.1 - edge) < 0.0 {
                    let m = cut(a, b, edge);
                    if (a.1 < edge) == (edge == 0.0) {
                        a = m;
                    } else {
                        b = m;
                    }
                }
            }
            // Cut at x = 0 and x = w; parts outside run down that edge instead.
            let mut pieces = vec![(a, b)];
            for edge in [0.0, w] {
                let mut next = Vec::new();
                for (p, q) in pieces {
                    if (p.0 - edge) * (q.0 - edge) < 0.0 {
                        let m = (edge, p.1 + (q.1 - p.1) * (edge - p.0) / (q.0 - p.0));
                        next.extend([(p, m), (m, q)]);
                    } else {
                        next.push((p, q));
                    }
                }
                pieces = next;
            }
            for (p, q) in pieces {
                let (p, q) = ((p.0.clamp(0.0, w), p.1), (q.0.clamp(0.0, w), q.1));
                let mid = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
                add_curve(&mut acc, stride, width, height, [p, mid, q]);
            }
        }
    }
    let mut coverage = vec![0u8; width * height];
    for y in 0..height {
        let mut sum = 0.0;
        for x in 0..width {
            sum += acc[y * stride + x];
            coverage[y * width + x] = (sum.abs().min(1.0) * 255.0 + 0.5).floor() as u8;
        }
    }
    coverage
}

/// Adds one quadratic curve (pixels, inside the bitmap) to the area buffer.
fn add_curve(acc: &mut [f64], stride: usize, width: usize, height: usize, p: [P; 3]) {
    let mut ts = vec![0.0, 1.0];
    crossings(p[0].0, p[1].0, p[2].0, &mut ts);
    crossings(p[0].1, p[1].1, p[2].1, &mut ts);
    ts.sort_by(f64::total_cmp);
    for w in ts.windows(2) {
        let (ta, tb) = (w[0], w[1]);
        if tb - ta <= 1e-12 {
            continue;
        }
        let q = piece(p, ta, tb);
        let dy = q[2].1 - q[0].1;
        if dy == 0.0 {
            continue;
        }
        let mid = at(q, 0.5);
        let ix = (mid.0.floor().max(0.0) as usize).min(width);
        let iy = (mid.1.floor().max(0.0) as usize).min(height - 1);
        let fx = ix as f64;
        let (x0, x1, x2) = (q[0].0 - fx, q[1].0 - fx, q[2].0 - fx);
        let (y0, y1, y2) = (q[0].1, q[1].1, q[2].1);
        // Integral of (x - cell left) dy along the piece, exact for a quadratic.
        let inside =
            2.0 * ((y1 - y0) * (x0 / 4.0 + x1 / 6.0 + x2 / 12.0) + (y2 - y1) * (x0 / 12.0 + x1 / 6.0 + x2 / 4.0));
        acc[iy * stride + ix] += dy - inside;
        acc[iy * stride + ix + 1] += inside;
    }
}

/// Adds the curve parameters in (0, 1) where one coordinate (control values
/// `a`, `b`, `c`) crosses a whole number.
fn crossings(a: f64, b: f64, c: f64, ts: &mut Vec<f64>) {
    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
    // t^2 * qa + t * qb + a
    let (qa, qb) = (a - 2.0 * b + c, 2.0 * (b - a));
    let mut k = lo.floor() + 1.0;
    while k < hi {
        let d = a - k;
        if qa == 0.0 {
            if qb != 0.0 {
                ts.push(-d / qb);
            }
        } else {
            let disc = qb * qb - 4.0 * qa * d;
            if disc >= 0.0 {
                let r = disc.sqrt();
                let q = -0.5 * (qb + if qb < 0.0 { -r } else { r });
                ts.push(q / qa);
                if q != 0.0 {
                    ts.push(d / q);
                }
            }
        }
        k += 1.0;
    }
    ts.retain(|t| (0.0..=1.0).contains(t));
}

fn at(p: [P; 3], t: f64) -> P {
    let u = 1.0 - t;
    let (a, b, c) = (u * u, 2.0 * t * u, t * t);
    (a * p[0].0 + b * p[1].0 + c * p[2].0, a * p[0].1 + b * p[1].1 + c * p[2].1)
}

/// The part of curve `p` from `ta` to `tb`, as its own quadratic.
fn piece(p: [P; 3], ta: f64, tb: f64) -> [P; 3] {
    // The middle control point is the curve's blossom at (ta, tb).
    let (ua, ub) = (1.0 - ta, 1.0 - tb);
    let (w0, w1, w2) = (ua * ub, ua * tb + ta * ub, ta * tb);
    let ctrl = (w0 * p[0].0 + w1 * p[1].0 + w2 * p[2].0, w0 * p[0].1 + w1 * p[1].1 + w2 * p[2].1);
    [at(p, ta), ctrl, at(p, tb)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One contour of on-curve points (and off-curve where `false`).
    fn shape(points: &[(f32, f32, bool)]) -> Outline {
        Outline { points: points.to_vec(), ends: vec![points.len()] }
    }

    fn total(b: &Bitmap) -> f64 {
        b.coverage.iter().map(|&c| c as f64 / 255.0).sum()
    }

    #[test]
    fn a_square_on_pixel_edges_is_fully_covered_inside_only() {
        // 4x4 units at scale 1, clockwise like TrueType outer contours.
        let b = rasterize(&shape(&[(0.0, 0.0, true), (0.0, 4.0, true), (4.0, 4.0, true), (4.0, 0.0, true)]), 1.0, 1);
        assert_eq!((b.width, b.height, b.left, b.top), (4, 4, 0, -4));
        assert!(b.coverage.iter().all(|&c| c == 255), "{:?}", b.coverage);
        // Either direction draws the same.
        let ccw = rasterize(&shape(&[(0.0, 0.0, true), (4.0, 0.0, true), (4.0, 4.0, true), (0.0, 4.0, true)]), 1.0, 1);
        assert_eq!(ccw, b);
    }

    #[test]
    fn a_square_half_a_pixel_off_has_half_covered_edges() {
        let b = rasterize(&shape(&[(0.5, 0.5, true), (0.5, 2.5, true), (2.5, 2.5, true), (2.5, 0.5, true)]), 1.0, 1);
        assert_eq!((b.width, b.height), (3, 3));
        #[rustfmt::skip]
        assert_eq!(b.coverage, [
            64, 128, 64,
            128, 255, 128,
            64, 128, 64,
        ]);
    }

    #[test]
    fn a_triangle_covers_its_area() {
        // Area 0.5 * 7 * 5 = 17.5 pixels at scale 1; at scale 2.5 times 6.25.
        let tri = shape(&[(0.3, 0.2, true), (3.1, 5.2, true), (7.3, 0.2, true)]);
        for (scale, area) in [(1.0, 17.5), (2.5, 17.5 * 6.25)] {
            let got = total(&rasterize(&tri, scale, 1));
            assert!((got - area).abs() < 0.02 * scale as f64, "scale {scale}: {got} vs {area}");
        }
    }

    #[test]
    fn a_curve_covers_the_exact_area_under_it() {
        // A parabola arch from (0,0) over control (5,8) to (10,0), closed by
        // the baseline: area = 2/3 of the triangle's 40 = 26.667.
        let arch = shape(&[(0.0, 0.0, true), (5.0, 8.0, false), (10.0, 0.0, true)]);
        let got = total(&rasterize(&arch, 1.0, 1));
        // (Its two control lines would cover the whole triangle, 40.)
        assert!((got - 80.0 / 3.0).abs() < 0.02, "{got}");
        // Pixel by pixel: the column at x = 4..5 is covered up to the curve's
        // height there (the curve's area over that column), within rounding.
        let b = rasterize(&arch, 1.0, 1);
        let column: f64 = (0..b.height).map(|y| b.coverage[y * b.width + 4] as f64 / 255.0).sum();
        // x = 10t, y = 16t(1 - t), so y = 0.16 x (10 - x); from 4 to 5 that is
        // 0.16 * [5x^2 - x^3/3] = 0.16 * (83.333 - 58.667) = 3.9467.
        assert!((column - 3.9467).abs() < 0.01, "{column}");
        assert!(rasterize(&arch, 1.0, 1) == b, "same input, same bits");
    }

    #[test]
    fn a_hole_stays_empty_and_overlaps_stay_full() {
        // Outer clockwise, inner counter-clockwise: a ring with a 2x2 hole.
        let ring = Outline {
            points: vec![
                (0.0, 0.0, true),
                (0.0, 4.0, true),
                (4.0, 4.0, true),
                (4.0, 0.0, true),
                (1.0, 1.0, true),
                (3.0, 1.0, true),
                (3.0, 3.0, true),
                (1.0, 3.0, true),
            ],
            ends: vec![4, 8],
        };
        let b = rasterize(&ring, 1.0, 1);
        assert_eq!(b.coverage.iter().filter(|&&c| c == 0).count(), 4);
        // Two overlapping squares wound the same way: the overlap is not 2x.
        let two = Outline {
            points: vec![
                (0.0, 0.0, true),
                (0.0, 2.0, true),
                (2.0, 2.0, true),
                (2.0, 0.0, true),
                (1.0, 0.0, true),
                (1.0, 2.0, true),
                (3.0, 2.0, true),
                (3.0, 0.0, true),
            ],
            ends: vec![4, 8],
        };
        assert!(rasterize(&two, 1.0, 1).coverage.iter().all(|&c| c == 255));
    }

    #[test]
    fn an_empty_outline_is_an_empty_bitmap() {
        assert_eq!(rasterize(&Outline::default(), 3.0, 1).coverage.len(), 0);
    }

    #[test]
    fn a_glyph_too_big_draws_nothing_instead_of_asking_for_gigabytes() {
        let big = shape(&[(-32768.0, -32768.0, true), (-32768.0, 32767.0, true), (32767.0, 0.0, true)]);
        let b = rasterize(&big, 4096.0, 16);
        assert_eq!((b.width, b.height, b.coverage.len()), (0, 0, 0));
        let just = shape(&[(0.0, 0.0, true), (0.0, 4096.0, true), (4096.0, 0.0, true)]);
        assert_eq!(rasterize(&just, 1.0, 1).width, MAX_SIDE);
    }
}
