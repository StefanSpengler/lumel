//! Lighting for visible pixels. Pure function of its inputs:
//! sky and ground fill light, sun light (with shadow), the sun's highlight,
//! the point lights and spotlights of the pixel's cluster (`lights`,
//! `clusters`), a sky reflection that grows at grazing angles, then distance fog.
//! Returns linear HDR color; `color` makes it displayable.
//!
//! The renderer runs [`shade4`], four pixels at once. `shade` (tests only)
//! is the same math for one pixel, written plainly; tests hold `shade4` to
//! it bit for bit, so change both together.

use super::clusters::LightGrid;
use super::lanes::{Vec3x4, F4};
#[cfg(test)]
use super::raster::Fragment;
use super::shadow::ShadowMap;
use super::sky;
use super::spot_shadows::SpotShadows;
use crate::math::Vec3;
use crate::scene::{Environment, Material};

/// Everything shading needs besides the material and the pixel itself.
#[derive(Clone, Copy)]
pub struct ShadeContext<'a> {
    pub env: &'a Environment,
    /// Camera position.
    pub eye: Vec3,
    /// `None` when shadows are off.
    pub shadow: Option<&'a ShadowMap>,
    /// The view's point lights and spotlights, and the shadowed spots'
    /// tiles; `None` when the scene has none.
    pub lights: Option<(&'a LightGrid, &'a SpotShadows)>,
    /// An orthographic camera's unit forward (`Camera::parallel`): every
    /// pixel then looks along it from the camera's plane, so the way to the
    /// eye is `eye - world` cut down to its part along `forward`.
    pub parallel: Option<Vec3>,
}

impl ShadeContext<'_> {
    /// From a surface point to where its pixel looks from (see `parallel`).
    pub fn eye_offset(&self, world: Vec3) -> Vec3 {
        let to_eye = self.eye - world;
        match self.parallel {
            None => to_eye,
            Some(f) => f * to_eye.dot(f),
        }
    }
}

#[cfg(test)]
pub fn shade(ctx: &ShadeContext, mat: &Material, frag: &Fragment) -> Vec3 {
    let env = ctx.env;
    let n = frag.normal.normalize();
    let to_eye = ctx.eye_offset(frag.world);
    let dist = to_eye.length().max(1e-6);
    let v = to_eye * (1.0 / dist);

    // Sun: diffuse light, blocked by shadows.
    let n_dot_l = n.dot(env.sun_dir).max(0.0);
    let sun = if n_dot_l > 0.0 { ctx.shadow.map_or(1.0, |s| s.sample(frag.world, n)) } else { 0.0 };

    // Fill light: sky color from above, bounced ground color from below.
    let fill = env.ground_bounce.lerp(env.sky_ambient(), n.y * 0.5 + 0.5) * env.ambient;
    let albedo = mat.albedo_at(frag.world);
    let diffuse = albedo * (fill + env.sun_color * (n_dot_l * sun));

    // Sun highlight (Blinn-Phong).
    let half = (env.sun_dir + v).normalize();
    let highlight = env.sun_color * (n.dot(half).max(0.0).powf(mat.shininess) * mat.specular * sun);

    // Point lights and spotlights, in their cluster's order.
    let mut color = diffuse + highlight;
    if let Some((grid, spots)) = ctx.lights {
        let (light, shine) = grid.shade(frag.world, n, v, mat, spots);
        color = color + albedo * light + shine;
    }

    // Sky reflection, stronger at grazing angles (Schlick's Fresnel).
    if mat.reflectivity > 0.0 {
        let grazing = (1.0 - n.dot(v).max(0.0)).powi(5);
        let fresnel = mat.reflectivity + (1.0 - mat.reflectivity) * grazing;
        color = color * (1.0 - fresnel) + sky::sky_color(env, (-v).reflect(n)) * env.sky_reflect * fresnel;
    }

    // Distance fog fades into the sky behind the surface.
    let fog = 1.0 - (-dist * env.fog_density).exp();
    color.lerp(sky::haze_color(env, -v), fog)
}

