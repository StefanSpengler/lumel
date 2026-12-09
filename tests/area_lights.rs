//! Area lights (lamps with a size and a shape): Direct3D 12 draws the
//! processor's picture within the tolerance of every other view
//! (`tests/gpu.rs`), for one lamp of every shape, a shadowed rect with a soft
//! penumbra, and `scenes/area.scene`. Direct3D 11, which is being retired, draws
//! each as the point or spot it is without a size (the same bits as the scene
//! with its sizes taken off) and says so once. On the graphics card only
//! (WARP's Direct3D 12 draws shadow edges a texel apart).

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::{area_light_warning, D3d12Renderer};
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::{Light, LightShape, Scene};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

/// One light of every shape (a sphere, a disk, a two-sided rect, a rolled tube) over the
/// demo's floor at dusk, and a shadowed rect spot whose penumbra the soft shadow draws.
fn area_lights() -> Scene {
    use LightShape::{Disk, Rect, Sphere, Tube};
    let mut scene = World::Demo.build(None);
    scene.env.sun_color = scene.env.sun_color * 0.08;
    scene.env.ambient = Vec3::splat(0.12);
    let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let lights = [
        (Sphere, [0.4, 0.0], at(-4.0, 1.5, 0.0), Vec3::new(1.0, 0.5, 0.3)),
        (Disk, [0.5, 0.0], at(-1.5, 2.0, 1.0), Vec3::new(0.4, 0.8, 1.0)),
        (Rect, [1.5, 0.8], at(1.5, 2.2, 0.5), Vec3::new(1.0, 1.0, 0.8)),
        (Tube, [1.6, 0.08], at(4.0, 1.2, 1.0), Vec3::new(0.5, 1.0, 0.5)),
    ];
    for (shape, size, place, color) in lights {
        let roll = if shape == Tube { 60.0 } else { 0.0 };
        let (two_sided, brightness, range) = (shape == Rect, 12.0, 7.0);
        scene.lights.push(Light { color, brightness, range, shape, size, two_sided, roll, ..Light::point(place) });
    }
    let panel = Light::spot(at(0.5, 4.5, 2.5), Vec3::new(0.0, -1.0, -0.2));
    let size = [2.0, 1.0];
    let panel = Light { brightness: 60.0, range: 10.0, cone: [40.0, 55.0], shadows: true, shape: Rect, size, ..panel };
    scene.lights.push(panel);
    scene
}

fn area_file() -> (Scene, Camera) {
    // Through a game: a scene's lights are the light parts of its objects, kept by the game.
    let (file, problems, images) = lumel::scene_file::read_with_images("scenes/area.scene").unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let game = lumel::game::Game::from_scene_file_with(&file, std::path::Path::new("scenes"), &images).unwrap();
    assert_eq!(game.scene().lights.len(), 3, "the panel, the tube and the bulb");
    (game.scene().clone(), file.start_camera())
}

fn scenes() -> Vec<(&'static str, Scene, Camera)> {
    let (file, camera) = area_file();
    vec![
        ("every shape", area_lights(), World::Demo.default_camera()),
        ("every shape orbit", area_lights(), World::Demo.orbit_camera(2.0)),
        ("area.scene", file, camera),
    ]
}

#[test]
fn direct3d_12_draws_area_lights_like_the_processor() {
    let Ok(mut gpu) = D3d12Renderer::headless(W, H, settings(), false) else { return };
    let mut cpu = Renderer::with_settings(W, H, settings());
    for (name, scene, camera) in scenes() {
        cpu.render(&scene, &camera, TIME);
        gpu.render(&scene, &camera, TIME).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let share = d.different as f64 / (W * H) as f64;
        eprintln!("{name}: {:.3}% of pixels differ, mean {:.3}", share * 100.0, d.mean);
        assert!(share <= 0.005 && d.mean <= 0.5, "{name}: {} pixels differ, mean {:.3}", d.different, d.mean);
    }
}

#[test]
fn direct3d_11_draws_area_lights_as_the_points_they_are_without_a_size() {
    let mut gpu = GpuRenderer::headless(W, H, settings(), GpuOptions::default()).expect("a device opens");
    let d3d12 = D3d12Renderer::headless(W, H, settings(), false).ok();
    for (name, scene, camera) in scenes() {
        let mut plain = scene.clone();
        plain.lights.iter_mut().for_each(|l| l.size = [0.0, 0.0]);
        gpu.render(&scene, &camera, TIME).unwrap();
        let sized = gpu.pixels().unwrap();
        gpu.render(&plain, &camera, TIME).unwrap();
        assert!(sized == gpu.pixels().unwrap(), "{name}: Direct3D 11 drew a size");
        let said = area_light_warning(&gpu, &scene).expect("it says so");
        assert_eq!(said, "warning: Direct3D 11 draws area lights as points");
        assert!(area_light_warning(&gpu, &plain).is_none(), "{name}: nothing to say without a size");
        if let Some(card) = &d3d12 {
            assert!(area_light_warning(card, &scene).is_none(), "{name}: Direct3D 12 draws them");
        }
    }
}
