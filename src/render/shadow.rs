//! A shadow map: the depth of what casts shadows as seen from a light
//! (depth only), then for a lit pixel a check whether something nearer to
//! the light covers it. The sun's zones (`sun_shadows`, `cascades`) and the
//! spots' tiles (`spot_shadows`) are each one.
//!
//! Lookups read 4x4 texels weighted like a 3x3 box, which gives soft edges;
//! a zone that needs a softer edge widens that box ([`ShadowMap::sample_wide`]).
//! A caster with a lighter shadow (`shadow-opacity`) writes only some
//! texels of a fixed 3x3 pattern (`translucent`), which a 3-texel box
//! averages exactly, and so does any box widened from it. A cutout caster
//! with a full shadow writes only the texels its alpha test keeps, its
//! image read at full size ([`fill_caster`], `surface::Cut`).

use super::cascades::{BOX, MAX_WIDEN};
use super::geometry::{Cull, TriangleList};
use super::lanes::{Vec3x4, F4};
use super::parallel::{self, rows_per_band};
use super::raster::{self, CutCorners, DepthTriangle};
use super::surface::Cut;
use super::target::{split_bands, Band};
use crate::math::{floor, Mat4, Vec3, Vec4};
use crate::scene::SHADOW_CELLS;

/// Texels a widened filter reads along each side, at most.
const WIDE_TAPS: usize = (BOX + MAX_WIDEN) as usize + 1;

pub struct ShadowMap {
    pub(super) size: usize,
    pub(super) depth: Vec<f32>,
    /// World to shadow-map clip space.
    pub(super) light_vp: Mat4,
    pub(super) geometry: TriangleList,
    /// Per stored row, the stored columns `start..end` the last build may
    /// have drawn into. Everything outside them is what a build starts from:
    /// infinitely far, or for a sun zone that keeps its still casters, their layer (`still_layer`).
    pub(super) dirty: Vec<(usize, usize)>,
    /// Where texel (x, y) is stored: at ((x + shift.0) mod size, (y + shift.1)
    /// mod size) (`shadow_wrap`); (0, 0) but for a sun zone with a layer.
    pub(super) shift: [usize; 2],
}

impl ShadowMap {
    pub fn new(size: usize) -> Self {
        assert!(size > 0, "shadow map size must be positive");
        let mut geometry = TriangleList::default();
        geometry.depth_only = true;
        Self {
            size,
            depth: vec![f32::INFINITY; size * size],
            light_vp: Mat4::IDENTITY,
            geometry,
            dirty: vec![(0, 0); size],
            shift: [0, 0],
        }
    }

    /// Where texel (`x`, `y`) of the map is stored.
    #[inline(always)]
    fn at(&self, x: usize, y: usize) -> usize {
        wrap(y + self.shift[1], self.size) * self.size + wrap(x + self.shift[0], self.size)
    }