/// Lights four pixels of one material at once: their world positions,
/// interpolated (not normalized) normals and base colors (`surface`) in,
/// linear HDR colors out.
pub fn shade4(ctx: &ShadeContext, mat: &Material, world: Vec3x4, normal: Vec3x4, albedo: Vec3x4) -> Vec3x4 {
    let env = ctx.env;
    let n = normal.normalize();
    let to_eye = Vec3x4::splat(ctx.eye) - world;
    let to_eye = match ctx.parallel {
        None => to_eye,
        Some(f) => Vec3x4::splat(f) * to_eye.dot(Vec3x4::splat(f)),
    };
    let dist = to_eye.length().max(F4::splat(1e-6));
    let v = to_eye * (F4::splat(1.0) / dist);

    let sun_dir = Vec3x4::splat(env.sun_dir);
    let n_dot_l = n.dot(sun_dir).max(F4::splat(0.0));
    // Lanes facing away get no sun; the shadow map is only read if some lane faces it.
    let (zero, facing) = (F4::splat(0.0), n_dot_l.gt(F4::splat(0.0)));
    let sun = match ctx.shadow {
        Some(map) if n_dot_l.to_array().iter().any(|&l| l > 0.0) => facing.select(map.sample4(world, n), zero),
        _ => facing.select(F4::splat(1.0), zero),
    };

    let ambient =
        Vec3x4::splat(env.ground_bounce).lerp(Vec3x4::splat(env.sky_ambient()), n.y * F4::splat(0.5) + F4::splat(0.5));
    let fill = ambient * Vec3x4::splat(env.ambient);
    let sun_color = Vec3x4::splat(env.sun_color);
    let diffuse = albedo * (fill + sun_color * (n_dot_l * sun));

    let half = (sun_dir + v).normalize();
    let spot = n.dot(half).max(F4::splat(0.0)).map(|x| x.powf(mat.shininess));
    let highlight = sun_color * (spot * F4::splat(mat.specular) * sun);
    let mut color = diffuse + highlight;
    if let Some((grid, spots)) = ctx.lights {
        // Each pixel its own cluster's lights, one at a time (as `shade`).
        let each = std::array::from_fn(|k| grid.shade(world.lane(k), n.lane(k), v.lane(k), mat, spots));
        let (light, shine) = (Vec3x4::new(each.map(|e| e.0)), Vec3x4::new(each.map(|e| e.1)));
        color = color + albedo * light + shine;
    }

    if mat.reflectivity > 0.0 {
        let one = F4::splat(1.0);
        let x = one - n.dot(v).max(F4::splat(0.0));
        let grazing = x * ((x * x) * (x * x)); // powi(5) as the compiler expands it
        let fresnel = F4::splat(mat.reflectivity) + F4::splat(1.0 - mat.reflectivity) * grazing;
        // Vec3::reflect: d - n * (2 * d.dot(n)), with d = -v.
        let d = -v;
        let mirrored = d - n * (F4::splat(2.0) * d.dot(n));
        color = color * (one - fresnel) + sky::sky_color4(env, mirrored) * Vec3x4::splat(env.sky_reflect) * fresnel;
    }

    let fog = F4::splat(1.0) - (-dist * F4::splat(env.fog_density)).map(f32::exp);
    color.lerp(sky::haze_color4(env, -v), fog)
}

#[cfg(test)]
mod tests {
    use super::super::lights;
    use super::*;
    use crate::camera::Camera;
    use crate::scene::{Light, Scene};

    fn brightness(c: Vec3) -> f32 {
        c.x + c.y + c.z
    }

    fn frag_at_origin() -> Fragment {
        Fragment { world: Vec3::ZERO, normal: Vec3::UP }
    }

