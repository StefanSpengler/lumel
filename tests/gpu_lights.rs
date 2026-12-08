//! Point lights and spotlights on the graphics card against the CPU: a dim
//! demo world lit by a few colored lights and spots (one riding a spinning
//! object), and by 64 and 300 lights (past the caps), within the same
//! tolerance as every other view (`tests/gpu.rs`). On the card and on WARP.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Light, Scene};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

/// The demo world at dusk: a dim sun and sky, so the lights show.
fn dusk() -> Scene {
    let mut scene = World::Demo.build(None);
    scene.env.sun_color = scene.env.sun_color * 0.08;
    scene.env.ambient = 0.12;
    scene
}

/// A few colored point lights on the floor and walls, two spots, one riding object 0.
pub fn few_lights() -> Scene {
    let mut scene = dusk();
    let colors =
        [Vec3::new(1.0, 0.4, 0.2), Vec3::new(0.2, 0.6, 1.0), Vec3::new(0.4, 1.0, 0.3), Vec3::new(1.0, 0.9, 0.7)];
    for (i, c) in colors.iter().enumerate() {
        let at = Vec3::new(i as f32 * 2.5 - 4.0, 0.6, (i % 2) as f32 * 2.0 - 1.0);
        scene.lights.push(Light { color: *c, brightness: 4.0, range: 5.0, ..Light::point(at) });
    }
    let down = Light::spot(Vec3::new(1.0, 4.0, 2.0), Vec3::new(-0.2, -1.0, -0.3));
    scene.lights.push(Light { brightness: 40.0, range: 9.0, cone: [20.0, 32.0], ..down });
    let riding = Light::spot(Vec3::new(0.0, 0.0, 1.2), Vec3::new(0.0, -0.3, 1.0));
    scene.lights.push(Light { brightness: 12.0, range: 6.0, on: Some(0), ..riding });
    scene
}

/// `count` lights in a grid over the floor, each a different color.
pub fn many_lights(count: usize) -> Scene {
    let mut scene = dusk();
    let side = (count as f32).sqrt().ceil() as usize;
    for i in 0..count {
        let (x, z) = ((i % side) as f32, (i / side) as f32);
        let at = Vec3::new(x / side as f32 * 16.0 - 8.0, 0.4 + (i % 3) as f32 * 0.5, z / side as f32 * 16.0 - 10.0);
        let color = Vec3::new(0.3 + 0.7 * (i % 5) as f32 / 4.0, 0.3 + 0.7 * (i % 7) as f32 / 6.0, 0.6);
        scene.lights.push(Light { color, brightness: 1.5, range: 2.5, ..Light::point(at) });
    }
    scene
}

fn check(name: &str, scene: &Scene, camera: &Camera, software: bool) {
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut cpu = Renderer::with_settings(W, H, s);
    cpu.render(scene, camera, TIME);
    let mut gpu = GpuRenderer::headless(W, H, s, GpuOptions { software, debug: false }).expect("a device opens");
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    gpu.render(scene, camera, TIME).unwrap();
    let card = gpu.pixels().unwrap();
    // LUMEL_LIGHT_PICTURES=DIR saves both pictures of each view there, to look at.
    if let Some(dir) = std::env::var_os("LUMEL_LIGHT_PICTURES") {
        for (who, pixels) in [("cpu", cpu.pixels()), ("gpu", &card[..])] {
            let path = std::path::Path::new(&dir).join(format!("{name}-{who}-{software}.png"));
            lumel::png::save(path.to_str().unwrap(), W, H, pixels).unwrap();
        }
    }
    let d = compare(cpu.pixels(), &card, W, 3);
    let share = d.different as f64 / (W * H) as f64;
    eprintln!("{} {name}: {:.3}% of pixels differ, mean {:.3}", gpu.adapter(), share * 100.0, d.mean);
    // The tolerance of tests/gpu.rs, unchanged.
    assert!(
        share <= 0.005 && d.mean <= 0.5,
        "{} {name}: {} pixels differ, mean {:.3}",
        gpu.adapter(),
        d.different,
        d.mean
    );
}

fn views(software: bool) {
    let camera = World::Demo.default_camera();
    check("few lights", &few_lights(), &camera, software);
    check("few lights orbit", &few_lights(), &World::Demo.orbit_camera(2.0), software);
    check("64 lights", &many_lights(64), &camera, software);
    check("300 lights", &many_lights(300), &camera, software);
}

#[test]
fn lights_match_the_cpu_on_the_graphics_card() {
    views(false);
}

#[test]
fn lights_match_the_cpu_on_warp() {
    views(true);
}
