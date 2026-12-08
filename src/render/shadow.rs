//! Sun shadows with a shadow map: draw the scene's depth as seen from the sun
//! (parallel rays, depth only), then for a lit pixel check whether something
//! nearer to the sun covers it. Lookups read 4x4 texels weighted like a 3x3
//! box, which gives soft edges.
//!
//! The sun's view is the shadow box that `Environment::shadow_view` and
//! `Environment::in_shadow_box` define. Casters outside the box cast no shadow.
//! A caster with a lighter shadow (`shadow-opacity`) writes only some
//! texels of a fixed 3x3 pattern (`translucent`), which the lookup's filter
//! averages exactly.

use super::geometry::{Cull, TriangleList};
use super::lanes::{Vec3x4, F4};
use super::parallel::{self, rows_per_band};
use super::raster;
use super::target::{split_bands, Bins};
use crate::math::{floor, Mat4, Vec3, Vec4};
use crate::scene::{Environment, Scene, SHADOW_CELLS, SHADOW_DEPTH_RANGE};

/// Side length of the shadow map in pixels.
pub const SHADOW_MAP_SIZE: usize = 2048;
/// Lookups start this far (world units) off the surface, so surfaces don't shadow themselves.
const NORMAL_OFFSET: f32 = 0.05;
/// Depth tolerance in world units, for the same reason.
const DEPTH_BIAS: f32 = 0.03;

/// World to shadow-map clip space for `env`'s shadow box, and `DEPTH_BIAS`
/// in depth-buffer units. The GPU renderer uses the same two numbers.
pub(crate) fn sun_projection(env: &Environment) -> (Mat4, f32) {
    let (r, range) = (env.shadow_radius, env.shadow_radius * SHADOW_DEPTH_RANGE);
    (Mat4::orthographic(-r, r, -r, r, 0.0, range) * env.shadow_view(), DEPTH_BIAS / range)
}

pub struct ShadowMap {
    size: usize,
    depth: Vec<f32>,
    /// World to shadow-map clip space.
    light_vp: Mat4,
    /// `DEPTH_BIAS` converted to depth-buffer units.
    bias: f32,
    geometry: TriangleList,
    /// Per row, the columns `start..end` the last build may have drawn into.
    /// Everything outside them is still infinitely far.
    dirty: Vec<(usize, usize)>,
    bins: Bins,
}

impl ShadowMap {
    pub fn new(size: usize) -> Self {
        assert!(size > 0, "shadow map size must be positive");
        Self {
            size,
            depth: vec![f32::INFINITY; size * size],
            light_vp: Mat4::IDENTITY,
            bias: 0.0,
            geometry: TriangleList::default(),
            dirty: vec![(0, 0); size],
            bins: Bins::default(),
        }
    }

    /// Renders the depth of every shadow-casting object as seen from the sun.
    /// `models` holds each object's model matrix, in `scene.objects` order.
    pub fn build(&mut self, scene: &Scene, models: &[Mat4], threads: usize) {
        let (light_vp, bias) = sun_projection(&scene.env);
        self.bias = bias;
        let add = |geometry: &mut TriangleList| geometry.add_scene(scene, models, |o| o.shadow_cells() > 0);
        self.draw(light_vp, threads, add, |i| scene.objects[i].shadow_cells());
    }

    /// Renders the depth of what `add` puts into the geometry, as seen
    /// through `light_vp` (spot shadows draw their tiles with this too). A
    /// triangle of object `i` writes only the texels its `cells(i)` of 9
    /// cover (`translucent::covers`; 9: all of them).
    pub(super) fn draw(
        &mut self,
        light_vp: Mat4,
        threads: usize,
        add: impl FnOnce(&mut TriangleList),
        cells: impl Fn(usize) -> u8 + Sync,
    ) {
        self.light_vp = light_vp;
        self.geometry.begin(self.light_vp, self.size, self.size, Cull::Off);
        add(&mut self.geometry);

        let (triangles, size, rows) = (&self.geometry.triangles, self.size, rows_per_band(self.size, threads));
        self.bins.sort(triangles, size, rows);
        let bins = &self.bins;
        let bands = split_bands(size, size, None, &mut self.depth, threads);
        let dirty = self.dirty.chunks_mut(rows);
        parallel::run_each(bands.into_iter().zip(dirty).collect(), threads, |(mut band, dirty)| {
            // Only the columns the last build drew into need clearing; the rest is still empty.
            for (row, span) in band.depth.chunks_exact_mut(size).zip(dirty.iter_mut()) {
                row[span.0..span.1].fill(f32::INFINITY);
                *span = (size, 0);
            }
            for &index in bins.of(&band) {
                let t = &triangles[index as usize];
                let drawn = match cells(t.object) {
                    SHADOW_CELLS => raster::fill(&mut band, t, |_| 0),
                    some => raster::fill_cells(&mut band, t, some),
                };
                if drawn > 0 {
                    for span in &mut dirty[t.y0.max(band.y0) - band.y0..t.y1.min(band.y1) - band.y0] {
                        *span = (span.0.min(t.x0), span.1.max(t.x1));
                    }
                }
            }
            for span in dirty.iter_mut() {
                span.1 = span.1.max(span.0); // rows nothing was drawn into stay empty
            }
        });
    }

