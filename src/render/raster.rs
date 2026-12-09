//! Pixel fill: [`fill`] covers the pixels of one band that a screen triangle
//! (made by `geometry`) touches, with a depth test, and asks the shader for
//! each visible pixel's color. World position and normal are interpolated
//! with perspective correction.
//!
//! Watertight: two triangles sharing an edge test each pixel against that
//! edge with bit-identical math ([`EdgeFn`]), and a pixel exactly on the edge
//! goes to exactly one of them. So no pixel is drawn twice or left as a hole.
//! Wide triangles only visit the columns inside them on each row (`edges`).
//! Textured triangles also need each pixel's screen derivatives (`textured`).
//! Shadow maps keep slimmer triangles and fill depth only (`depth`).

mod depth;
mod edges;
mod textured;

pub use depth::{fill_depth, fill_depth_cut, fill_depth_wrapped, CutCorners, DepthTriangle};
pub use edges::EdgeFn;
pub use textured::{blend_textured, fill_cutout, fill_textured, TexLane};

use super::lanes::Vec3x4;
use super::target::Band;
use crate::math::Vec3;
use edges::{row_span, NARROW};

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
pub fn fill<P>(band: &mut Band<P>, t: &ScreenTriangle, mut shade: impl FnMut(&Fragment) -> P) -> usize {
    let rows = (band.y0, band.y1, band.width);
    match band.color.as_deref_mut() {
        Some(color) => walk(band.depth, rows, t, Pass::OPAQUE, |i, f| {
            color[i] = shade(f);
            true
        }),
        None => walk(band.depth, rows, t, Pass::DEPTH, |_, _| true),
    }
}

/// Like [`fill`] into a depth-only band (a shadow map), writing only the
/// texels a shadow of `cells` of 9 covers (`translucent::covers`). Shadow
/// maps use [`fill_depth`]; this is what its test checks it against.
#[cfg(test)]
pub fn fill_cells<P>(band: &mut Band<P>, t: &ScreenTriangle, cells: u8) -> usize {
    let (rows, keep) = ((band.y0, band.y1, band.width), Some(cells));
    walk(band.depth, rows, t, Pass { frags: false, write_depth: true, keep }, |_, _| true)
}

/// Like [`fill`], but hands the shader four pixels at a time (in the order
/// [`fill`] visits them), as world positions and normals. `shade4` returns
/// the four colors. The last group of a triangle may be short: its spare
/// lanes repeat a real pixel and their colors are thrown away.
pub fn fill_quads<P>(band: &mut Band<P>, t: &ScreenTriangle, shade4: impl FnMut(Vec3x4, Vec3x4) -> [P; 4]) -> usize {
    quads(band, t, Pass::OPAQUE, shade4, |p, c| *p = c)
}

/// [`fill_quads`] for a see-through triangle: depth tested, not written,
/// and `put` combines each shaded result with the pixel already there.
pub fn blend_quads<P, S>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    shade4: impl FnMut(Vec3x4, Vec3x4) -> [S; 4],
    put: impl FnMut(&mut P, S),
) -> usize {
    quads(band, t, Pass::BLEND, shade4, put)
}

/// What a walk over a triangle does with each pixel that passes the depth test.
#[derive(Clone, Copy)]
pub(crate) struct Pass {
    /// Interpolate its values and visit it.
    frags: bool,
    /// Write its depth (off for see-through triangles).
    write_depth: bool,
    /// Only the texels a shadow of this many cells covers (shadow maps).
    keep: Option<u8>,
}

impl Pass {
    const OPAQUE: Pass = Pass { frags: true, write_depth: true, keep: None };
    const DEPTH: Pass = Pass { frags: false, write_depth: true, keep: None };
    const BLEND: Pass = Pass { frags: true, write_depth: false, keep: None };
}

fn quads<P, S>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    pass: Pass,
    mut shade4: impl FnMut(Vec3x4, Vec3x4) -> [S; 4],
    mut put: impl FnMut(&mut P, S),
) -> usize {
    let rows = (band.y0, band.y1, band.width);
    let Some(color) = band.color.as_deref_mut() else {
        return walk(band.depth, rows, t, Pass { frags: false, ..pass }, |_, _| true);
    };
    let (mut index, mut world, mut normal, mut queued) = ([0; 4], [Vec3::ZERO; 4], [Vec3::ZERO; 4], 0);
    let written = walk(band.depth, rows, t, pass, |i, f| {
        (index[queued], world[queued], normal[queued]) = (i, f.world, f.normal);
        queued += 1;
        if queued == 4 {
            let colors = shade4(Vec3x4::new(world), Vec3x4::new(normal));
            for (&i, c) in index.iter().zip(colors) {
                put(&mut color[i], c);
            }
            queued = 0;
        }
        true
    });
    if queued > 0 {
        for k in queued..4 {
            (world[k], normal[k]) = (world[0], normal[0]);
        }
        let colors = shade4(Vec3x4::new(world), Vec3x4::new(normal));
        for (&i, c) in index.iter().zip(colors).take(queued) {
            put(&mut color[i], c);
        }
    }
    written
}

/// The pixels of `t` in rows `rows.0..rows.1` (of an image `rows.2` wide)
/// that pass the depth test against `depth` (which holds just those rows).
/// If `pass` asks for fragments, calls `visit` with each one's index into
/// `depth` and its interpolated values; `visit` says whether the pixel is
/// there (a cutout's alpha test). Writes the depth of the ones that are if
/// `pass` says so. Returns how many passed.
#[inline(always)]
fn walk(
    depth: &mut [f32],
    rows: (usize, usize, usize),
    t: &ScreenTriangle,
    pass: Pass,
    mut visit: impl FnMut(usize, &Fragment) -> bool,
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
        let (x_start, x_end) =
            if t.x1 - t.x0 > NARROW { row_span((t.x0, t.x1), &t.edges, &rows, fy) } else { (t.x0, t.x1) };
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
            if pass.keep.is_some_and(|cells| !super::translucent::covers(cells, px, py)) {
                continue;
            }
            if pass.frags {
                // Perspective-correct weights.
                let (q0, q1, q2) = (b0 * a.inv_w, b1 * b.inv_w, b2 * c.inv_w);
                let s = 1.0 / (q0 + q1 + q2);
                let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
                let frag = Fragment {
                    world: a.world * q0 + b.world * q1 + c.world * q2,
                    normal: a.normal * q0 + b.normal * q1 + c.normal * q2,
                };
                if !visit(i, &frag) {
                    continue;
                }
            }
            if pass.write_depth {
                depth[i] = z;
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
        let bands = banded.color_bands(6);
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
                for mut band in fast.color_bands(1 + i % 5) {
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
            for mut band in four.color_bands(3) {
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
