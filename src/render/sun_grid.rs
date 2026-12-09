//! Where a sun zone's map lies on the sun's fixed grid of texels, and the
//! numbers that let both renderers draw a caster into it the same way
//! wherever the map lies, so a map kept from an earlier frame (`still_plan`)
//! holds exactly what drawing it now would.
//!
//! A [`Grid`] counts texels from the sun's view origin: x to the right, y
//! down, one texel `texel` metres wide. The map is the `size` x `size`
//! texels from `origin`, whose middle is snapped to whole 3x3 blocks
//! (`cascades`), so it moves by whole blocks and a lighter shadow's
//! pattern stays on the world.
//!
//! Drawing: a corner goes through [`Grid::drawing`] into texels counted
//! from `anchor` (a multiple of [`ANCHOR`] near the map, so the numbers stay
//! small) and a depth, then is snapped to 1/256 of a texel and moved by the
//! whole texels from `anchor` to `origin` ([`snap`], `geometry::setup_grid`).
//! Below 2^15 texels from the anchor every one of those numbers is exact,
//! so moving the map by whole texels moves every corner by exactly that
//! much and every coverage test and depth stays the same bits.
//!
//! Depth is the distance below the top of a fixed range along the sun
//! (`top`, `depth` metres long, from the camera's place along the sun
//! snapped to steps of half the range), so it does not change as the map
//! moves; the range holds everything the zone can read with room to spare.
//! Lookups go through [`Grid::light_vp`], the same place and depth as
//! clip space.

use crate::math::{Mat4, Vec3};

/// Texel corners are snapped to 1/this of a texel, as the card does.
pub const SNAP: f32 = 256.0;
/// Anchors sit on multiples of this many texels.
pub const ANCHOR: i64 = 8192;
/// Texels from the anchor within which drawing is exact (snapped numbers
/// below 2^15 texels keep all their bits in an f32).
pub const EXACT: f64 = 32_000.0;

/// One zone's map on the sun's grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// A texel's width in metres.
    pub texel: f32,
    /// Texels along each side of the map.
    pub size: usize,
    /// The map's top-left texel.
    pub origin: [i64; 2],
    /// The texel drawing counts from.
    pub anchor: [i64; 2],
    /// Along the sun (`p . sun`, metres): depth 0, and the range's length (depth 1 below it).
    pub top: f32,
    pub depth: f32,
}

impl Grid {
    /// The map `size` texels of `texel` metres across, centred on the 3x3
    /// block nearest `center` (in the sun's view), holding depths from
    /// `reach` metres below `center` to `reach + above` above it.
    pub fn new(center: Vec3, texel: f32, size: usize, (reach, above): (f32, f32)) -> Grid {
        let block = 3.0 * texel as f64;
        let k = |v: f32| (v as f64 / block).round() as i64;
        let half = (size / 2) as i64;
        let origin = [3 * k(center.x) - half, -3 * k(center.y) - half];
        let anchor = origin.map(|o| (o + size as i64 / 2).div_euclid(ANCHOR) * ANCHOR);
        // The range moves in steps of `step`, so it holds the reach either side of any place in a step.
        let step = 2.0 * reach + above;
        let snapped = (center.z / step).round() * step;
        Grid { texel, size, origin, anchor, top: snapped + 0.5 * step + reach + above, depth: 2.0 * step }
    }

    /// The map's middle in the sun's view (x, y).
    pub fn center(&self) -> [f32; 2] {
        let half = self.size as f64 * 0.5;
        let t = self.texel as f64;
        [((self.origin[0] as f64 + half) * t) as f32, (-(self.origin[1] as f64 + half) * t) as f32]
    }

    /// The bottom of the depth range along the sun.
    pub fn bottom(&self) -> f32 {
        self.top - self.depth
    }

    /// World to the drawing's numbers: texels right and down from the
    /// anchor, and depth 0 (top) to 1; `sun_view` is the zone's sun view.
    pub fn drawing(&self, sun_view: &Mat4) -> Mat4 {
        let [s, u, z] = [0, 1, 2].map(|r| sun_view.m[r]);
        let row = |r: [f32; 4], k: f32, add: f32| [r[0] * k, r[1] * k, r[2] * k, r[3] * k + add];
        let inv = 1.0 / self.texel;
        let (ax, ay) = (self.anchor[0] as f32, self.anchor[1] as f32);
        let to = 1.0 / self.depth;
        Mat4 { m: [row(s, inv, -ax), row(u, -inv, -ay), row(z, -to, self.top * to), [0.0, 0.0, 0.0, 1.0]] }
    }

