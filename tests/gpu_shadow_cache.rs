//! The CPU's shadow cache (`render::still_plan`) against the graphics card,
//! which draws every caster each frame (its shadow pass takes well under a
//! millisecond, and layers measured slower there): frame after frame, with
//! the camera moving the zones' maps, casters moving, stopping, added and
//! removed, the sun turning, settings changing and another scene loaded,
//! the two pictures match.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::mesh::Mesh;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Material, Object, Scene};

const W: usize = 320;
const H: usize = 180;
/// Where the movers start in the city's objects.
const MOVERS: usize = 1;

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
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

#[test]
fn the_cpus_cached_frames_match_the_card() {
    let mut gpu = D3d12Renderer::headless(W, H, settings(View::Shadow), false).expect("a device opens");
    let mut cpu = Renderer::with_settings(W, H, settings(View::Shadow));
    let mut scene = city(7);
    for step in 0..60 {
        let (camera, time) = (story(step, &mut scene), step as f32 / 60.0);
        gpu.render(&scene, &camera, time).unwrap();
        cpu.render(&scene, &camera, time);
        let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
        println!("step {step}: {} pixels differ, mean {:.3}", d.different, d.mean);
        // Measured on the RTX 3060 Ti (2026-12-10): at worst 17 pixels, a mean of 0.025.
        assert!(d.different <= 20 && d.mean <= 0.03, "step {step}: {d:?}");
    }
}
