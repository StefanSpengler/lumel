//! The sun's shadows for one camera: a [`ShadowMap`] per zone, drawn from
//! the matrices `cascades::Zones::plan` works out, and the lookup that picks
//! a point's zone, blends into the next one in its band and fades out at
//! the distance (the module doc of `cascades` says why each step is stable).
//!
//! A zone draws only the casters that can shade a point the camera sees in
//! it (`Zones::casts`, `casters`), which changes no lookup, so this only
//! saves time. Maps are kept between frames and made again only when a
//! zone's size changes; a zone with `shadow-zone-refresh` above 1 keeps
//! its drawn map for later steps (`zone_keep`).

use super::cascades::Zones;
use super::casters::sphere;
use super::lanes::{Vec3x4, F4};
use super::shadow::ShadowMap;
use super::zone_keep::Kept;
use crate::camera::Camera;
use crate::math::{Mat4, Vec3};
use crate::scene::Scene;

pub struct SunShadows {
    maps: Vec<ShadowMap>,
    zones: Zones,
    /// Per object, its bounding sphere this frame (centre, radius), or a
    /// negative radius when it casts no shadow.
    spheres: Vec<(Vec3, f32)>,
    /// What each zone's map was drawn as, for zones that keep it (`zone_keep`).
    kept: Kept,
}

impl Default for SunShadows {
    fn default() -> Self {
        let none = Zones::plan(&Default::default(), &Camera::new(Vec3::ZERO), 1.0);
        // Nothing is drawn yet: every point is past the distance, so lit.
        let zones = Zones { distance: f32::NEG_INFINITY, ..none };
        SunShadows { maps: Vec::new(), zones, spheres: Vec::new(), kept: Kept::default() }
    }
}

impl SunShadows {
    /// Draws every zone of `camera`'s view (a picture `aspect` wide) of
    /// `scene` at `time`; `models` holds each object's model matrix then, in `scene.objects` order.
    pub fn build(
        &mut self,
        scene: &Scene,
        models: &[Mat4],
        (camera, aspect): (&Camera, f32),
        time: f32,
        threads: usize,
    ) {
        self.draw(scene, models, (camera, aspect), time, threads, Zones::casts);
    }

    /// [`SunShadows::build`], each zone drawing the casters `keeps` (zones,
    /// zone, sphere centre, radius) accepts.
    pub(super) fn draw(
        &mut self,
        scene: &Scene,
        models: &[Mat4],
        (camera, aspect): (&Camera, f32),
        time: f32,
        threads: usize,
        keeps: impl Fn(&Zones, usize, Vec3, f32) -> bool,
    ) {
        let mut zones = Zones::plan(&scene.env, camera, aspect);
        let count = zones.count;
        self.maps.truncate(count);
        for (i, c) in zones.cascades[..count].iter().enumerate() {
            if !matches!(self.maps.get(i), Some(m) if m.size() == c.size) {
                // A new map holds nothing: no zone is kept from before it.
                self.kept.forget();
                self.maps.truncate(i);
                self.maps.push(ShadowMap::new(c.size));
            }
        }
        let redraw = self.kept.plan(&mut zones, scene.env.step);
        self.zones = zones;
        self.spheres.clear();
        self.spheres.extend((0..scene.objects.len()).map(|i| sphere(scene, i, time).unwrap_or((Vec3::ZERO, -1.0))));
        let (zones, spheres) = (&self.zones, &self.spheres);
        for (i, map) in self.maps.iter_mut().enumerate().filter(|(i, _)| redraw[*i]) {
            let reaches = |o: usize| spheres[o].1 >= 0.0 && keeps(zones, i, spheres[o].0, spheres[o].1);
            let add = |g: &mut super::geometry::TriangleList| g.add_where(scene, models, reaches);
            let (c, cells) = (&zones.cascades[i], |o: usize| scene.objects[o].shadow_cells());
            map.draw_grid(c.light_vp, (c.grid.drawing(&zones.sun_view), c.grid.offset()), threads, add, cells);
        }
    }

    /// The zones last drawn.
    pub fn zones(&self) -> &Zones {
        &self.zones
    }

    /// Forgets the maps kept for later steps: the next build draws every
    /// zone (another camera's zones are about to be drawn).
    pub fn forget(&mut self) {
        self.kept.forget();
    }

