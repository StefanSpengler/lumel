//! Textured pixels: [`fill_textured`] fills like `fill_quads`, and also tells
//! each pixel how its world position (and UVs) change one pixel across and
//! one pixel down, worked out the way the card's `ddx_fine` / `ddy_fine` do:
//! within each 2x2 block of pixels (starting at even columns and rows), the
//! difference between the two pixels of its row, and of its column. A
//! neighbour outside the triangle gets the value the triangle's plane has
//! there, as the card's helper pixels do. Texture sampling picks its mip
//! level from these steps.

use super::{walk, Fragment, Pass, ScreenTriangle};
use crate::math::Vec3;
use crate::render::target::Band;

/// One textured pixel's inputs.
#[derive(Clone, Copy, Debug, Default)]
pub struct TexLane {
    pub world: Vec3,
    /// Interpolated, not normalized.
    pub normal: Vec3,
    /// How `world` changes to the next pixel across (`dx`) and down (`dy`).
    pub dx: Vec3,
    pub dy: Vec3,
    /// The mesh's UVs here (zero without UVs), and how they change.
    pub uv: [f32; 2],
    pub uv_dx: [f32; 2],
    pub uv_dy: [f32; 2],
}

/// Fills `t` like `fill_quads`, handing `shade4` four [`TexLane`]s at a time.
/// `uvs` are the UVs at `t`'s corners, in the order of `t.v`. The last group
/// may be short: its spare lanes repeat the first and their colors are dropped.
pub fn fill_textured<P>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    uvs: Option<&[[f32; 2]; 3]>,
    shade4: impl FnMut(&[TexLane; 4]) -> [P; 4],
) -> usize {
    textured(band, t, uvs, Pass::OPAQUE, |_| true, shade4, |p, c| *p = c)
}

/// [`fill_textured`] for a cutout: a pixel that passes the depth test is
/// there only if `keep` says so (its alpha test), and only then is its
/// depth written and is it shaded.
pub fn fill_cutout<P>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    uvs: Option<&[[f32; 2]; 3]>,
    keep: impl FnMut(&TexLane) -> bool,
    shade4: impl FnMut(&[TexLane; 4]) -> [P; 4],
) -> usize {
    textured(band, t, uvs, Pass::OPAQUE, keep, shade4, |p, c| *p = c)
}

/// [`fill_cutout`] for a see-through triangle: depth tested, not
/// written, and `put` combines each shaded result with the pixel already
/// there. `keep` always says yes for one that isn't a cutout.
pub fn blend_textured<P, S>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    uvs: Option<&[[f32; 2]; 3]>,
    (keep, shade4): (impl FnMut(&TexLane) -> bool, impl FnMut(&[TexLane; 4]) -> [S; 4]),
    put: impl FnMut(&mut P, S),
) -> usize {
    textured(band, t, uvs, Pass::BLEND, keep, shade4, put)
}

fn textured<P, S>(
    band: &mut Band<P>,
    t: &ScreenTriangle,
    uvs: Option<&[[f32; 2]; 3]>,
    pass: Pass,
    mut keep: impl FnMut(&TexLane) -> bool,
    mut shade4: impl FnMut(&[TexLane; 4]) -> [S; 4],
    mut put: impl FnMut(&mut P, S),
) -> usize {
    let rows = (band.y0, band.y1, band.width);
    let (y0, width) = (band.y0, band.width);
    let Some(color) = band.color.as_deref_mut() else {
        // Depth only (an inspection's coverage): still only where `keep` says, so with fragments.
        return walk(band.depth, rows, t, pass, |i, f| keep(&lane(t, uvs, i % width, y0 + i / width, f)));
    };
    let (mut lanes, mut index, mut queued) = ([TexLane::default(); 4], [0; 4], 0);
    let written = walk(band.depth, rows, t, pass, |i, f| {
        let here = lane(t, uvs, i % width, y0 + i / width, f);
        if !keep(&here) {
            return false;
        }
        (lanes[queued], index[queued]) = (here, i);
        queued += 1;
        if queued == 4 {
            for (&i, c) in index.iter().zip(shade4(&lanes)) {
                put(&mut color[i], c);
            }
            queued = 0;
        }
        true
    });
    if queued > 0 {
        for k in queued..4 {
            lanes[k] = lanes[0];
        }
        for (&i, c) in index.iter().zip(shade4(&lanes)).take(queued) {
            put(&mut color[i], c);
        }
    }
    written
}

/// Pixel (`px`, `py`) of `t` with its steps across and down.
fn lane(t: &ScreenTriangle, uvs: Option<&[[f32; 2]; 3]>, px: usize, py: usize, f: &Fragment) -> TexLane {
    let here = at(t, uvs, px, py);
    debug_assert!(here.0.x.to_bits() == f.world.x.to_bits(), "the same math as the fill");
    let across = at(t, uvs, px ^ 1, py);
    let down = at(t, uvs, px, py ^ 1);
    // Right minus left, bottom minus top, whichever of the pair this pixel is.
    let step = |other: (Vec3, [f32; 2]), first: bool| {
        let (a, b) = if first { (other, here) } else { (here, other) };
        (a.0 - b.0, [a.1[0] - b.1[0], a.1[1] - b.1[1]])
    };
    let (dx, uv_dx) = step(across, px % 2 == 0);
    let (dy, uv_dy) = step(down, py % 2 == 0);
    TexLane { world: f.world, normal: f.normal, dx, dy, uv: here.1, uv_dx, uv_dy }
}