    #[test]
    fn surface_facing_the_sun_is_brighter_than_one_facing_away() {
        let env = Environment { fog_density: 0.0, ..Default::default() };
        let ctx = ShadeContext { env: &env, eye: Vec3::new(0.0, 5.0, 5.0), shadow: None, parallel: None, lights: None };
        let mat = Material::matte(Vec3::splat(0.5));
        let lit = shade(&ctx, &mat, &Fragment { world: Vec3::ZERO, normal: env.sun_dir });
        let dark = shade(&ctx, &mat, &Fragment { world: Vec3::ZERO, normal: -env.sun_dir });
        assert!(brightness(lit) > 3.0 * brightness(dark), "{lit:?} vs {dark:?}");
        assert!(brightness(dark) > 0.0, "fill light keeps shadows from going black");
    }

    #[test]
    fn fog_turns_far_surfaces_into_sky() {
        let env = Environment { fog_density: 1.0, ..Default::default() };
        let ctx =
            ShadeContext { env: &env, eye: Vec3::new(0.0, 0.0, 100.0), shadow: None, parallel: None, lights: None };
        let c = shade(&ctx, &Material::matte(Vec3::ZERO), &frag_at_origin());
        let sky = sky::haze_color(&env, Vec3::new(0.0, 0.0, -1.0));
        assert!((c - sky).length() < 1e-3, "{c:?} vs {sky:?}");
    }

    #[test]
    fn an_orthographic_view_fogs_by_the_distance_from_its_plane() {
        // A camera far off to the side but looking down -z from z = 2: only 2 m of fog.
        let env = Environment { fog_density: 0.2, ..Default::default() };
        let parallel = Some(Vec3::new(0.0, 0.0, -1.0));
        let side = ShadeContext { env: &env, eye: Vec3::new(40.0, 0.0, 2.0), shadow: None, parallel, lights: None };
        let near = ShadeContext { parallel: None, eye: Vec3::new(0.0, 0.0, 2.0), ..side };
        let mat = Material::matte(Vec3::splat(0.5));
        assert_eq!(side.eye_offset(Vec3::ZERO), Vec3::new(0.0, 0.0, 2.0));
        let (a, b) = (shade(&side, &mat, &frag_at_origin()), shade(&near, &mat, &frag_at_origin()));
        assert!((a - b).length() < 1e-5, "the same as a camera straight in front: {a:?} vs {b:?}");
    }

