//! Pixel fill: [`fill`] covers the pixels of one band that a screen triangle
//! (made by `geometry`) touches, with a depth test, and asks the shader for
//! each visible pixel's color. World position and normal are interpolated
//! with perspective correction.
//!
//! Watertight: two triangles sharing an edge test each pixel against that
//! edge with bit-identical math ([`EdgeFn`]), and a pixel exactly on the edge
//! goes to exactly one of them. So no pixel is drawn twice or left as a hole.

use super::lanes::Vec3x4;
use super::target::Band;
use crate::math::Vec3;

/// A vertex in pixel coordinates (y points down).
#[derive(Clone, Copy, Debug)]
pub struct ScreenVertex {
    pub x: f32,
    pub y: f32,
    /// Depth: 0 = near plane, 1 = far plane.
    pub z: f32,
    /// 1 / clip w, for perspective-correct interpolation.
    pub inv_w: f32,
    pub world: Vec3,
    pub normal: Vec3,
}

/// The inside test for one edge of a triangle. Both triangles that share the
/// edge store the same start point and direction (whichever endpoint sorts
/// first by y, then x), so they compute the same raw value for every pixel;
/// only `forward` differs, which also decides who owns pixels exactly on it.
#[derive(Clone, Copy, Debug)]
pub struct EdgeFn {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    /// True if the triangle walks the edge from the stored start point.
    forward: bool,
}

impl EdgeFn {
    /// The edge `from -> to` of a triangle whose inside is on its left (positive [`edge`]).
    pub fn new(from: &ScreenVertex, to: &ScreenVertex) -> Self {
        let forward = (from.y, from.x) < (to.y, to.x);
        let (p, q) = if forward { (from, to) } else { (to, from) };
        Self { x: p.x, y: p.y, dx: q.x - p.x, dy: q.y - p.y, forward }
    }

    /// The part of the edge value that only depends on the row (`py` = pixel centre).
    #[inline]
    fn row_part(&self, py: f32) -> f32 {
        self.dx * (py - self.y)
    }

    /// The raw edge value at column centre `px` of the row whose [`EdgeFn::row_part`] is `row`.
    /// Same operations in the same order as the full formula, so the same bits.
    #[inline]
    fn raw(&self, row: f32, px: f32) -> f32 {
        row - self.dy * (px - self.x)
    }

    /// True if a pixel with this raw value is on this triangle's side of the edge.
    #[inline]
    fn inside(&self, raw: f32) -> bool {
        if self.forward {
            raw >= 0.0
        } else {
            raw < 0.0
        }
    }

    /// The edge value of a pixel on this triangle's side (never negative).
    #[inline]
    fn weight(&self, raw: f32) -> f32 {
        if self.forward {
            raw
        } else {
            -raw
        }
    }
}

