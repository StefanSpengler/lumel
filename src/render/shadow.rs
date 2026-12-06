//! Sun shadows with a shadow map: draw the scene's depth as seen from the sun
//! (parallel rays, depth only), then for a lit pixel check whether something
//! nearer to the sun covers it. Lookups read 4x4 texels weighted like a 3x3
//! box, which gives soft edges.
//!
//! The sun's view is a box around `Environment::shadow_center`: `shadow_radius`
//! to each side, and depth from `LIGHT_DISTANCE` radii towards the sun to
//! `DEPTH_RANGE - LIGHT_DISTANCE` radii away from it. Casters outside the box
//! cast no shadow.

use super::geometry::{Cull, TriangleList};
use super::parallel;
use super::raster;
use super::target::split_bands;
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::Scene;

/// Side length of the shadow map in pixels.
pub const SHADOW_MAP_SIZE: usize = 2048;
/// Lookups start this far (world units) off the surface, so surfaces don't shadow themselves.
const NORMAL_OFFSET: f32 = 0.05;
/// Depth tolerance in world units, for the same reason.
const DEPTH_BIAS: f32 = 0.03;
/// The sun's eye sits this many shadow radii from the centre, towards the sun.
const LIGHT_DISTANCE: f32 = 2.0;
/// Depth covered by the map, in shadow radii, measured from the sun's eye.
const DEPTH_RANGE: f32 = 4.0;

pub struct ShadowMap {
    size: usize,
    depth: Vec<f32>,
    /// World to shadow-map clip space.
    light_vp: Mat4,
    /// `DEPTH_BIAS` converted to depth-buffer units.
    bias: f32,
    geometry: TriangleList,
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
        }
    }

    /// Renders the depth of every shadow-casting object as seen from the sun.
    /// `models` holds each object's model matrix, in `scene.objects` order.
    pub fn build(&mut self, scene: &Scene, models: &[Mat4], threads: usize) {
        let env = &scene.env;
        let (r, range) = (env.shadow_radius, env.shadow_radius * DEPTH_RANGE);
        let eye = env.shadow_center + env.sun_dir * (r * LIGHT_DISTANCE);
        let up = if env.sun_dir.y.abs() > 0.99 { Vec3::new(0.0, 0.0, -1.0) } else { Vec3::UP };
        self.light_vp = Mat4::orthographic(-r, r, -r, r, 0.0, range) * Mat4::look_at(eye, env.shadow_center, up);
        self.bias = DEPTH_BIAS / range;

        self.geometry.begin(self.light_vp, self.size, self.size, Cull::Off);
        self.geometry.add_scene(scene, models, |object| object.casts_shadow);

        let triangles = &self.geometry.triangles;
        let bands = split_bands(self.size, self.size, None, &mut self.depth, threads);
        parallel::run_each(bands, threads, |mut band| {
            band.depth.fill(f32::INFINITY);
            for t in triangles {
                raster::fill(&mut band, t, |_| 0);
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
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        let (wx, wy) = ([1.0 - tx, 1.0, 1.0, tx], [1.0 - ty, 1.0, 1.0, ty]);
        let (x0, y0, last) = (fx.floor() as isize - 1, fy.floor() as isize - 1, self.size as isize - 1);
        let mut lit = 0.0;
        for (j, weight_y) in wy.iter().enumerate() {
            let y = (y0 + j as isize).clamp(0, last) as usize;
            for (i, weight_x) in wx.iter().enumerate() {
                let x = (x0 + i as isize).clamp(0, last) as usize;
                if depth - self.bias <= self.depth[y * self.size + x] {
                    lit += weight_x * weight_y;
                }
            }
        }
        lit / 9.0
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

    #[test]
    fn same_map_for_any_thread_count() {
        let (scene, models) = box_over_floor();
        let (mut one, mut many) = (ShadowMap::new(128), ShadowMap::new(128));
        one.build(&scene, &models, 1);
        many.build(&scene, &models, 5);
        assert_eq!(one.depth, many.depth);
    }
}