    /// Every texel of every zone's map, as bits.
    #[cfg(test)]
    pub(super) fn map_bits(&self) -> Vec<Vec<u32>> {
        self.maps.iter().take(self.zones.count).map(|m| m.depth_bits()).collect()
    }

    /// Zone `i`'s lookup at `world` with unit normal `n`: 0 shadowed to 1 lit.
    fn lookup(&self, i: usize, world: Vec3, n: Vec3) -> f32 {
        let c = &self.zones.cascades[i];
        let offsets = (c.normal_offset, c.bias);
        if c.widen == 0.0 {
            self.maps[i].sample(world, n, offsets)
        } else {
            self.maps[i].sample_wide(world, n, offsets, c.widen)
        }
    }

    /// How much sun reaches `world` (0 = fully shadowed, 1 = fully lit);
    /// `normal` is the surface's unit normal. Past the distance, lit.
    pub fn sample(&self, world: Vec3, normal: Vec3) -> f32 {
        let depth = self.zones.depth(world);
        let Some((i, next)) = self.zones.pick(depth) else { return 1.0 };
        let mut lit = self.lookup(i, world, normal);
        if next > 0.0 {
            lit = lit + (self.lookup(i + 1, world, normal) - lit) * next;
        }
        self.zones.faded(lit, depth)
    }

    /// [`SunShadows::sample`] for four points at once, bit for bit the same
    /// per lane: four lanes in one zone, outside its band and its fade, with
    /// the 3x3 box take the map's four-lane lookup; any others go one by one.
    pub fn sample4(&self, world: Vec3x4, normal: Vec3x4) -> F4 {
        let z = &self.zones;
        let depths: [f32; 4] = std::array::from_fn(|k| z.depth(world.lane(k)));
        if let Some((i, next)) = z.pick(depths[0]) {
            let c = &z.cascades[i];
            let same = depths.iter().all(|&d| z.pick(d) == Some((i, 0.0)) && d <= z.fade_from);
            if next == 0.0 && same && c.widen == 0.0 {
                return self.maps[i].sample4(world, normal, (c.normal_offset, c.bias));
            }
        }
        F4::new(std::array::from_fn(|k| self.sample(world.lane(k), normal.lane(k))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    /// Boxes from 2 m to 140 m in front of a camera, on a floor that casts nothing.
    fn row_of_boxes() -> (Scene, Vec<Mat4>, Camera) {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(2.0));
        let floor = scene.add_mesh(Mesh::grid(200.0, 8));
        for d in [2.0, 8.0, 20.0, 45.0, 80.0, 140.0] {
            scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, 1.0, -d));
        }
        scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
        let models = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
        (scene, models, Camera::new(Vec3::new(0.0, 3.0, 4.0)))
    }