    /// The whole texels from the anchor to the map's top-left (exact).
    pub fn offset(&self) -> [f32; 2] {
        [(self.origin[0] - self.anchor[0]) as f32, (self.origin[1] - self.anchor[1]) as f32]
    }

    /// World to the map's clip space for lookups (x, y -1 to 1 across the
    /// map, z -1 at the top of the depth range to 1 at its bottom).
    pub fn light_vp(&self, sun_view: &Mat4) -> Mat4 {
        let [s, u, z] = [0, 1, 2].map(|r| sun_view.m[r]);
        let (size, t) = (self.size as f64, self.texel as f64);
        let k = (2.0 / (size * t)) as f32;
        let x0 = (-2.0 * self.origin[0] as f64 / size - 1.0) as f32;
        let y0 = (2.0 * self.origin[1] as f64 / size + 1.0) as f32;
        let to = 2.0 / self.depth;
        let row = |r: [f32; 4], k: f32, add: f32| [r[0] * k, r[1] * k, r[2] * k, r[3] * k + add];
        Mat4 { m: [row(s, k, x0), row(u, k, y0), row(z, -to, self.top * to - 1.0), [0.0, 0.0, 0.0, 1.0]] }
    }

    /// The texels (x0, y0, x1, y1 on the grid, half-open) a caster inside
    /// the sphere (`center`, `radius`) can write, with room for rounding.
    pub fn footprint(&self, sun_view: &Mat4, center: Vec3, radius: f32) -> [i64; 4] {
        let q = sun_view.transform_point(center);
        let t = self.texel as f64;
        let (x, y) = (q.x as f64 / t, -(q.y as f64) / t);
        let r = radius as f64 / t * (1.0 + 1e-4) + 2.0;
        [(x - r).floor() as i64, (y - r).floor() as i64, (x + r).ceil() as i64 + 1, (y + r).ceil() as i64 + 1]
    }

    /// Whether drawing is exact everywhere in `rect` (from [`Grid::footprint`]).
    pub fn exact(&self, rect: &[i64; 4]) -> bool {
        let far = |v: i64, a: i64| ((v - a) as f64).abs() < EXACT;
        far(rect[0], self.anchor[0])
            && far(rect[2], self.anchor[0])
            && far(rect[1], self.anchor[1])
            && far(rect[3], self.anchor[1])
    }
}

