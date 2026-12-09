//! Depth-only triangles for shadow maps: [`DepthTriangle`] keeps only what
//! the depth test needs (under half of a `ScreenTriangle`: no world
//! positions, normals or perspective), and [`fill_depth`] writes its depth
//! into a band with the same arithmetic as `fill` and `fill_cells`, so the
//! same texels get the same bits.

use super::edges::{row_span, NARROW};
use super::{EdgeFn, ScreenTriangle};
use crate::math::Vec3;
use crate::render::target::Band;
use crate::render::translucent::covers;
use crate::scene::SHADOW_CELLS;

/// A triangle ready for a depth-only fill.
#[derive(Clone, Copy, Debug)]
pub struct DepthTriangle {
    /// Each corner's depth, in the corner order of `ScreenTriangle::v`.
    pub z: [f32; 3],
    pub edges: [EdgeFn; 3],
    pub inv_area: f32,
    /// Texels whose centre may be inside, half-open: columns x0..x1, rows y0..y1.
    pub x0: u32,
    pub x1: u32,
    pub y0: u32,
    pub y1: u32,
    /// Index into `Scene::objects`.
    pub object: u32,
}

impl From<&ScreenTriangle> for DepthTriangle {
    fn from(t: &ScreenTriangle) -> Self {
        let n = |v: usize| u32::try_from(v).expect("maps are at most 4 billion texels across");
        DepthTriangle {
            z: t.v.map(|v| v.z),
            edges: t.edges,
            inv_area: t.inv_area,
            x0: n(t.x0),
            x1: n(t.x1),
            y0: n(t.y0),
            y1: n(t.y1),
            object: n(t.object),
        }
    }
}

/// A cutout caster's corners, for its alpha test in a shadow map: each
/// corner's image place (the UV, or the object-frame position times its
/// size), object-frame normal and 1 / w, in the corner order of its
/// [`DepthTriangle`] (the card's `vs_shadow_cut` hands on the same).
#[derive(Clone, Copy, Debug, Default)]
pub struct CutCorners {
    pub at: [Vec3; 3],
    pub normal: [Vec3; 3],
    pub inv_w: [f32; 3],
}

impl From<&ScreenTriangle> for CutCorners {
    fn from(t: &ScreenTriangle) -> Self {
        CutCorners { at: t.v.map(|v| v.world), normal: t.v.map(|v| v.normal), inv_w: t.v.map(|v| v.inv_w) }
    }
}

/// Fills the part of `t` inside `band` (depth only): a texel passes when it
/// is nearer than what is there and, for a lighter shadow of `cells` of 9,
/// in its pattern (`translucent::covers`). Returns how many it wrote.
pub fn fill_depth<P>(band: &mut Band<P>, t: &DepthTriangle, cells: u8) -> usize {
    fill::<P, false>(band, t, cells, 0, |_| true)
}

/// [`fill_depth`] into rows stored turned round by `turn` columns: column x
/// at `(x + turn) mod width` (`render::shadow_wrap`).
#[inline(always)]
pub fn fill_depth_wrapped<P>(band: &mut Band<P>, t: &DepthTriangle, cells: u8, turn: usize) -> usize {
    fill::<P, true>(band, t, cells, turn, |_| true)
}

/// [`fill_depth_wrapped`] for a cutout caster (a full shadow): a texel is
/// written only where `keep` says the point is there, given its image place
/// and object-frame normal interpolated from `c` (perspective-correct).
pub fn fill_depth_cut<P>(
    band: &mut Band<P>,
    t: &DepthTriangle,
    (c, turn): (&CutCorners, usize),
    keep: impl Fn(Vec3, Vec3) -> bool,
) -> usize {
    let at = |[b0, b1, b2]: [f32; 3]| {
        let (q0, q1, q2) = (b0 * c.inv_w[0], b1 * c.inv_w[1], b2 * c.inv_w[2]);
        let s = 1.0 / (q0 + q1 + q2);
        let (q0, q1, q2) = (q0 * s, q1 * s, q2 * s);
        keep(c.at[0] * q0 + c.at[1] * q1 + c.at[2] * q2, c.normal[0] * q0 + c.normal[1] * q1 + c.normal[2] * q2)
    };
    match turn {
        0 => fill::<P, false>(band, t, SHADOW_CELLS, 0, at),
        _ => fill::<P, true>(band, t, SHADOW_CELLS, turn, at),
    }
}