    #[test]
    fn four_pixels_at_once_match_one_at_a_time() {
        use crate::render::color;
        let scene = crate::demo::build_scene(None);
        let models: Vec<_> = scene.objects.iter().map(|o| o.model_matrix(1.0)).collect();
        let mut map = ShadowMap::new(512);
        map.build(&scene, &models, 4);
        let mut seed = 5u32;
        let mut rand = move |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut compared = 0;
        let down = Some(Vec3::new(0.1, -0.9, -0.3).normalize());
        // Point lights and spots all over the random points' box.
        let eye = Vec3::new(0.5, 3.2, 9.5);
        let mut lit = scene.clone();
        for i in 0..40 {
            let at = Vec3::new(rand(-15.0, 15.0), rand(0.0, 4.0), rand(-15.0, 15.0));
            let mut l = if i % 2 == 0 { Light::point(at) } else { Light::spot(at, Vec3::new(0.2, -1.0, 0.1)) };
            (l.range, l.color) = (rand(2.0, 12.0), Vec3::new(1.0, rand(0.2, 1.0), 0.5));
            l.shadows = i % 4 == 1; // ten shadowed spots: the first eight get tiles
            lit.lights.push(l);
        }
        let (mut grid, mut spots) = (LightGrid::default(), SpotShadows::default());
        let mut lamps = lights::placed(&lit, 1.0);
        let models: Vec<_> = lit.objects.iter().map(|o| o.model_matrix(1.0)).collect();
        spots.update(&lit, 1.0, &models, &mut lamps, 2);
        assert_eq!(spots.redrawn, 8);
        grid.build(&lamps, &Camera::new(eye).looking_at(Vec3::ZERO), 16.0 / 9.0);
        let with_lights = Some((&grid, &spots));
        let cases =
            [(Some(&map), None, None), (None, None, None), (Some(&map), down, None), (Some(&map), None, with_lights)];
        for (shadow, parallel, lights) in cases {
            let ctx = ShadeContext { env: &scene.env, eye, shadow, parallel, lights };
            // Every material of the demo, including the checkered floor and the mirrors.
            for object in &scene.objects {
                for _ in 0..60 {
                    let frags: [Fragment; 4] = std::array::from_fn(|_| Fragment {
                        world: Vec3::new(rand(-15.0, 15.0), rand(-0.5, 5.0), rand(-15.0, 15.0)),
                        normal: Vec3::new(rand(-1.0, 1.0), rand(-1.0, 1.0), rand(-1.0, 1.0)) * rand(0.5, 2.0),
                    });
                    let world = Vec3x4::new(frags.each_ref().map(|f| f.world));
                    let normal = Vec3x4::new(frags.each_ref().map(|f| f.normal));
                    let albedo = super::super::surface::albedo4(&object.material, world);
                    let four = shade4(&ctx, &object.material, world, normal, albedo);
                    let one = frags.each_ref().map(|f| shade(&ctx, &object.material, f));
                    // Same bits, except that a zero may come out with the other sign
                    // (`max(-0.0, 0.0)` may give either), which no pixel can show.
                    let same = |a: f32, b: f32| a.to_bits() == b.to_bits() || (a == 0.0 && b == 0.0);
                    for (i, c) in one.iter().enumerate() {
                        let l = four.lane(i);
                        assert!(same(l.x, c.x) && same(l.y, c.y) && same(l.z, c.z), "{}: {l:?} vs {c:?}", object.name);
                    }
                    assert_eq!(color::encode4(four), one.map(color::encode), "{}", object.name);
                    compared += 4;
                }
            }
        }
        assert!(compared > 5000);
    }

    #[test]
    fn a_light_brightens_what_it_reaches_and_nothing_else() {
        let mut scene = Scene::default();
        scene.env.fog_density = 0.0;
        scene.lights.push(Light { range: 5.0, ..Light::point(Vec3::new(0.0, 2.0, 0.0)) });
        let eye = Vec3::new(0.0, 5.0, 8.0);
        let mut grid = LightGrid::default();
        grid.build(&lights::placed(&scene, 0.0), &Camera::new(eye).looking_at(Vec3::ZERO), 1.0);
        let dark = ShadeContext { env: &scene.env, eye, shadow: None, parallel: None, lights: None };
        let none = SpotShadows::default();
        let lit = ShadeContext { lights: Some((&grid, &none)), ..dark };
        let mat = Material::matte(Vec3::splat(0.5));
        let under = frag_at_origin();
        assert!(brightness(shade(&lit, &mat, &under)) > brightness(shade(&dark, &mat, &under)) + 1.0);
        let far = Fragment { world: Vec3::new(6.0, 0.0, 0.0), normal: Vec3::UP };
        assert_eq!(shade(&lit, &mat, &far), shade(&dark, &mat, &far), "out of range: not one bit changes");
    }

    #[test]
    fn mirror_shows_the_sky() {
        let env = Environment { fog_density: 0.0, ..Default::default() };
        let ctx = ShadeContext { env: &env, eye: Vec3::new(0.0, 1.0, 0.0), shadow: None, parallel: None, lights: None };
        let mirror = Material::matte(Vec3::ZERO).reflective(1.0);
        let c = shade(&ctx, &mirror, &frag_at_origin());
        let straight_up = sky::sky_color(&env, Vec3::UP);
        assert!((c - straight_up).length() < 1e-3, "{c:?} vs {straight_up:?}");
    }
}
