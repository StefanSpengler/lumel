//! The Direct3D 12 debug layer watching whole frames reports nothing. In a
//! test binary of its own: the layer has to be on before the process makes
//! its first device (turning it on later removes the devices that exist), so
//! these tests make every device with it and run one at a time.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};

fn open() -> Option<D3d12Renderer> {
    std::env::set_var("LUMEL_GPU_DEBUG", "1");
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let gpu = D3d12Renderer::headless(320, 180, s, false).ok()?;
    if !gpu.debug_layer() {
        // Windows' Graphics Tools aren't installed: there is no layer to ask.
        eprintln!("no Direct3D 12 debug layer on this PC, nothing to check");
        return None;
    }
    Some(gpu)
}

#[test]
fn the_debug_layer_reports_nothing() {
    for world in [World::Demo, World::Stress { objects: 1_500 }, World::Textured { objects: 300 }] {
        let Some(mut gpu) = open() else { return };
        let mut scene = world.build(None);
        scene.env.depth_prepass = world == World::Demo;
        // The stress world traces its sun shadow, where the card and the build can.
        if world.name() == "stress" && gpu.set_ray_traced_shadows(true).is_err() {
            eprintln!("no ray traced shadows to watch");
        }
        for i in 0..12 {
            let time = i as f32 / 2.0;
            gpu.render(&scene, &world.orbit_camera(time), time).unwrap();
        }
        if gpu.can_trace() {
            gpu.build_accel(&scene, 1.0, false).unwrap();
            gpu.build_accel(&scene, 1.5, true).unwrap();
        }
        gpu.resize(200, 120).unwrap();
        gpu.render(&scene, &world.default_camera(), 1.0).unwrap();
        gpu.pixels().unwrap();
        assert_eq!(gpu.debug_messages(), Vec::<String>::new(), "{}", world.name());
    }
}