/// The fill; `WRAP` false leaves the wrapping out of the per-texel work
/// (most maps are not turned). `keep` gets each passing texel's screen
/// weights and says whether it is there (always, but for a cutout).
#[inline(always)]
fn fill<P, const WRAP: bool>(
    band: &mut Band<P>,
    t: &DepthTriangle,
    cells: u8,
    turn: usize,
    mut keep: impl FnMut([f32; 3]) -> bool,
) -> usize {
    let (y_start, y_end) = ((t.y0 as usize).max(band.y0), (t.y1 as usize).min(band.y1));
    if y_start >= y_end {
        return 0;
    }
    let (x0, x1) = (t.x0 as usize, t.x1 as usize);
    let [e0, e1, e2] = &t.edges;
    let mut written = 0;
    for py in y_start..y_end {
        let fy = py as f32 + 0.5;
        let row = (py - band.y0) * band.width;
        let rows = [e0.row_part(fy), e1.row_part(fy), e2.row_part(fy)];
        let (x_start, x_end) = if x1 - x0 > NARROW { row_span((x0, x1), &t.edges, &rows, fy) } else { (x0, x1) };
        for px in x_start..x_end {
            // As `walk` does it, step for step.
            let fx = px as f32 + 0.5;
            let raw = [e0.raw(rows[0], fx), e1.raw(rows[1], fx), e2.raw(rows[2], fx)];
            if !(e0.inside(raw[0]) && e1.inside(raw[1]) && e2.inside(raw[2])) {
                continue;
            }
            let (w0, w1, w2) = (e0.weight(raw[0]), e1.weight(raw[1]), e2.weight(raw[2]));
            let (b0, b1, b2) = (w0 * t.inv_area, w1 * t.inv_area, w2 * t.inv_area);
            let z = b0 * t.z[0] + b1 * t.z[1] + b2 * t.z[2];
            let i = match WRAP {
                true => row + if px + turn >= band.width { px + turn - band.width } else { px + turn },
                false => row + px,
            };
            if !(0.0..=1.0).contains(&z) || z >= band.depth[i] {
                continue;
            }
            if cells != SHADOW_CELLS && !covers(cells, px, py) {
                continue;
            }
            if !keep([b0, b1, b2]) {
                continue;
            }
            band.depth[i] = z;
            written += 1;
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Vec3, Vec4};
    use crate::render::geometry::{setup_triangle, ClipVertex, Cull};
    use crate::render::raster::{fill, fill_cells};
    use crate::render::target::split_bands;

    #[test]
    fn writes_the_same_texels_and_bits_as_the_full_fill() {
        let mut seed = 5u32;
        let mut rand = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 2.4 - 1.2
        };
        let size = 61;
        let mut list = Vec::new();
        for _ in 0..400 {
            let mut corner =
                || ClipVertex { clip: Vec4::new(rand(), rand(), rand(), 1.0), world: Vec3::ZERO, normal: Vec3::UP };
            // Big ones, and slivers and tiny ones near a point.
            let (a, b, c) = (corner(), corner(), corner());
            setup_triangle(&[a, b, c], (size, size), Cull::Off, list.len() % 9, &mut list);
            let tiny = |v: ClipVertex| ClipVertex { clip: a.clip + (v.clip - a.clip) * 0.02, ..v };
            setup_triangle(&[a, tiny(b), tiny(c)], (size, size), Cull::Off, 8, &mut list);
        }
        assert!(list.len() > 500);
        for threads in [1, 4] {
            let (mut full, mut slim) = (vec![f32::INFINITY; size * size], vec![f32::INFINITY; size * size]);
            let (mut n_full, mut n_slim) = (0, 0);
            let bands = split_bands::<u32>(size, size, None, &mut full, threads);
            for mut band in bands {
                for t in &list {
                    // Object k casts a shadow of k + 1 cells of 9.
                    let cells = (t.object + 1) as u8;
                    n_full +=
                        if cells == SHADOW_CELLS { fill(&mut band, t, |_| 0) } else { fill_cells(&mut band, t, cells) };
                }
            }
            for mut band in split_bands::<u32>(size, size, None, &mut slim, threads) {
                for t in &list {
                    n_slim += fill_depth(&mut band, &DepthTriangle::from(t), (t.object + 1) as u8);
                }
            }
            assert_eq!(n_full, n_slim);
            assert!(full.iter().zip(&slim).all(|(a, b)| a.to_bits() == b.to_bits()), "{threads} threads");
        }
    }
}