    /// How much sun reaches `world` (0 = fully shadowed, 1 = fully lit).
    /// `normal` is the surface's unit normal. Points outside the map are lit.
    pub fn sample(&self, world: Vec3, normal: Vec3) -> f32 {
        let p = self.light_vp.transform(Vec4::point(world + normal * NORMAL_OFFSET));
        let size = self.size as f32;
        let (u, v, depth) = ((p.x + 1.0) * 0.5 * size, (1.0 - p.y) * 0.5 * size, p.z * 0.5 + 0.5);
        if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || depth > 1.0 {
            return 1.0;
        }
        // Test the 4x4 texels around the point, each weighted by how much of
        // a 3x3-texel box centred on the point it covers.
        let (fx, fy) = (u - 0.5, v - 0.5);
        let (floor_x, floor_y) = (floor(fx), floor(fy));
        let (tx, ty) = (fx - floor_x, fy - floor_y);
        let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
        let (x0, y0, last) = (floor_x as isize - 1, floor_y as isize - 1, self.size as isize - 1);
        let test = depth - self.bias;
        // Taps that fail add 0.0, which leaves the sum unchanged, so the
        // result is the same as adding only the passing ones, without branches.
        let mut lit = 0.0;
        if x0 >= 0 && y0 >= 0 && x0 + 3 <= last && y0 + 3 <= last {
            // Away from the border: four whole rows of four texels, no clamping.
            let (x0, y0) = (x0 as usize, y0 as usize);
            for (j, weight_y) in wy.iter().enumerate() {
                let start = (y0 + j) * self.size + x0;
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
                    lit += if test <= self.depth[y * self.size + x] { weight_x * weight_y } else { 0.0 };
                }
            }
        }
        lit / 9.0
    }

    /// [`ShadowMap::sample`] for four points at once, bit for bit the same per lane.
    pub fn sample4(&self, world: Vec3x4, normal: Vec3x4) -> F4 {
        let p = world + normal * F4::splat(NORMAL_OFFSET);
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
            for (j, row) in texels[k].iter_mut().enumerate() {
                let start = (y0 + j as isize).clamp(0, last) as usize * self.size;
                *row = if x0 >= 0 && x0 + 3 <= last {
                    let x0 = x0 as usize;
                    F4::load(self.depth[start + x0..start + x0 + 4].try_into().expect("four texels"))
                } else {
                    F4::new(std::array::from_fn(|i| self.depth[start + (x0 + i as isize).clamp(0, last) as usize]))
                };
            }
        }
        let (tx, ty) = (F4::new(tx), F4::new(ty));
        let (wx, wy) = ([one - tx, one, one, tx], [one - ty, one, one, ty]);
        let test = F4::new(depth) - F4::splat(self.bias);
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

    #[cfg(test)]
    pub(super) fn depth_bits(&self) -> Vec<u32> {
        self.depth.iter().map(|d| d.to_bits()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    /// A 2x2x2 box floating above a floor, with the sun almost straight up.
    fn box_over_floor() -> (Scene, Vec<Mat4>) {
        let mut scene = Scene::default();
        scene.env.sun_dir = Vec3::new(0.0, 1.0, 0.1).normalize();
        let cube = scene.add_mesh(Mesh::cube(2.0));
        let floor = scene.add_mesh(Mesh::grid(10.0, 4));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 2.0, 0.0).spinning(0.0, 1.0, 0.0));
        scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
        let models = scene.objects.iter().map(|o| o.model_matrix(0.3)).collect();
        (scene, models)
    }

    #[test]
    fn ground_under_a_box_is_shadowed_and_open_ground_is_lit() {
        let (scene, models) = box_over_floor();
        let mut map = ShadowMap::new(256);
        map.build(&scene, &models, 2);
        assert!(map.sample(Vec3::ZERO, Vec3::UP) < 0.1, "under the box");
        assert!(map.sample(Vec3::new(6.0, 0.0, 6.0), Vec3::UP) > 0.9, "open ground");
        assert!(map.sample(Vec3::new(0.0, 3.0, 0.0), Vec3::UP) > 0.9, "top of the box itself");
    }

    /// The plain lookup: every tap clamped, `f32::floor`, branches.
    fn reference_sample(map: &ShadowMap, world: Vec3, normal: Vec3) -> f32 {
        let p = map.light_vp.transform(Vec4::point(world + normal * NORMAL_OFFSET));
        let size = map.size as f32;
        let (u, v, depth) = ((p.x + 1.0) * 0.5 * size, (1.0 - p.y) * 0.5 * size, p.z * 0.5 + 0.5);
        if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || depth > 1.0 {
            return 1.0;
        }
        let (fx, fy) = (u - 0.5, v - 0.5);
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
        let (x0, y0, last) = (fx.floor() as isize - 1, fy.floor() as isize - 1, map.size as isize - 1);
        let mut lit = 0.0;
        for (j, weight_y) in wy.iter().enumerate() {
            let y = (y0 + j as isize).clamp(0, last) as usize;
            for (i, weight_x) in wx.iter().enumerate() {
                let x = (x0 + i as isize).clamp(0, last) as usize;
                if depth - map.bias <= map.depth[y * map.size + x] {
                    lit += weight_x * weight_y;
                }
            }
        }
        lit / 9.0
    }

    #[test]
    fn lookups_match_the_plain_version_bit_for_bit() {
        let (scene, models) = box_over_floor();
        let mut map = ShadowMap::new(64);
        map.build(&scene, &models, 3);
        // A grid over the whole shadow box and past its border, at several heights.
        let r = scene.env.shadow_radius * 1.1;
        let mut checked = 0;
        for i in 0..=80 {
            for j in 0..=80 {
                for y in [0.0, 1.0, 2.9] {
                    let p = Vec3::new(-r + 2.0 * r * i as f32 / 80.0, y, -r + 2.0 * r * j as f32 / 80.0);
                    let n = Vec3::new(0.3, 0.9, 0.1).normalize();
                    let want = reference_sample(&map, p, n);
                    assert_eq!(map.sample(p, n).to_bits(), want.to_bits(), "at {p:?}");
                    // The four-lane lookup, with this point in each lane in turn.
                    let k = checked % 4;
                    let mut points = [Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::new(-30.0, 0.0, 0.0), p];
                    points.swap(k, 3);
                    let four = map.sample4(Vec3x4::new(points), Vec3x4::splat(n)).to_array();
                    assert_eq!(four[k].to_bits(), want.to_bits(), "four lanes at {p:?}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 81 * 81 * 3);
    }

    #[test]
    fn rebuilding_leaves_nothing_of_the_last_build_behind() {
        let (scene, models) = box_over_floor();
        let mut fresh = ShadowMap::new(128);
        fresh.build(&scene, &models, 3);
        // Earlier builds with the box elsewhere and other thread counts.
        let mut reused = ShadowMap::new(128);
        for (shift, threads) in [(-4.0, 1), (3.0, 7), (0.5, 2)] {
            let moved: Vec<Mat4> =
                models.iter().map(|m| Mat4::translation(Vec3::new(shift, 0.0, shift)) * *m).collect();
            reused.build(&scene, &moved, threads);
        }
        reused.build(&scene, &models, 5);
        assert!(fresh.depth.iter().zip(&reused.depth).all(|(a, b)| a.to_bits() == b.to_bits()));
    }

    #[test]
    fn same_map_for_any_thread_count() {
        let (scene, models) = box_over_floor();
        let (mut one, mut many) = (ShadowMap::new(128), ShadowMap::new(128));
        one.build(&scene, &models, 1);
        many.build(&scene, &models, 5);
        assert_eq!(one.depth, many.depth);
    }
}