    #[test]
    fn every_box_out_to_the_distance_casts_a_shadow_and_none_past_it() {
        let (mut scene, models, camera) = row_of_boxes();
        scene.env.sun_dir = Vec3::new(0.0, 1.0, 0.2).normalize();
        let mut sun = SunShadows::default();
        assert_eq!(sun.sample(Vec3::ZERO, Vec3::UP), 1.0, "nothing drawn yet: lit");
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 3);
        // The shadow falls just beyond each box (the sun is a little behind the camera).
        for d in [2.0, 8.0, 20.0, 45.0, 80.0] {
            let under = sun.sample(Vec3::new(0.0, 0.0, -d - 0.5), Vec3::UP);
            assert!(under < 0.15, "{d} m: {under}");
            assert!(sun.sample(Vec3::new(6.0, 0.0, -d), Vec3::UP) > 0.99, "{d} m: beside it is lit");
        }
        // 140 m is past where shadows start fading (135 m): a weaker shadow.
        let far = sun.sample(Vec3::new(0.0, 0.0, -140.5), Vec3::UP);
        assert!(far > 0.15 && far < 0.9, "{far}");
        scene.env.shadow_distance = 60.0;
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 3);
        assert_eq!(sun.sample(Vec3::new(0.0, 0.0, -80.5), Vec3::UP), 1.0, "past the distance");
    }

    #[test]
    fn maps_are_the_same_bits_for_any_thread_count() {
        let (mut scene, _, camera) = row_of_boxes();
        scene.env.shadow_resolution = 512;
        let ball = scene.add_mesh(Mesh::uv_sphere(0.6, 16, 32));
        for k in 0..120 {
            let (x, y, z) = ((k % 12) as f32 * 1.5 - 9.0, 1.0 + (k % 3) as f32, -(k / 12) as f32 * 6.0 - 2.0);
            let mut o = Object::new(ball, Material::matte(Vec3::ONE)).at(x, y, z).spinning(0.2, 1.0, 0.0);
            o.shadow_opacity = if k % 5 == 0 { 0.5 } else { 1.0 };
            scene.add(o);
        }
        let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(0.4)).collect();
        let bits = |threads| {
            let mut sun = SunShadows::default();
            sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.4, threads);
            sun.map_bits()
        };
        let one = bits(1);
        let drawn = one.iter().flatten().filter(|&&d| d != f32::INFINITY.to_bits()).count();
        assert!(one.len() == 4 && drawn > 10_000, "{drawn} texels drawn");
        for threads in [3, 7, 16] {
            assert!(bits(threads) == one, "{threads} threads");
        }
    }

    #[test]
    fn a_shadow_on_still_ground_stays_put_while_the_camera_moves_and_turns() {
        // Points along the edges of the near boxes' shadows: a map that moved
        // by part of a texel would change how much of each is lit (shimmer),
        // and so would a lighter shadow's 3x3 pattern sliding against the world.
        for opacity in [1.0, 0.5, 1.0 / 3.0] {
            stays_put(opacity);
        }
    }

    fn stays_put(opacity: f32) {
        let (mut scene, models, _) = row_of_boxes();
        scene.env.sun_dir = Vec3::new(0.3, 1.0, 0.2).normalize();
        scene.objects.iter_mut().for_each(|o| o.shadow_opacity = opacity);
        let points: Vec<Vec3> = (0..1000)
            .map(|k| Vec3::new(-1.6 + (k % 40) as f32 * 0.0801, 0.0, -2.3 - (k / 40) as f32 * 0.131))
            .collect();
        let mut sun = SunShadows::default();
        let mut first: Vec<Option<(usize, f32)>> = vec![None; points.len()];
        let (mut compared, mut edges) = (0, 0);
        for step in 0..60 {
            let s = step as f32;
            let mut camera = Camera::new(Vec3::new(s * 0.0137, 3.0 + s * 0.0071, 4.0 - s * 0.0213));
            camera.rotate(s * 0.0029, -0.3 + s * 0.0011);
            sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
            let z = sun.zones();
            for (p, seen) in points.iter().zip(&mut first) {
                let depth = z.depth(*p);
                let Some((zone, 0.0)) = z.pick(depth).filter(|_| depth <= z.fade_from) else { continue };
                let lit = sun.sample(*p, Vec3::UP);
                match seen {
                    Some((was_zone, was)) if *was_zone == zone => {
                        assert!((lit - *was).abs() < 1e-3, "{opacity}, step {step}: {p:?} went {was} -> {lit}");
                        compared += 1;
                    }
                    _ => *seen = Some((zone, lit)),
                }
                edges += (lit > 0.05 && lit < 0.95) as usize;
            }
        }
        assert!(compared > 10_000 && edges > 500, "{compared} compared, {edges} on soft edges");
    }

    #[test]
    fn four_lanes_match_one_at_a_time_in_bands_fades_and_wide_zones() {
        let (mut scene, models, camera) = row_of_boxes();
        scene.env.shadow_softness = 0.15; // the near zones widen their filter
        let mut sun = SunShadows::default();
        sun.build(&scene, &models, (&camera, 16.0 / 9.0), 0.0, 2);
        let mut seed = 7u32;
        let mut rand = move |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (seed >> 8) as f32 / (1 << 24) as f32
        };
        let n = Vec3::new(0.1, 0.95, 0.2).normalize();
        for _ in 0..3000 {
            // Four points close together (one quad), anywhere from 0 to 160 m.
            let d = rand(0.0, 160.0);
            let points: [Vec3; 4] = std::array::from_fn(|_| Vec3::new(rand(-3.0, 3.0), 0.0, -d + rand(-0.3, 0.3)));
            let four = sun.sample4(Vec3x4::new(points), Vec3x4::splat(n)).to_array();
            for (k, p) in points.iter().enumerate() {
                assert_eq!(four[k].to_bits(), sun.sample(*p, n).to_bits(), "at {p:?}");
            }
        }
    }
}