/// The columns of one row inside all three edges of `t`, as `start..end`
/// (empty if none), given each edge's [`EdgeFn::row_part`] for that row.
///
/// Exact, not an estimate: along a row the raw edge value can only fall as
/// x grows (`dy` is never negative, and rounding never reverses the order of
/// a subtraction or multiplication), so each edge's inside part of the row is
/// one run that starts at the bbox's left side or ends at its right side.
/// Each run's end is guessed from the edge's line and then corrected by
/// stepping with the exact per-pixel test, which usually takes one or two steps.
#[inline]
fn row_span(t: &ScreenTriangle, rows: &[f32; 3], py: f32) -> (usize, usize) {
    let (mut start, mut end) = (t.x0, t.x1);
    for (e, &row) in t.edges.iter().zip(rows) {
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

/// Triangles at most this many pixels wide skip [`row_span`].
const NARROW: usize = 8;

/// A triangle ready to fill.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTriangle {
    /// Corners ordered so the signed area (see [`edge`]) is positive.
    pub v: [ScreenVertex; 3],
    /// Edges opposite each corner: `v[1] -> v[2]`, `v[2] -> v[0]`, `v[0] -> v[1]`.
    pub edges: [EdgeFn; 3],
    pub inv_area: f32,
    /// Pixels whose centre may be inside, half-open: columns x0..x1, rows y0..y1.
    pub x0: usize,
    pub x1: usize,
    pub y0: usize,
    pub y1: usize,
    /// Index into `Scene::objects` (to look up the material).
    pub object: usize,
}

/// What the shader gets for one pixel.
pub struct Fragment {
    pub world: Vec3,
    /// Interpolated, not normalized.
    pub normal: Vec3,
}

/// Fills the part of `t` inside `band`. Pixels that pass the depth test get
/// their depth written and, if the band has color, `shade`'s result.
/// Returns the number of pixels written (0 right away if `t` misses the band).
pub fn fill(band: &mut Band, t: &ScreenTriangle, mut shade: impl FnMut(&Fragment) -> u32) -> usize {
    let rows = (band.y0, band.y1, band.width);
    match band.color.as_deref_mut() {
        Some(color) => walk(band.depth, rows, t, true, |i, f| color[i] = shade(f)),
        None => walk(band.depth, rows, t, false, |_, _| {}),
    }
}

/// Like [`fill`], but hands the shader four pixels at a time (in the order
/// [`fill`] visits them), as world positions and normals. `shade4` returns
/// the four colors. The last group of a triangle may be short: its spare
/// lanes repeat a real pixel and their colors are thrown away.
pub fn fill_quads(band: &mut Band, t: &ScreenTriangle, mut shade4: impl FnMut(Vec3x4, Vec3x4) -> [u32; 4]) -> usize {
    let rows = (band.y0, band.y1, band.width);
    let Some(color) = band.color.as_deref_mut() else {
        return walk(band.depth, rows, t, false, |_, _| {});
    };
    let (mut index, mut world, mut normal, mut queued) = ([0; 4], [Vec3::ZERO; 4], [Vec3::ZERO; 4], 0);
    let written = walk(band.depth, rows, t, true, |i, f| {
        (index[queued], world[queued], normal[queued]) = (i, f.world, f.normal);
        queued += 1;
        if queued == 4 {
            let colors = shade4(Vec3x4::new(world), Vec3x4::new(normal));
            for (&i, c) in index.iter().zip(colors) {
                color[i] = c;
            }
            queued = 0;
        }
    });
    if queued > 0 {
        for k in queued..4 {
            (world[k], normal[k]) = (world[0], normal[0]);
        }
        let colors = shade4(Vec3x4::new(world), Vec3x4::new(normal));
        for (&i, c) in index.iter().zip(colors).take(queued) {
            color[i] = c;
        }
    }
    written
}

/// The pixels of `t` in rows `rows.0..rows.1` (of an image `rows.2` wide)
/// that pass the depth test against `depth` (which holds just those rows).
/// Writes their depth and, if `frags`, calls `visit` with each one's index
/// into `depth` and its interpolated values. Returns how many passed.
#[inline(always)]
fn walk(
    depth: &mut [f32],
    rows: (usize, usize, usize),
    t: &ScreenTriangle,
    frags: bool,
    mut visit: impl FnMut(usize, &Fragment),
) -> usize {
    let (band_y0, band_y1, width) = rows;
    let (y_start, y_end) = (t.y0.max(band_y0), t.y1.min(band_y1));
    if y_start >= y_end {
        return 0;
    }
    let [a, b, c] = &t.v;
    let [e0, e1, e2] = &t.edges;
    let mut written = 0;
    for py in y_start..y_end {
        let fy = py as f32 + 0.5;
        let row = (py - band_y0) * width;
        let rows = [e0.row_part(fy), e1.row_part(fy), e2.row_part(fy)];
        // Narrow triangles just test every pixel of the box; finding the span costs more there.
        let (x_start, x_end) = if t.x1 - t.x0 > NARROW { row_span(t, &rows, fy) } else { (t.x0, t.x1) };
        for px in x_start..x_end {
            // Each edge is evaluated directly (not stepped along the row), so no error builds up.
            let fx = px as f32 + 0.5;
            let raw = [e0.raw(rows[0], fx), e1.raw(rows[1], fx), e2.raw(rows[2], fx)];
            if !(e0.inside(raw[0]) && e1.inside(raw[1]) && e2.inside(raw[2])) {
                continue;
            }
            let (w0, w1, w2) = (e0.weight(raw[0]), e1.weight(raw[1]), e2.weight(raw[2]));
            let (b0, b1, b2) = (w0 * t.inv_area, w1 * t.inv_area, w2 * t.inv_area);
            let z = b0 * a.z + b1 * b.z + b2 * c.z;
            let i = row + px;
            if !(0.0..=1.0).contains(&z) || z >= depth[i] {
                continue;
            }
            depth[i] = z;
            if frags {
                // Perspective-correct weights.
                let (q0, q1, q2) = (b0 * a.inv_w, b1 * b.inv_w, b2 * c.inv_w);
                let s = 1.0 / (q0 + q1 + q2);
                let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
                let frag = Fragment {
                    world: a.world * q0 + b.world * q1 + c.world * q2,
                    normal: a.normal * q0 + b.normal * q1 + c.normal * q2,
                };
                visit(i, &frag);
            }
            written += 1;
        }
    }
    written
}

/// Twice the signed area of triangle (a, b, p); positive when p is left of a->b
/// on screen. Positive for all three edges means p is inside.
pub fn edge(a: &ScreenVertex, b: &ScreenVertex, px: f32, py: f32) -> f32 {
    (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec4;
    use crate::render::geometry::{setup_triangle, ClipVertex, Cull};
    use crate::render::target::Framebuffer;

    /// A vertex already in clip space (w = 1 means no perspective).
    fn cv(x: f32, y: f32, z: f32) -> ClipVertex {
        ClipVertex { clip: Vec4::new(x, y, z, 1.0), world: Vec3::ZERO, normal: Vec3::UP }
    }

    fn front_triangle(z: f32) -> [ClipVertex; 3] {
        [cv(-0.8, -0.8, z), cv(0.8, -0.8, z), cv(0.0, 0.8, z)]
    }

    /// One band covering the whole framebuffer.
    fn whole(fb: &mut Framebuffer) -> Band<'_> {
        let (width, image_height) = (fb.width, fb.height);
        Band { width, image_height, y0: 0, y1: image_height, color: Some(&mut fb.color), depth: &mut fb.depth }
    }

    /// Sets up and fills one triangle into a whole framebuffer.
    fn draw(fb: &mut Framebuffer, tri: [ClipVertex; 3], color: u32) -> usize {
        let mut list = Vec::new();
        setup_triangle(&tri, (fb.width, fb.height), Cull::Back, 0, &mut list);
        let mut band = whole(fb);
        list.iter().map(|t| fill(&mut band, t, |_| color)).sum()
    }

    #[test]
    fn fills_the_centre_but_not_the_corner() {
        let mut fb = Framebuffer::new(32, 32);
        assert!(draw(&mut fb, front_triangle(0.0), 0xff0000) > 0);
        assert_eq!(fb.color[16 * 32 + 16], 0xff0000);
        assert_eq!(fb.color[0], 0);
    }

    #[test]
    fn nearer_triangle_wins_in_any_order() {
        for order in [[(-0.5, 0x00ff00), (0.5, 0x0000ff)], [(0.5, 0x0000ff), (-0.5, 0x00ff00)]] {
            let mut fb = Framebuffer::new(32, 32);
            for (z, color) in order {
                draw(&mut fb, front_triangle(z), color);
            }
            assert_eq!(fb.color[16 * 32 + 16], 0x00ff00);
        }
    }

    #[test]
    fn neighbouring_triangles_leave_no_gaps() {
        // Two triangles sharing a diagonal must cover the whole screen.
        let mut fb = Framebuffer::new(16, 16);
        let (a, b, c, d) = (cv(-1.0, -1.0, 0.0), cv(1.0, -1.0, 0.0), cv(1.0, 1.0, 0.0), cv(-1.0, 1.0, 0.0));
        draw(&mut fb, [a, b, c], 1);
        draw(&mut fb, [a, c, d], 1);
        assert!(fb.color.iter().all(|&p| p == 1));
    }

    #[test]
    fn filling_in_bands_matches_filling_at_once() {
        let (mut single, mut banded) = (Framebuffer::new(20, 20), Framebuffer::new(20, 20));
        let mut list = Vec::new();
        setup_triangle(&front_triangle(0.0), (20, 20), Cull::Back, 0, &mut list);
        fill(&mut whole(&mut single), &list[0], |_| 5);
        let bands = banded.bands(6);
        assert!(bands.len() > 1);
        for mut band in bands {
            fill(&mut band, &list[0], |_| 5);
        }
        assert_eq!(single.color, banded.color);
    }

    /// The plain fill: every pixel of the bounding box, each edge tested in full.
    fn reference_fill(band: &mut Band, t: &ScreenTriangle, shade: impl Fn(&Fragment) -> u32) -> usize {
        let weight = |e: &EdgeFn, px: f32, py: f32| {
            let raw = e.dx * (py - e.y) - e.dy * (px - e.x);
            match e.forward {
                true if raw >= 0.0 => Some(raw),
                false if raw < 0.0 => Some(-raw),
                _ => None,
            }
        };
        let (y_start, y_end) = (t.y0.max(band.y0), t.y1.min(band.y1));
        let [a, b, c] = &t.v;
        let mut written = 0;
        for py in y_start..y_end {
            let fy = py as f32 + 0.5;
            for px in t.x0..t.x1 {
                let fx = px as f32 + 0.5;
                let [w0, w1, w2] = t.edges.map(|e| weight(&e, fx, fy));
                let (Some(w0), Some(w1), Some(w2)) = (w0, w1, w2) else { continue };
                let (b0, b1, b2) = (w0 * t.inv_area, w1 * t.inv_area, w2 * t.inv_area);
                let z = b0 * a.z + b1 * b.z + b2 * c.z;
                let i = (py - band.y0) * band.width + px;
                if !(0.0..=1.0).contains(&z) || z >= band.depth[i] {
                    continue;
                }
                band.depth[i] = z;
                let (q0, q1, q2) = (b0 * a.inv_w, b1 * b.inv_w, b2 * c.inv_w);
                let s = 1.0 / (q0 + q1 + q2);
                let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
                let frag = Fragment {
                    world: a.world * q0 + b.world * q1 + c.world * q2,
                    normal: a.normal * q0 + b.normal * q1 + c.normal * q2,
                };
                band.color.as_deref_mut().unwrap()[i] = shade(&frag);
                written += 1;
            }
        }
        written
    }

    #[test]
    fn first_finds_the_switch_from_any_guess() {
        for guess in [0, 2, 3, 4, 9, 10, 500] {
            assert_eq!(first(0, 10, guess, |px| px >= 3), 3, "guess {guess}");
            assert_eq!(first(0, 10, guess, |_| false), 10, "never true");
            assert_eq!(first(0, 10, guess, |_| true), 0, "always true");
            assert_eq!(first(5, 10, guess, |px| px >= 3), 5, "true before the range");
        }
    }

    #[test]
    fn fill_matches_the_plain_bounding_box_fill_bit_for_bit() {
        // Every pixel's color is made from the exact bits of its interpolated values.
        let shade = |f: &Fragment| f.world.x.to_bits() ^ f.world.z.to_bits().rotate_left(7) ^ f.normal.y.to_bits();
        let mut seed = 99u32;
        let mut rand = move |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (seed >> 8) as f32 / (1 << 24) as f32
        };
        let (w, h) = (61, 47);
        let (mut plain, mut fast) = (Framebuffer::new(w, h), Framebuffer::new(w, h));
        let mut list = Vec::new();
        for i in 0..3000 {
            // Big, small, thin and perspective triangles; some exactly horizontal or vertical edges.
            let scale = [0.02, 0.3, 2.0][i % 3];
            let (cx, cy) = (rand(-1.2, 1.2), rand(-1.2, 1.2));
            let mut corner = |snap: bool| {
                let (x, y) = (cx + rand(-scale, scale), cy + rand(-scale, scale));
                let wv = rand(0.5, 3.0);
                let (x, y) = if snap { ((x * 8.0).round() / 8.0, (y * 8.0).round() / 8.0) } else { (x, y) };
                ClipVertex {
                    clip: Vec4::new(x * wv, y * wv, rand(-0.9, 0.9) * wv, wv),
                    world: Vec3::new(rand(-5.0, 5.0), rand(-5.0, 5.0), rand(-5.0, 5.0)),
                    normal: Vec3::new(rand(-1.0, 1.0), rand(-1.0, 1.0), rand(-1.0, 1.0)),
                }
            };
            let snap = i % 4 == 0;
            let tri = [corner(snap), corner(snap), corner(snap)];
            list.clear();
            setup_triangle(&tri, (w, h), Cull::Off, 0, &mut list);
            for t in &list {
                let a = reference_fill(&mut whole(&mut plain), t, shade);
                let mut b = 0;
                for mut band in fast.bands(1 + i % 5) {
                    b += fill(&mut band, t, shade);
                }
                assert_eq!(a, b, "pixels written by triangle {i}");
            }
        }
        assert_eq!(plain.color, fast.color);
        assert!(plain.depth.iter().zip(&fast.depth).all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    #[test]
    fn four_at_a_time_fill_matches_one_at_a_time() {
        let shade = |world: Vec3, normal: Vec3| world.x.to_bits() ^ normal.z.to_bits().rotate_left(3);
        let (w, h) = (40, 30);
        let (mut one, mut four) = (Framebuffer::new(w, h), Framebuffer::new(w, h));
        let mut list = Vec::new();
        // Triangles of 1 to hundreds of pixels, so groups end full and short.
        for (i, s) in [0.03, 0.08, 0.2, 0.5, 0.9, 1.0].into_iter().enumerate() {
            let k = i as f32 * 0.1;
            let corner = |x: f32, y: f32| ClipVertex {
                clip: Vec4::new(x * s - k, y * s + k, k - 0.3, 1.0),
                world: Vec3::new(x, y, k),
                normal: Vec3::new(y, k, x),
            };
            setup_triangle(&[corner(-1.0, -1.0), corner(1.0, -0.6), corner(0.1, 1.0)], (w, h), Cull::Off, 0, &mut list);
        }
        let (mut a, mut b) = (0, 0);
        for t in &list {
            a += fill(&mut whole(&mut one), t, |f| shade(f.world, f.normal));
            for mut band in four.bands(3) {
                b += fill_quads(&mut band, t, |world, normal| {
                    std::array::from_fn(|i| shade(world.lane(i), normal.lane(i)))
                });
            }
        }
        assert_eq!(a, b);
        assert_eq!(one.color, four.color);
    }

    #[test]
    fn depth_only_bands_write_depth_and_never_shade() {
        let mut depth = vec![f32::INFINITY; 32 * 32];
        let mut list = Vec::new();
        setup_triangle(&front_triangle(0.0), (32, 32), Cull::Back, 0, &mut list);
        let mut written = 0;
        for mut band in crate::render::target::split_bands(32, 32, None, &mut depth, 1) {
            written += fill(&mut band, &list[0], |_| panic!("depth-only pass must not shade"));
        }
        assert!(written > 0);
        assert!((depth[16 * 32 + 16] - 0.5).abs() < 1e-5, "clip z 0 is depth 0.5");
    }
}
