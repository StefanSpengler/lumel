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

fn sky_of(env: &Environment) -> SkyLight {
    SkyLight::of(env)
}

fn ctx<'a>(env: &'a Environment, sky: &'a SkyLight, eye: Vec3) -> ShadeContext<'a> {
    ShadeContext { env, sky, eye, shadow: None, parallel: None, lights: None, screen: None, fog: None, bounce: None }
}

#[test]
fn surface_facing_the_sun_is_brighter_than_one_facing_away() {
    let env = Environment { fog_density: 0.0, ..Default::default() };
    let sky = sky_of(&env);
    let c = ctx(&env, &sky, Vec3::new(0.0, 5.0, 5.0));
    let mat = Material::matte(Vec3::splat(0.5));
    let lit = shade(&c, &mat, &Fragment { world: Vec3::ZERO, normal: env.sun_dir });
    let dark = shade(&c, &mat, &Fragment { world: Vec3::ZERO, normal: -env.sun_dir });
    assert!(brightness(lit) > 3.0 * brightness(dark), "{lit:?} vs {dark:?}");
    assert!(brightness(dark) > 0.0, "fill light keeps shadows from going black");
}

#[test]
fn fog_turns_far_surfaces_into_sky() {
    let env = Environment { fog_density: 1.0, ..Default::default() };
    let sky = sky_of(&env);
    let c = shade(&ctx(&env, &sky, Vec3::new(0.0, 0.0, 100.0)), &Material::matte(Vec3::ZERO), &frag_at_origin());
    let haze = super::sky::haze_color(&env, Vec3::new(0.0, 0.0, -1.0));
    assert!((c - haze).length() < 1e-3, "{c:?} vs {haze:?}");
}

#[test]
fn an_orthographic_view_fogs_by_the_distance_from_its_plane() {
    // A camera far off to the side but looking down -z from z = 2: only 2 m of fog.
    let env = Environment { fog_density: 0.2, ..Default::default() };
    let sky = sky_of(&env);
    let parallel = Some(Vec3::new(0.0, 0.0, -1.0));
    let side = ShadeContext { parallel, ..ctx(&env, &sky, Vec3::new(40.0, 0.0, 2.0)) };
    let near = ShadeContext { parallel: None, eye: Vec3::new(0.0, 0.0, 2.0), ..side };
    let mat = Material::matte(Vec3::splat(0.5));
    assert_eq!(side.eye_offset(Vec3::ZERO), Vec3::new(0.0, 0.0, 2.0));
    let (a, b) = (shade(&side, &mat, &frag_at_origin()), shade(&near, &mat, &frag_at_origin()));
    assert!((a - b).length() < 1e-5, "the same as a camera straight in front: {a:?} vs {b:?}");
}