/// `v` (texels) to the nearest 1/[`SNAP`] of a texel (halves to even, as
/// the card rounds): adding and taking away 1.5 x 2^52 rounds an f64 to a
/// whole number exactly, faster than a call to `round`.
#[inline]
pub fn snap(v: f32) -> f32 {
    const MAGIC: f64 = 6_755_399_441_055_744.0;
    let whole = (v as f64 * SNAP as f64 + MAGIC) - MAGIC;
    (whole * (1.0 / SNAP as f64)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun_view() -> Mat4 {
        Mat4::look_at(Vec3::ZERO, -Vec3::new(0.3, 0.8, 0.5).normalize(), Vec3::UP)
    }

    #[test]
    fn the_map_moves_by_whole_blocks_and_holds_its_depth_range() {
        let a = Grid::new(Vec3::new(10.0, -4.0, 30.0), 0.05, 2048, (20.0, 150.0));
        let b = Grid::new(Vec3::new(10.4, -4.21, 33.0), 0.05, 2048, (20.0, 150.0));
        for k in 0..2 {
            assert_eq!((b.origin[k] - a.origin[k]).rem_euclid(3), 0, "whole blocks");
        }
        assert_eq!((a.top, a.depth), (b.top, b.depth), "the same depth range a step along");
        for z in [30.0 - 20.0, 30.0 + 20.0 + 150.0] {
            assert!(z > a.bottom() && z < a.top);
        }
        let mid = a.center();
        assert!((mid[0] - 10.0).abs() <= 0.075 && (mid[1] + 4.0).abs() <= 0.075, "{mid:?}");
    }

    #[test]
    fn drawing_and_lookup_put_a_point_in_the_same_texel_at_the_same_depth() {
        let v = sun_view();
        let g = Grid::new(Vec3::new(3.0, 1.0, 5.0), 0.04, 1024, (10.0, 100.0));
        let (draw, look) = (g.drawing(&v), g.light_vp(&v));
        for p in [Vec3::new(3.0, 0.0, 1.0), Vec3::new(-5.0, 2.0, 7.0), Vec3::new(9.0, -1.0, -3.0)] {
            let d = draw.transform_point(p);
            let c = look.transform_point(p);
            let n = g.size as f32;
            let off = g.offset();
            assert!(((c.x + 1.0) * 0.5 * n - (d.x - off[0])).abs() < 1e-2, "x");
            assert!(((1.0 - c.y) * 0.5 * n - (d.y - off[1])).abs() < 1e-2, "y");
            assert!((c.z * 0.5 + 0.5 - d.z).abs() < 1e-5, "depth");
        }
    }

    #[test]
    fn a_snapped_corner_moves_by_exactly_the_whole_texels_the_map_moves() {
        let mut seed = 3u32;
        let mut rand = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        for _ in 0..10_000 {
            let v = rand() * 20_000.0;
            let (n1, n2) = ((rand() * 9000.0).round(), (rand() * 9000.0).round());
            assert_eq!((snap(v) - n1) - (snap(v) - n2), n2 - n1, "{v}");
            assert_eq!(((snap(v) - n1) + n1).to_bits(), snap(v).to_bits());
        }
        let g = Grid::new(Vec3::ZERO, 0.05, 2048, (20.0, 150.0));
        assert!(g.exact(&g.footprint(&sun_view(), Vec3::new(5.0, 0.0, 5.0), 3.0)));
        assert!(!g.exact(&g.footprint(&sun_view(), Vec3::new(5000.0, 0.0, 5.0), 3.0)), "far from the anchor");
    }

    #[test]
    fn a_map_moved_by_whole_blocks_holds_the_same_bits_where_the_two_overlap() {
        use crate::mesh::Mesh;
        use crate::render::shadow::ShadowMap;
        use crate::scene::{Material, Object, Scene};
        let mut scene = Scene::default();
        let (cube, ball) = (scene.add_mesh(Mesh::cube(1.0)), scene.add_mesh(Mesh::uv_sphere(0.7, 12, 24)));
        for k in 0..300 {
            let (x, z) = ((k % 20) as f32 * 0.93 - 9.0, (k / 20) as f32 * 1.17 - 8.0);
            let mut o = Object::new(if k % 3 == 0 { ball } else { cube }, Material::matte(Vec3::ONE))
                .at(x, 0.5 + (k % 4) as f32 * 0.6, z)
                .spinning(0.3, 0.7, 0.1);
            o.shadow_opacity = [1.0, 0.5, 0.25][k % 3];
            scene.add(o);
        }
        let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.8)).collect();
        let view = sun_view();
        let base = Grid::new(view.transform_point(Vec3::ZERO), 0.031, 512, (10.0, 40.0));
        let draw = |g: &Grid, threads| {
            let mut map = ShadowMap::new(g.size);
            let add = |l: &mut crate::render::geometry::TriangleList| l.add_scene(&scene, &models, |_| true);
            let cells = |i: usize| (scene.objects[i].shadow_cells(), None);
            map.draw_grid(g.light_vp(&view), (g.drawing(&view), g.offset()), threads, add, cells);
            map.depth
        };
        let first = draw(&base, 3);
        let drawn = first.iter().filter(|d| d.is_finite()).count();
        assert!(drawn > 20_000, "{drawn} texels drawn");
        for (dx, dy, threads) in [(3, 0, 1), (-6, 9, 4), (243, -129, 7)] {
            let moved = Grid { origin: [base.origin[0] + dx, base.origin[1] + dy], ..base };
            let other = draw(&moved, threads);
            let mut same = 0;
            for y in 0..base.size as i64 {
                for x in 0..base.size as i64 {
                    let (mx, my) = (x - dx, y - dy);
                    if (0..base.size as i64).contains(&mx) && (0..base.size as i64).contains(&my) {
                        let (a, b) = (first[(y * 512 + x) as usize], other[(my * 512 + mx) as usize]);
                        assert_eq!(a.to_bits(), b.to_bits(), "moved {dx}, {dy}: texel {x}, {y}");
                        same += a.is_finite() as usize;
                    }
                }
            }
            assert!(same > 5_000, "{same} drawn texels compared");
        }
    }
}