    /// Renders the depth of what `add` puts into the geometry, as seen
    /// through `light_vp` (the sun's zones and the spot tiles). A
    /// triangle of object `i` writes only the texels its `cast(i).0` of 9
    /// cover (`translucent::covers`; 9: all of them), and of a cutout
    /// (`cast(i).1`) with a full shadow only those its alpha test keeps.
    pub(super) fn draw<'a>(
        &mut self,
        light_vp: Mat4,
        threads: usize,
        add: impl FnOnce(&mut TriangleList),
        cast: impl Fn(usize) -> Cast<'a> + Sync,
    ) {
        self.draw_through(light_vp, (light_vp, None), threads, add, cast);
    }

    /// [`ShadowMap::draw`] on the sun's grid (`sun_grid`): casters go
    /// through `drawing` and are moved `offset` texels onto the map;
    /// lookups go through `light_vp`.
    pub(super) fn draw_grid<'a>(
        &mut self,
        light_vp: Mat4,
        (drawing, offset): (Mat4, [f32; 2]),
        threads: usize,
        add: impl FnOnce(&mut TriangleList),
        cast: impl Fn(usize) -> Cast<'a> + Sync,
    ) {
        self.draw_through(light_vp, (drawing, Some(offset)), threads, add, cast);
    }

    /// Marks every texel as maybe drawn into, so the next build starts each from scratch.
    pub(super) fn touch_all(&mut self) {
        let size = self.size;
        self.dirty.iter_mut().for_each(|span| *span = (0, size));
    }

    fn draw_through<'a>(
        &mut self,
        light_vp: Mat4,
        (drawing, grid): (Mat4, Option<[f32; 2]>),
        threads: usize,
        add: impl FnOnce(&mut TriangleList),
        cast: impl Fn(usize) -> Cast<'a> + Sync,
    ) {
        if self.shift != [0, 0] {
            self.touch_all(); // stored another way: every texel starts again
            self.shift = [0, 0];
        }
        self.light_vp = light_vp;
        self.geometry.threads = threads;
        self.geometry.grid = grid;
        self.geometry.begin(drawing, self.size, self.size, Cull::Off);
        add(&mut self.geometry);

        let (size, rows) = (self.size, rows_per_band(self.size, threads));
        self.geometry.sort(size, rows);
        let geometry = &self.geometry;
        let bands = split_bands::<u32>(size, size, None, &mut self.depth, threads);
        let dirty = self.dirty.chunks_mut(rows);
        parallel::run_each(bands.into_iter().zip(dirty).collect(), threads, |(mut band, dirty)| {
            // Only the columns the last build drew into need clearing; the rest is still empty.
            for (row, span) in band.depth.chunks_exact_mut(size).zip(dirty.iter_mut()) {
                row[span.0..span.1].fill(f32::INFINITY);
                *span = (size, 0);
            }
            for (t, corners) in geometry.in_band_depth(band.y0) {
                if fill_caster(&mut band, t, corners, cast(t.object as usize), None) > 0 {
                    let (x0, x1, y0, y1) = (t.x0 as usize, t.x1 as usize, t.y0 as usize, t.y1 as usize);
                    for span in &mut dirty[y0.max(band.y0) - band.y0..y1.min(band.y1) - band.y0] {
                        *span = (span.0.min(x0), span.1.max(x1));
                    }
                }
            }
            for span in dirty.iter_mut() {
                span.1 = span.1.max(span.0); // rows nothing was drawn into stay empty
            }
        });
    }

    /// Where `world` moved `offset` metres along its unit `normal` lands:
    /// map pixel (u, v) and depth, or `None` off the map (lit).
    fn project(&self, world: Vec3, normal: Vec3, offset: f32) -> Option<(f32, f32, f32)> {
        let p = self.light_vp.transform(Vec4::point(world + normal * offset));
        let size = self.size as f32;
        let (u, v, depth) = ((p.x + 1.0) * 0.5 * size, (1.0 - p.y) * 0.5 * size, p.z * 0.5 + 0.5);
        // A NaN depth is not beyond the map (as in `sample4`).
        let on = (0.0..size).contains(&u) && (0.0..size).contains(&v) && (depth <= 1.0 || depth.is_nan());
        on.then_some((u, v, depth))
    }

    /// The widened lookup: a 3-texel box blurred by a `widen`-texel box
    /// (above 0, at most `MAX_WIDEN`), each texel weighted by how much of
    /// that kernel it covers, for `world` moved `offset` along `normal` and
    /// `bias` off its depth. 0 shadowed to 1 lit; off the map lit.
    pub fn sample_wide(&self, world: Vec3, normal: Vec3, (offset, bias): (f32, f32), widen: f32) -> f32 {
        let Some((u, v, depth)) = self.project(world, normal, offset) else { return 1.0 };
        let half = (BOX + widen) * 0.5;
        let (x0, y0) = (floor(u - half), floor(v - half));
        let (wx, nx) = wide_weights(u, x0, floor(u + half), widen);
        let (wy, ny) = wide_weights(v, y0, floor(v + half), widen);
        let (x0, y0, last) = (x0 as isize, y0 as isize, self.size as isize - 1);
        let test = depth - bias;
        let mut lit = 0.0;
        for (j, weight_y) in wy[..ny].iter().enumerate() {
            let y = (y0 + j as isize).clamp(0, last) as usize;
            for (i, weight_x) in wx[..nx].iter().enumerate() {
                let x = (x0 + i as isize).clamp(0, last) as usize;
                lit += if test <= self.depth[self.at(x, y)] { weight_x * weight_y } else { 0.0 };
            }
        }
        lit
    }

    /// How much light reaches `world` (0 = fully shadowed, 1 = fully lit):
    /// the 3x3 box lookup, `world` moved `offset` along its unit `normal`
    /// and `bias` (depth-buffer units) off its depth. Points outside the map are lit.
    pub fn sample(&self, world: Vec3, normal: Vec3, (offset, bias): (f32, f32)) -> f32 {
        let Some((u, v, depth)) = self.project(world, normal, offset) else { return 1.0 };
        // Test the 4x4 texels around the point, each weighted by how much of
        // a 3x3-texel box centred on the point it covers.
        let (fx, fy) = (u - 0.5, v - 0.5);
        let (floor_x, floor_y) = (floor(fx), floor(fy));
        let (tx, ty) = (fx - floor_x, fy - floor_y);
        let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
        let (x0, y0, last) = (floor_x as isize - 1, floor_y as isize - 1, self.size as isize - 1);
        let test = depth - bias;
        // Taps that fail add 0.0, which leaves the sum unchanged, so the
        // result is the same as adding only the passing ones, without branches.
        let mut lit = 0.0;
        let (n, [sx, sy]) = (self.size, self.shift);
        if x0 >= 0 && y0 >= 0 && x0 + 3 <= last && y0 + 3 <= last && wrap(x0 as usize + sx, n) + 4 <= n {
            // Away from the border: four whole rows of four texels, no clamping.
            let (x0, y0) = (wrap(x0 as usize + sx, n), y0 as usize);
            for (j, weight_y) in wy.iter().enumerate() {
                let start = wrap(y0 + j + sy, n) * n + x0;
                let row: &[f32; 4] = self.depth[start..start + 4].try_into().expect("four texels");
                for (weight_x, texel) in wx.iter().zip(row) {
                    lit += if test <= *texel { weight_x * weight_y } else { 0.0 };
                }
            }
        } else {
            for (j, weight_y) in wy.iter().enumerate() {
                let y = (y0 + j as isize).clamp(0, last) as usize;
                for (i, weight_x) in wx.iter().enumerate() {
                    let x = (x0 + i as isize).clamp(0, last) as usize;
                    lit += if test <= self.depth[self.at(x, y)] { weight_x * weight_y } else { 0.0 };
                }
            }
        }
        lit / 9.0
    }

    /// [`ShadowMap::sample`] for four points at once, bit for bit the same per lane.
    pub fn sample4(&self, world: Vec3x4, normal: Vec3x4, (offset, bias): (f32, f32)) -> F4 {
        let p = world + normal * F4::splat(offset);
        // Mat4::transform of a point: each row's x, y, z terms in order, then w = 1.
        let row = |r: &[f32; 4]| {
            F4::splat(r[0]) * p.x + F4::splat(r[1]) * p.y + F4::splat(r[2]) * p.z + F4::splat(r[3]) * F4::splat(1.0)
        };
        let m = &self.light_vp.m;
        let (px, py, pz) = (row(&m[0]), row(&m[1]), row(&m[2]));
        let (half, one, size) = (F4::splat(0.5), F4::splat(1.0), F4::splat(self.size as f32));
        let u = ((px + one) * half * size).to_array();
        let v = ((one - py) * half * size).to_array();
        let depth = (pz * half + half).to_array();

        // Per lane: is it on the map, and its 4x4 texels, one row of four per F4.
        let (sizef, last) = (self.size as f32, self.size as isize - 1);
        let mut on_map = [false; 4];
        let (mut tx, mut ty) = ([0.0; 4], [0.0; 4]);
        let mut texels = [[F4::splat(0.0); 4]; 4]; // [lane][row]
        for k in 0..4 {
            let beyond = depth[k] > 1.0; // a NaN depth is not beyond, as in `sample`
            on_map[k] = (0.0..sizef).contains(&u[k]) && (0.0..sizef).contains(&v[k]) && !beyond;
            if !on_map[k] {
                continue; // its texels stay 0; the result becomes 1.0
            }
            let (fx, fy) = (u[k] - 0.5, v[k] - 0.5);
            let (floor_x, floor_y) = (floor(fx), floor(fy));
            (tx[k], ty[k]) = (fx - floor_x, fy - floor_y);
            let (x0, y0) = (floor_x as isize - 1, floor_y as isize - 1);
            let (n, [sx, sy]) = (self.size, self.shift);
            for (j, row) in texels[k].iter_mut().enumerate() {
                let start = wrap((y0 + j as isize).clamp(0, last) as usize + sy, n) * n;
                *row = if x0 >= 0 && x0 + 3 <= last && wrap(x0 as usize + sx, n) + 4 <= n {
                    let x0 = wrap(x0 as usize + sx, n);
                    F4::load(self.depth[start + x0..start + x0 + 4].try_into().expect("four texels"))
                } else {
                    let x = |i: usize| wrap((x0 + i as isize).clamp(0, last) as usize + sx, n);
                    F4::new(std::array::from_fn(|i| self.depth[start + x(i)]))
                };
            }
        }
        let (tx, ty) = (F4::new(tx), F4::new(ty));
        let (wx, wy) = ([one - tx, one, one, tx], [one - ty, one, one, ty]);
        let test = F4::new(depth) - F4::splat(bias);
        // As in `sample`: failing taps add 0.0, which changes nothing.
        let (zero, mut lit) = (F4::splat(0.0), F4::splat(0.0));
        for (j, weight_y) in wy.iter().enumerate() {
            // Tap i of row j for every lane.
            let taps = F4::transpose([texels[0][j], texels[1][j], texels[2][j], texels[3][j]]);
            for (weight_x, texel) in wx.iter().zip(taps) {
                lit = lit + test.le(texel).select(*weight_x * *weight_y, zero);
            }
        }
        let lit = (lit / F4::splat(9.0)).to_array();
        F4::new(std::array::from_fn(|k| if on_map[k] { lit[k] } else { 1.0 }))
    }

    /// The soft lookup of `sample` at map pixel (`u`, `v`) for a point of
    /// map depth `test` (bias already taken off): 0 shadowed to 1 lit.
    /// Points off the map are lit.
    pub(super) fn lit_at(&self, u: f32, v: f32, test: f32) -> f32 {
        let size = self.size as f32;
        if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || test > 1.0 {
            return 1.0;
        }
        let (fx, fy) = (u - 0.5, v - 0.5);
        let (floor_x, floor_y) = (floor(fx), floor(fy));
        let (tx, ty) = (fx - floor_x, fy - floor_y);
        let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
        let (x0, y0, last) = (floor_x as isize - 1, floor_y as isize - 1, self.size as isize - 1);
        let mut lit = 0.0;
        for (j, weight_y) in wy.iter().enumerate() {
            let y = (y0 + j as isize).clamp(0, last) as usize;
            for (i, weight_x) in wx.iter().enumerate() {
                let x = (x0 + i as isize).clamp(0, last) as usize;
                lit += if test <= self.depth[y * self.size + x] { weight_x * weight_y } else { 0.0 };
            }
        }
        lit / 9.0
    }

    /// World to map clip space, as last drawn.
    pub(super) fn light_vp(&self) -> &Mat4 {
        &self.light_vp
    }

    pub(super) fn size(&self) -> usize {
        self.size
    }

    /// Every texel's depth as bits, row by row from the map's top-left.
    #[cfg(test)]
    pub(super) fn depth_bits(&self) -> Vec<u32> {
        let n = self.size;
        (0..n * n).map(|i| self.depth[self.at(i % n, i / n)].to_bits()).collect()
    }
}

