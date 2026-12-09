//! Point lights and spotlights on the graphics card against the CPU: a dim
//! demo world lit by a few colored lights and spots (one riding a spinning
//! object), by 64 and 300 lights (past the caps), and by spots casting
//! shadows over several frames, within the same tolerance as every other
//! view (`tests/gpu.rs`). On the card and on WARP.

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
    scene.env.ambient = Vec3::splat(0.12);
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

/// Spots that cast shadows: six from above onto the demo's objects, one
/// riding spinning object 0, and one without shadows; `on` turns their shadows on.
pub fn shadowed_spots(on: bool) -> Scene {
    let mut scene = dusk();
    for i in 0..6 {
        let at = Vec3::new(i as f32 * 2.4 - 6.0, 4.5, (i % 2) as f32 * 3.0 - 2.0);
        let aim = Vec3::new(0.25 - (i % 3) as f32 * 0.25, -1.0, 0.2);
        let color = Vec3::new(1.0, 0.5 + 0.1 * i as f32, 0.4 + 0.1 * i as f32);
        let spot =
            Light { color, brightness: 30.0, range: 9.0, cone: [22.0, 34.0], shadows: on, ..Light::spot(at, aim) };
        scene.lights.push(spot);
    }
    let riding = Light::spot(Vec3::new(0.0, 0.8, 1.0), Vec3::new(0.0, -0.6, 1.0));
    scene.lights.push(Light { brightness: 16.0, range: 7.0, on: Some(0), shadows: on, ..riding });
    let plain = Light::spot(Vec3::new(3.0, 3.0, 4.0), Vec3::new(-0.3, -1.0, -0.5));
    scene.lights.push(Light { brightness: 20.0, range: 8.0, ..plain });
    scene
}

/// One light of every shape (a sphere, a disk, a two-sided rect, a rolled tube) over the
/// demo's floor, and a shadowed rect spot whose penumbra the soft shadow draws.
pub fn area_lights() -> Scene {
    use lumel::scene::LightShape::{Disk, Rect, Sphere, Tube};
    let mut scene = dusk();
    let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let lights = [
        (Sphere, [0.4, 0.0], at(-4.0, 1.5, 0.0), Vec3::new(1.0, 0.5, 0.3)),
        (Disk, [0.5, 0.0], at(-1.5, 2.0, 1.0), Vec3::new(0.4, 0.8, 1.0)),
        (Rect, [1.5, 0.8], at(1.5, 2.2, 0.5), Vec3::new(1.0, 1.0, 0.8)),
        (Tube, [1.6, 0.08], at(4.0, 1.2, 1.0), Vec3::new(0.5, 1.0, 0.5)),
    ];
    for (shape, size, place, color) in lights {
        let two_sided = shape == Rect;
        scene.lights.push(Light {
            color,
            brightness: 12.0,
            range: 7.0,
            shape,
            size,
            two_sided,
            roll: if shape == Tube { 60.0 } else { 0.0 },
            ..Light::point(place)
        });
    }
    let panel = Light::spot(at(0.5, 4.5, 2.5), Vec3::new(0.0, -1.0, -0.2));
    let size = [2.0, 1.0];
    let panel = Light { brightness: 60.0, range: 10.0, cone: [40.0, 55.0], shadows: true, shape: Rect, size, ..panel };
    scene.lights.push(panel);
    scene
}

fn check(name: &str, scene: &Scene, camera: &Camera, software: bool) {
    check_frames(name, scene, camera, software, &[TIME]);
}

/// Both renderers draw `scene` at each of `times` in turn (the same
/// renderers, so what they keep between frames is tested too).
fn check_frames(name: &str, scene: &Scene, camera: &Camera, software: bool, times: &[f32]) {
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut cpu = Renderer::with_settings(W, H, s);
    let mut gpu = GpuRenderer::headless(W, H, s, GpuOptions { software, debug: false }).expect("a device opens");
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    for (frame, &time) in times.iter().enumerate() {
        cpu.render(scene, camera, time);
        gpu.render(scene, camera, time).unwrap();
        let name = if frame == 0 { name.to_string() } else { format!("{name} frame {frame}") };
        compare_frames(&name, &cpu, &mut gpu, software);
    }
}

fn compare_frames(name: &str, cpu: &Renderer, gpu: &mut GpuRenderer, software: bool) {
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
    // The riding spot's tile is drawn again as object 0 spins; the others are kept.
    check_frames("shadowed spots", &shadowed_spots(true), &camera, software, &[TIME, TIME, TIME + 0.7]);
    check("shadowed spots orbit", &shadowed_spots(true), &World::Demo.orbit_camera(2.0), software);
    // Lights with a size: the shapes' light and highlights, and a soft shadow.
    check("area lights", &area_lights(), &camera, software);
    check("area lights orbit", &area_lights(), &World::Demo.orbit_camera(2.0), software);
    // An orthographic camera: clusters by plain depth, every pixel looking the same way.
    let mut flat = camera;
    (flat.projection, flat.ortho_size) = (lumel::camera::Projection::Orthographic, 14.0);
    check("no lights orthographic", &dusk(), &flat, software);
    check("few lights orthographic", &few_lights(), &flat, software);
    check("shadowed spots orthographic", &shadowed_spots(true), &flat, software);
}

/// A still camera keeps the card's light lists from frame to frame; a
/// light that changes, or the camera moving, lists them again: each frame
/// still matches the CPU on the same pair of renderers.
#[test]
fn a_still_view_lists_its_lights_again_only_when_something_changed() {
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut cpu = Renderer::with_settings(W, H, s);
    let mut gpu = GpuRenderer::headless(W, H, s, GpuOptions::default()).expect("a device opens");
    let (still, moved) = (World::Demo.default_camera(), World::Demo.orbit_camera(2.0));
    let mut scene = few_lights();
    let mut brighter = few_lights();
    brighter.lights[0].color = Vec3::new(0.1, 1.0, 0.1);
    brighter.lights[1].at = Vec3::new(2.0, 0.6, 2.0);
    let frames = [(&scene, still), (&scene, still), (&brighter, still), (&brighter, moved), (&brighter, still)];
    for (k, (scene, camera)) in frames.into_iter().enumerate() {
        cpu.render(scene, &camera, TIME);
        gpu.render(scene, &camera, TIME).unwrap();
        compare_frames(&format!("still view frame {k}"), &cpu, &mut gpu, false);
    }
    scene.lights.clear();
    cpu.render(&scene, &still, TIME);
    gpu.render(&scene, &still, TIME).unwrap();
    compare_frames("still view, lights gone", &cpu, &mut gpu, false);
}

#[test]
fn lights_match_the_cpu_on_the_graphics_card() {
    views(false);
}

#[test]
fn lights_match_the_cpu_on_warp() {
    views(true);
}
