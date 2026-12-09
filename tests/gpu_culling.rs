//! Culling on the card (worlds of 1,024 objects or more, `gpu/culling.rs`)
//! against no culling at all: the same pixels, with see-through objects,
//! lighter shadows and objects that cast none, a layer hidden from one of
//! two cameras, sun zones kept between steps, and objects changing their
//! look, layers and mesh between frames. On the graphics card and on WARP.

#![cfg(windows)]

use lumel::camera::{Camera, Viewport};
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{Pane, RenderSettings, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const WORLD: World = World::Stress { objects: 1_500 };

/// The stress world with every kind of object the card culls or leaves to the CPU.
fn world() -> Scene {
    let mut scene = WORLD.build(None);
    for (i, o) in scene.objects.iter_mut().enumerate() {
        match i % 7 {
            1 => o.opacity = 0.5,
            2 => o.shadow_opacity = 0.4,
            3 => o.casts_shadow = false,
            4 => o.layers = 1,
            _ => {}
        }
    }
    scene
}

/// The main view hiding layer 1, and a corner looking down that shows it.
fn panes(time: f32) -> Vec<Pane> {
    let corner = Viewport { x: 0.6, y: 0.05, width: 0.35, height: 0.45 };
    let top = Camera::new(Vec3::new(4.0, 40.0, 6.0)).looking_at(Vec3::ZERO);
    vec![Pane { hide: 1, ..Pane::full(WORLD.orbit_camera(time)) }, Pane { camera: top, viewport: corner, hide: 0 }]
}

fn open(culling: bool, software: bool) -> GpuRenderer {
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut gpu = GpuRenderer::headless(W, H, s, GpuOptions { software, debug: false }).expect("a device opens");
    gpu.set_culling(culling);
    gpu
}

fn check(software: bool) {
    for refresh in [[1; 4], [1, 2, 3, 4]] {
        let mut scene = world();
        scene.env.shadow_zone_refresh = refresh;
        let (mut culled, mut everything) = (open(true, software), open(false, software));
        for frame in 0..6 {
            let time = frame as f32 * 1.5;
            if frame == 3 {
                // Into and out of the groups, between layers, onto another mesh.
                scene.objects[5].opacity = 0.3;
                scene.objects[1].opacity = 1.0;
                scene.objects[12].layers = 1;
                scene.objects[11].layers = 0;
                scene.objects[19].mesh = scene.objects[20].mesh;
            }
            scene.env.step = frame;
            culled.render_panes(&scene, &panes(time), time).unwrap();
            everything.render_panes(&scene, &panes(time), time).unwrap();
            let same = culled.pixels().unwrap() == everything.pixels().unwrap();
            assert!(same, "{} refresh {refresh:?} frame {frame}: culling changed pixels", culled.adapter());
        }
    }
}

/// Objects and a new mesh spawned into a drawn world, then objects removed
/// from its middle, draw as a fresh renderer draws them (what the renderer
/// keeps per object follows the spawns, and its material table and spinner
/// list grow on the card), in a big world and a small one.
#[test]
fn spawned_and_removed_objects_draw_like_a_fresh_renderer() {
    use lumel::mesh::Mesh;
    use lumel::scene::{Material, Object};
    for world in [WORLD, World::Demo] {
        let mut scene = world.build(None);
        let camera = world.orbit_camera(2.0);
        let mut kept = open(true, false);
        kept.render(&scene, &camera, 2.0).unwrap();
        let ball = scene.add_mesh(Mesh::uv_sphere(0.4, 8, 12));
        for k in 0..300 {
            let (x, z) = ((k % 20) as f32 - 10.0, (k / 20) as f32 - 7.0);
            let material = Material::matte(Vec3::new(0.2 + (k % 5) as f32 * 0.15, 0.6, 0.3));
            // Every other one spins: the card's spinner list grows too.
            let spin = (k % 2) as f32 * 0.7;
            scene.add(Object::new(ball, material).at(x * 1.3, 0.6, z * 1.3).spinning(0.0, spin, 0.0));
        }
        let removed = scene.objects.len() / 3;
        for step in ["spawned", "removed"] {
            if step == "removed" {
                scene.objects.drain(removed..removed + 100);
            }
            kept.render(&scene, &camera, 2.0).unwrap();
            let mut fresh = open(true, false);
            fresh.render(&scene, &camera, 2.0).unwrap();
            let same = kept.pixels().unwrap() == fresh.pixels().unwrap();
            assert!(same, "{} {step}: the kept renderer draws otherwise", world.name());
        }
    }
}

#[test]
fn culling_on_the_card_never_changes_the_picture() {
    check(false);
}

#[test]
fn culling_on_warp_never_changes_the_picture() {
    check(true);
}
