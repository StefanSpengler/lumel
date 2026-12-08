//! The shadow cache on the graphics card (`gpu::sun_layer`): frame after
//! frame, with the camera moving the zones' maps, casters moving, stopping,
//! added and removed, the sun turning, settings changing and another scene
//! loaded, a renderer drawing still casters from its layers gives the
//! pixels of one with the cache off, and matches the CPU's.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Material, Object, Scene};

const W: usize = 320;
const H: usize = 180;
const STEPS: usize = 60;
/// Where the movers start in the city's objects.
const MOVERS: usize = 1;

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

fn open(view: View, software: bool) -> GpuRenderer {
    GpuRenderer::headless(W, H, settings(view), GpuOptions { software, debug: false }).expect("a device opens")
}

/// Boxes of many sizes over a floor (small maps, so the camera crosses many
/// texels a step), some with a lighter shadow, and spinning balls.
fn city(seed: u32) -> Scene {
    let mut scene = Scene::default();
    scene.env.shadow_resolution = 512;
    let cube = scene.add_mesh(Mesh::cube(1.0));
    let ball = scene.add_mesh(Mesh::uv_sphere(0.6, 8, 12));
    let floor = scene.add_mesh(Mesh::grid(400.0, 4));
    scene.add(Object::new(floor, Material::matte(Vec3::ONE)).no_shadow());
    let mut s = seed;
    let mut rand = move |lo: f32, hi: f32| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (hi - lo) * (s >> 8) as f32 / (1 << 24) as f32
    };
    for k in 0..300 {
        let (x, z) = (rand(-60.0, 60.0), rand(-120.0, 20.0));
        let mut o = Object::new(cube, Material::matte(Vec3::ONE)).at(x, rand(0.5, 6.0), z);
        o.scale = Vec3::new(rand(0.5, 4.0), rand(1.0, 12.0), rand(0.5, 4.0));
        o.shadow_opacity = if k % 7 == 0 { 0.5 } else { 1.0 };
        scene.add(o);
    }
    for _ in 0..12 {
        let o = Object::new(ball, Material::matte(Vec3::ONE)).at(rand(-20.0, 20.0), 2.0, rand(-40.0, 0.0));
        scene.add(o.spinning(0.3, 1.0, 0.2));
    }
    scene
}

/// Changes `scene` for step `step` and gives its camera.
fn story(step: usize, scene: &mut Scene) -> Camera {
    // Ten boxes move on steps 10-16 and 34-37 and stop where they are.
    for k in 0..10 {
        if (10..=16).contains(&step) || (34..=37).contains(&step) {
            let o = &mut scene.objects[MOVERS + k];
            o.position.x += 0.37 * (k as f32 - 4.5);
            o.position.z -= 0.21;
        }
    }
    let cube = scene.objects[MOVERS].mesh;
    match step {
        20 => {
            for k in 0..5 {
                scene.add(Object::new(cube, Material::matte(Vec3::ONE)).at(k as f32 * 3.0, 2.0, -10.0));
            }
        }
        27 => drop(scene.objects.remove(50)),
        30 => scene.env.sun_dir = Vec3::new(0.2, 0.9, -0.3).normalize(),
        40 => scene.env.shadow_min_caster = [0.0, 2.0, 4.0, 0.0],
        44 => scene.env.shadow_resolution = 384,
        50 => *scene = city(11),
        _ => {}
    }
    let s = step as f32;
    let mut camera = Camera::new(Vec3::new(s * 0.31, 3.0 + s * 0.02, 4.0 - s * 0.77));
    camera.rotate(s * 0.011, -0.25 + s * 0.002);
    camera
}

/// Runs the story on `cached` (the cache on) and `off`, handing each step's pictures to `check`.
fn run(mut check: impl FnMut(usize, &Scene, &Camera, f32)) {
    let mut scene = city(7);
    for step in 0..STEPS {
        let camera = story(step, &mut scene);
        check(step, &scene, &camera, step as f32 / 60.0);
    }
}

fn same_as_cache_off(software: bool) {
    for view in [View::Shadow, View::Lit] {
        let (mut cached, mut off) = (open(view, software), open(view, software));
        run(|step, scene, camera, time| {
            cached.render(scene, camera, time).unwrap();
            let mut plain = scene.clone();
            plain.env.shadow_cache = 0.0;
            off.render(&plain, camera, time).unwrap();
            let (a, b) = (cached.pixels().unwrap(), off.pixels().unwrap());
            let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            // WARP's depth is not quite the same bits wherever a triangle
            // lies on the map (D3D11 does not promise it): now and then a few
            // pixels of a step. The card here: none.
            let most = if software { 16 } else { 0 };
            assert!(differ <= most, "{} {view:?} step {step}: the cache changed {differ} pixels", cached.adapter());
        });
    }
}

#[test]
fn cached_frames_are_the_pixels_of_the_cache_off_on_the_graphics_card() {
    same_as_cache_off(false);
}

#[test]
fn cached_frames_are_the_pixels_of_the_cache_off_on_warp() {
    same_as_cache_off(true);
}

/// The zones' maps themselves, every step: with culling off (culling leaves
/// out moving casters no lookup needs, a different set from the still ones
/// a layer keeps) the cache's maps are those of drawing every caster.
fn same_maps_as_cache_off(software: bool) {
    let (mut cached, mut off) = (open(View::Lit, software), open(View::Lit, software));
    cached.set_culling(false);
    off.set_culling(false);
    let mut texels = 0;
    run(|step, scene, camera, time| {
        cached.render(scene, camera, time).unwrap();
        let mut plain = scene.clone();
        plain.env.shadow_cache = 0.0;
        off.render(&plain, camera, time).unwrap();
        let (a, b) = (cached.sun_map_bits().unwrap(), off.sun_map_bits().unwrap());
        for (zone, (a, b)) in a.iter().zip(&b).enumerate() {
            // Depths are positive floats, so their bits count steps (ulps) apart.
            let apart = |most: i64| a.iter().zip(b).filter(|(x, y)| (**x as i64 - **y as i64).abs() > most).count();
            // The card's depth for a triangle moved by whole texels is not
            // quite the same bits (D3D11 does not promise it), so neither is
            // a fresh map from frame to frame: measured within 1 step on an
            // RTX 3060 Ti; on WARP within 1000, but for at most a texel a
            // zone now and then (its clipping). Stale texels are far more.
            let far = if software { (apart(1000), 4) } else { (apart(1), 0) };
            assert!(far.0 <= far.1, "{} step {step} zone {zone}: {} texels apart", cached.adapter(), far.0);
            texels += a.iter().filter(|&&d| d != 1.0f32.to_bits()).count();
        }
    });
    assert!(texels > 0, "casters were drawn");
}

#[test]
fn cached_maps_are_those_of_the_cache_off_on_the_graphics_card() {
    same_maps_as_cache_off(false);
}

#[test]
fn cached_maps_are_those_of_the_cache_off_on_warp() {
    same_maps_as_cache_off(true);
}

#[test]
fn cached_frames_match_the_cpu() {
    let (mut gpu, mut cpu) = (open(View::Shadow, false), Renderer::with_settings(W, H, settings(View::Shadow)));
    run(|step, scene, camera, time| {
        gpu.render(scene, camera, time).unwrap();
        cpu.render(scene, camera, time);
        let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        assert!(d.different as f64 / (W * H) as f64 <= 0.005 && d.mean <= 0.5, "step {step}: {d:?}");
    });
}