/// World position and UVs at pixel (`px`, `py`)'s centre, inside `t` or
/// not, with the same operations as the fill (so the same bits inside).
fn at(t: &ScreenTriangle, uvs: Option<&[[f32; 2]; 3]>, px: usize, py: usize) -> (Vec3, [f32; 2]) {
    let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
    let [a, b, c] = &t.v;
    let [e0, e1, e2] = &t.edges;
    let raw = [e0.raw(e0.row_part(fy), fx), e1.raw(e1.row_part(fy), fx), e2.raw(e2.row_part(fy), fx)];
    let (w0, w1, w2) = (e0.weight(raw[0]), e1.weight(raw[1]), e2.weight(raw[2]));
    let (b0, b1, b2) = (w0 * t.inv_area, w1 * t.inv_area, w2 * t.inv_area);
    let (q0, q1, q2) = (b0 * a.inv_w, b1 * b.inv_w, b2 * c.inv_w);
    let s = 1.0 / (q0 + q1 + q2);
    let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
    let world = a.world * q0 + b.world * q1 + c.world * q2;
    let uv = uvs.map_or([0.0; 2], |u| std::array::from_fn(|k| u[0][k] * q0 + u[1][k] * q1 + u[2][k] * q2));
    (world, uv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec4;
    use crate::render::geometry::{setup_triangle, ClipVertex, Cull};
    use crate::render::raster::fill_quads;
    use crate::render::target::Framebuffer;

    fn corner(x: f32, y: f32, w: f32) -> ClipVertex {
        ClipVertex {
            clip: Vec4::new(x * w, y * w, 0.0, w),
            world: Vec3::new(x * 10.0, y * 10.0, w),
            normal: Vec3::new(y, 1.0, x),
        }
    }

    #[test]
    fn same_pixels_and_positions_as_the_plain_fill() {
        let (w, h) = (37, 29);
        let tri = [corner(-0.9, -0.8, 1.0), corner(0.85, -0.6, 2.5), corner(0.1, 0.9, 1.3)];
        let mut list = Vec::new();
        setup_triangle(&tri, (w, h), Cull::Off, 0, &mut list);
        let (mut plain, mut textured) = (Framebuffer::new(w, h), Framebuffer::new(w, h));
        let shade = |p: Vec3, n: Vec3| p.x.to_bits() ^ p.y.to_bits().rotate_left(5) ^ n.z.to_bits().rotate_left(9);
        let (mut a, mut b) = (0, 0);
        for mut band in plain.color_bands(3) {
            a += fill_quads(&mut band, &list[0], |p, n| std::array::from_fn(|i| shade(p.lane(i), n.lane(i))));
        }
        for mut band in textured.color_bands(2) {
            b += fill_textured(&mut band, &list[0], None, |l| l.map(|l| shade(l.world, l.normal)));
        }
        assert!(a > 100);
        assert_eq!((a, plain.color), (b, textured.color));
    }

    #[test]
    fn steps_are_the_differences_inside_each_two_by_two_block() {
        // No perspective (w = 1): world x grows 10 / (w / 2) per pixel across, y falls the same down.
        let (w, h) = (20, 20);
        let tri = [corner(-1.0, -1.0, 1.0), corner(1.0, -1.0, 1.0), corner(-1.0, 1.0, 1.0)];
        let mut list = Vec::new();
        setup_triangle(&tri, (w, h), Cull::Back, 0, &mut list);
        let uvs = [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]];
        let t = &list[0];
        // Match the corners' order in the triangle to their UVs.
        let order = t.v.map(|v| {
            if v.world.x > 0.0 {
                1
            } else if v.world.y > 0.0 {
                2
            } else {
                0
            }
        });
        let uvs = order.map(|i| uvs[i]);
        let mut fb = Framebuffer::new(w, h);
        let mut lanes = Vec::new();
        for mut band in fb.color_bands(1) {
            fill_textured(&mut band, t, Some(&uvs), |l| {
                lanes.extend_from_slice(l);
                [0u32; 4]
            });
        }
        assert!(lanes.len() > 150);
        for l in &lanes {
            assert!((l.dx - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4, "{:?}", l.dx);
            assert!((l.dy - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-4, "{:?}", l.dy);
            assert!((l.uv_dx[0] - 0.05).abs() < 1e-5 && l.uv_dx[1].abs() < 1e-5, "{:?}", l.uv_dx);
            assert!(l.uv_dy[0].abs() < 1e-5 && (l.uv_dy[1] - 0.05).abs() < 1e-5, "{:?}", l.uv_dy);
            // UVs follow the world position: u = (x + 10) / 20.
            assert!((l.uv[0] - (l.world.x + 10.0) / 20.0).abs() < 1e-5);
        }
    }

    #[test]
    fn under_perspective_the_two_pixels_of_a_pair_share_one_step() {
        let (w, h) = (16, 16);
        let tri = [corner(-1.0, -1.0, 1.0), corner(1.0, -1.0, 4.0), corner(-1.0, 1.0, 1.0)];
        let mut list = Vec::new();
        setup_triangle(&tri, (w, h), Cull::Off, 0, &mut list);
        let t = &list[0];
        for (px, py) in [(4, 2), (6, 8), (10, 0)] {
            let f = |x: usize, y: usize| {
                let (world, _) = at(t, None, x, y);
                lane(t, None, x, y, &Fragment { world, normal: Vec3::UP })
            };
            let (even, odd, below) = (f(px, py), f(px + 1, py), f(px, py + 1));
            assert_eq!(even.dx, odd.dx, "one step for the pair");
            assert_eq!(even.dx, odd.world - even.world);
            assert_eq!(even.dy, below.world - even.world);
            assert!((f(px + 2, py).dx - even.dx).length() > 1e-4, "the next pair's step differs under perspective");
        }
    }
}