/// How an object casts into a shadow map: its share of the 9 pattern cells,
/// and its cutout if it is one (`surface::cuts`).
pub(super) type Cast<'a> = (u8, Option<Cut<'a>>);

/// One caster's triangle into a shadow map's band (stored turned round by
/// `turn` columns, if given): a cutout with a full shadow through its alpha
/// test where its `corners` say its image lies, anything else as
/// `raster::fill_depth` draws it. How many texels it wrote.
pub(super) fn fill_caster<P>(
    band: &mut Band<P>,
    t: &DepthTriangle,
    corners: Option<&CutCorners>,
    (cells, cut): Cast,
    turn: Option<usize>,
) -> usize {
    match (corners.zip(cut).filter(|_| cells == SHADOW_CELLS), turn) {
        (Some((c, cut)), turn) => raster::fill_depth_cut(band, t, (c, turn.unwrap_or(0)), |at, n| cut.keeps_at(at, n)),
        (None, None) => raster::fill_depth(band, t, cells),
        (None, Some(turn)) => raster::fill_depth_wrapped(band, t, cells, turn),
    }
}

/// `v` (below `2 n`) round a ring of `n`.
#[inline(always)]
pub(super) fn wrap(v: usize, n: usize) -> usize {
    if v >= n {
        v - n
    } else {
        v
    }
}

