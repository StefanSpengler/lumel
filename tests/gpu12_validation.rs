//! The Direct3D 12 debug layer with GPU-based validation (the card checks
//! every root argument and resource state a shader reads) reports nothing on
//! frames without the sun's zones: traced, shadows off, and a scene of point
//! lights and spots. In a binary of its own: validation has to be on before
//! the process makes its first device. Skips where the layer isn't installed.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};
use lumel::scene::Scene;

fn open(shadows: bool) -> Option<D3d12Renderer> {
    std::env::set_var("LUMEL_GPU_DEBUG", "1");
    std::env::set_var("LUMEL_GPU_VALIDATION", "1");
    let s = RenderSettings { shadows, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let gpu = D3d12Renderer::headless(320, 180, s, false).ok()?;
    if !gpu.debug_layer() {
        eprintln!("no Direct3D 12 debug layer on this PC, nothing to check");
        return None;
    }
    Some(gpu)
}

fn scene_file(name: &str) -> (Scene, lumel::camera::Camera) {
    let (file, problems) = lumel::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
    assert!(problems.is_empty(), "{name}: {problems:?}");
    (file.build(std::path::Path::new("scenes")).unwrap(), file.start_camera())
}

#[test]
fn validation_reports_nothing_without_the_suns_zones() {
    let (demo, demo_camera) = scene_file("demo");
    let (lights, lights_camera) = scene_file("lights");
    let cases = [
        ("demo, traced", true, true, &demo, demo_camera),
        ("demo, shadows off", false, false, &demo, demo_camera),
        ("lights", true, false, &lights, lights_camera),
    ];
    for (name, shadows, rays, scene, camera) in cases {
        let Some(mut gpu) = open(shadows) else { return };
        if rays && gpu.set_ray_traced_shadows(true).is_err() {
            eprintln!("{name}: no ray traced shadows here, drawn with the maps");
        }
        for i in 0..3 {
            gpu.render(scene, &camera, i as f32 * 0.5).unwrap();
        }
        gpu.pixels().unwrap();
        assert_eq!(gpu.debug_messages(), Vec::<String>::new(), "{name}");
    }
    // The built-in worlds too, as the window shows them.
    let Some(mut gpu) = open(true) else { return };
    let world = World::Stress { objects: 1_500 };
    gpu.render(&world.build(None), &world.default_camera(), 1.0).unwrap();
    gpu.pixels().unwrap();
    assert_eq!(gpu.debug_messages(), Vec::<String>::new(), "stress");
}