#[test]
fn four_pixels_at_once_match_one_at_a_time() {
    let mut scene = crate::demo::build_scene(None);
    // Every kind of finish: metals, mirrors, rough, glowing.
    let extra = scene.objects[0].clone();
    for (k, (metal, rough, glow)) in
        [(1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 0.05, 2.0), (0.4, 0.6, 0.0)].iter().enumerate()
    {
        let mut o = extra.clone().named(&format!("finish {k}"));
        o.material = o.material.with(|f| {
            (f.metallic, f.roughness, f.reflectance) = (*metal, *rough, 0.9);
            (f.emissive, f.emissive_brightness) = (Vec3::new(1.0, 0.4, 0.1), *glow);
        });
        scene.objects.push(o);
    }
    let sky = SkyLight::of(&scene.env);
    let models: Vec<_> = scene.objects.iter().map(|o| o.model_matrix(1.0)).collect();
    let mut map = SunShadows::default();
    let eye = Vec3::new(0.5, 3.2, 9.5);
    map.build(&scene, &models, (&Camera::new(eye).looking_at(Vec3::ZERO), 16.0 / 9.0), 1.0, 4);
    let mut seed = 5u32;
    let mut rand = move |lo: f32, hi: f32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (hi - lo) * (seed >> 8) as f32 / (1 << 24) as f32
    };
    let mut compared = 0;
    let down = Some(Vec3::new(0.1, -0.9, -0.3).normalize());
    // Point lights and spots all over the random points' box.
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
        let ctx = ShadeContext {
            env: &scene.env,
            sky: &sky,
            eye,
            shadow,
            parallel,
            lights,
            screen: None,
            fog: None,
            bounce: None,
        };
        // Every material of the demo, including the checkered floor and the mirrors.
        for object in &scene.objects {
            let row = MaterialRow::of(&object.material);
            for _ in 0..60 {
                let frags: [Fragment; 4] = std::array::from_fn(|_| Fragment {
                    world: Vec3::new(rand(-15.0, 15.0), rand(-0.5, 5.0), rand(-15.0, 15.0)),
                    normal: Vec3::new(rand(-1.0, 1.0), rand(-1.0, 1.0), rand(-1.0, 1.0)) * rand(0.5, 2.0),
                });
                let world = Vec3x4::new(frags.each_ref().map(|f| f.world));
                let normal = Vec3x4::new(frags.each_ref().map(|f| f.normal));
                let albedo = super::super::surface::albedo4(&object.material, world);
                let four = shade4(&ctx, &row, world, normal, &Surf4::plain(&row, albedo));
                let one = frags.each_ref().map(|f| shade(&ctx, &object.material, f));
                // Same bits, except that a zero may come out with the other sign
                // (`max(-0.0, 0.0)` may give either), which no pixel can show.
                let same = |a: f32, b: f32| a.to_bits() == b.to_bits() || (a == 0.0 && b == 0.0);
                for (i, c) in one.iter().enumerate() {
                    let l = four.lane(i);
                    assert!(same(l.x, c.x) && same(l.y, c.y) && same(l.z, c.z), "{}: {l:?} vs {c:?}", object.name);
                }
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
    let sky = sky_of(&scene.env);
    let mut grid = LightGrid::default();
    grid.build(&lights::placed(&scene, 0.0), &Camera::new(eye).looking_at(Vec3::ZERO), 1.0);
    let dark = ctx(&scene.env, &sky, eye);
    let none = SpotShadows::default();
    let lit = ShadeContext { lights: Some((&grid, &none)), ..dark };
    let mat = Material::matte(Vec3::splat(0.5));
    let under = frag_at_origin();
    assert!(brightness(shade(&lit, &mat, &under)) > brightness(shade(&dark, &mat, &under)) + 1.0);
    let far = Fragment { world: Vec3::new(6.0, 0.0, 0.0), normal: Vec3::UP };
    assert_eq!(shade(&lit, &mat, &far), shade(&dark, &mat, &far), "out of range: not one bit changes");
}

#[test]
fn a_smooth_white_metal_mirrors_the_sky() {
    let env = Environment { fog_density: 0.0, sun_color: Vec3::ZERO, ..Default::default() };
    let sky = sky_of(&env);
    let mirror = Material::matte(Vec3::ONE).metal(0.0);
    let c = shade(&ctx(&env, &sky, Vec3::new(0.0, 1.0, 0.0)), &mirror, &frag_at_origin());
    let straight_up = super::sky::haze_color(&env, Vec3::UP);
    // Roughness is kept at 0.045 (α 0.002): within a percent of the sky itself.
    assert!((c - straight_up).length() < 0.01 * straight_up.length(), "{c:?} vs {straight_up:?}");
}

#[test]
fn metals_are_never_black_and_take_their_color_from_what_they_reflect() {
    let blue = Environment { fog_density: 0.0, ..Default::default() };
    // A gray sky all round, so what the metal adds is its own color.
    let g = Vec3::splat(0.5);
    let gray = Environment { zenith: g, horizon: g, ground_bounce: g, ..blue };
    let gold = Vec3::new(1.0, 0.71, 0.29);
    for env in [blue, gray] {
        let sky = sky_of(&env);
        for roughness in [0.05, 0.3, 0.6, 1.0] {
            let metal = Material::matte(gold).metal(roughness);
            for normal in [Vec3::UP, Vec3::new(1.0, 0.2, 0.0), Vec3::new(0.0, -0.3, 1.0)] {
                let frag = Fragment { world: Vec3::ZERO, normal };
                let c = shade(&ctx(&env, &sky, Vec3::new(0.0, 2.0, 6.0)), &metal, &frag);
                assert!(brightness(c) > 0.15, "roughness {roughness}, normal {normal:?}: {c:?}");
                if env.zenith == g {
                    assert!(c.x > c.y && c.y > c.z, "gold reflects gold: {c:?}");
                }
            }
        }
    }
}

#[test]
fn a_glowing_surface_adds_its_light_however_it_is_lit() {
    let env = Environment { fog_density: 0.0, ..Default::default() };
    let sky = sky_of(&env);
    let plain = Material::matte(Vec3::splat(0.2));
    let glowing = plain.clone().with(|f| (f.emissive, f.emissive_brightness) = (Vec3::new(1.0, 0.5, 0.25), 8.0));
    let c = ctx(&env, &sky, Vec3::new(0.0, 3.0, 3.0));
    let added = shade(&c, &glowing, &frag_at_origin()) - shade(&c, &plain, &frag_at_origin());
    assert!((added - Vec3::new(8.0, 4.0, 2.0)).length() < 1e-4, "{added:?}");
}

#[test]
fn a_smoother_surface_has_a_smaller_brighter_highlight() {
    // Looking straight down the sun's mirror direction off a floor.
    let env = Environment { fog_density: 0.0, ..Default::default() };
    let sky = sky_of(&env);
    let mirror_eye = Vec3::new(-env.sun_dir.x, env.sun_dir.y, -env.sun_dir.z) * 5.0;
    let peak = |r: f32| {
        let m = Material::matte(Vec3::splat(0.1)).with(|f| f.roughness = r);
        brightness(shade(&ctx(&env, &sky, mirror_eye), &m, &frag_at_origin()))
    };
    assert!(peak(0.1) > peak(0.3) && peak(0.3) > peak(0.7), "{} {} {}", peak(0.1), peak(0.3), peak(0.7));
    // Away from the mirror direction the rough one is the brighter.
    let aside = |r: f32| {
        let m = Material::matte(Vec3::splat(0.1)).with(|f| f.roughness = r);
        let eye = Vec3::new(env.sun_dir.x, 0.8, env.sun_dir.z) * 5.0;
        brightness(shade(&ctx(&env, &sky, eye), &m, &frag_at_origin()))
    };
    assert!(aside(0.7) > aside(0.1));
}
