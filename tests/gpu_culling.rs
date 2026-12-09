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

#[test]
fn culling_on_the_card_never_changes_the_picture() {
    check(false);
}

#[test]
fn culling_on_warp_never_changes_the_picture() {
    check(true);
}