/// One axis of the widened filter: the weights of the texels from `first`
/// to `last` (whole map pixels) for a lookup at `at`, and how many there are.
fn wide_weights(at: f32, first: f32, last: f32, widen: f32) -> ([f32; WIDE_TAPS], usize) {
    let mut weights = [0.0; WIDE_TAPS];
    let n = ((last - first) as usize + 1).min(WIDE_TAPS);
    for (k, w) in weights[..n].iter_mut().enumerate() {
        let edge = first + k as f32 - at;
        *w = kernel_below(edge + 1.0, widen) - kernel_below(edge, widen);
    }
    (weights, n)
}

/// The share of the widened kernel (a 3-texel box blurred by a
/// `widen`-texel box, `widen` above 0 and at most 3) left of `x` texels from its centre.
fn kernel_below(x: f32, widen: f32) -> f32 {
    let (outer, inner) = ((BOX + widen) * 0.5, (BOX - widen) * 0.5);
    if x <= -outer {
        0.0
    } else if x < -inner {
        (x + outer) * (x + outer) / (2.0 * BOX * widen)
    } else if x <= inner {
        (x + BOX * 0.5) / BOX
    } else if x < outer {
        1.0 - (outer - x) * (outer - x) / (2.0 * BOX * widen)
    } else {
        1.0
    }
}

#[cfg(test)]
#[path = "shadow_tests.rs"]
mod tests;
