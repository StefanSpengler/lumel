//! Camera lenses and several cameras per frame on the graphics card (and
//! WARP) against the CPU: an orthographic view, near and far planes, two
//! viewports (a corner over the main view), a layer hidden from one camera.
//! Each prints its share of differing pixels with `--nocapture`.

#![cfg(windows)]

use lumel::camera::{Camera, Projection, Viewport};
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{Pane, RenderSettings, Renderer, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

/// Straight-ish down on the demo, parallel rays, 14 m tall.
fn top() -> Camera {
    let mut c = Camera::new(Vec3::new(0.5, 30.0, 1.0)).looking_at(Vec3::ZERO);
    (c.projection, c.ortho_size, c.near, c.far) = (Projection::Orthographic, 14.0, 1.0, 60.0);
    c
}

/// The demo's camera, drawing only from 9 m to 16 m.
fn clipped() -> Camera {
    Camera { near: 9.0, far: 16.0, ..World::Demo.default_camera() }
}

const CORNER: Viewport = Viewport { x: 0.62, y: 0.05, width: 0.33, height: 0.45 };

/// (name, scene, panes): every new kind of view.
fn cases() -> Vec<(&'static str, Scene, Vec<Pane>)> {
    let demo = World::Demo.build(None);
    let main = World::Demo.default_camera();
    let mut layered = demo.clone();
    let red = layered.find("red sphere").expect("the demo has it");
    layered.objects[red].layers = 1;
    vec![
        ("orthographic", demo.clone(), vec![Pane::full(top())]),
        ("near and far", demo.clone(), vec![Pane::full(clipped())]),
        ("two viewports", demo.clone(), vec![Pane::full(main), Pane { camera: top(), viewport: CORNER, hide: 0 }]),
        ("only a corner", demo, vec![Pane { camera: top(), viewport: CORNER, hide: 0 }]),
        (
            "hidden layer",
            layered,
            vec![Pane { hide: 1, ..Pane::full(main) }, Pane { camera: top(), viewport: CORNER, hide: 0 }],
        ),
    ]
}

fn open(software: bool) -> GpuRenderer {
    GpuRenderer::headless(W, H, settings(View::Lit), GpuOptions { software, debug: false }).expect("a device opens")
}

/// The same limits as every other view (tests/gpu.rs `allowed`): at most
/// 0.5% of pixels off by more than 3 levels, mean under 0.5; with the boxes
/// on, 1.5% and 1.5 (the ends of the box lines). The boxes go on per pane.
fn check(software: bool) {
    let views = [View::Lit, View::Depth, View::Objects].map(|v| (v, false));
    for (view, boxes) in views.into_iter().chain([(View::Lit, true)]) {
        for (name, scene, panes) in cases() {
            let s = RenderSettings { boxes, ..settings(view) };
            let mut cpu = Renderer::with_settings(W, H, s);
            cpu.render_panes(&scene, &panes, TIME);
            let mut gpu = open(software);
            gpu.settings = s;
            gpu.render_panes(&scene, &panes, TIME).expect("the frame draws");
            let d = compare(cpu.pixels(), &gpu.pixels().expect("the pixels read back"), W, 3);
            let share = d.different as f64 / (W * H) as f64;
            let what = format!("{} {name} {view:?} boxes={boxes}", gpu.adapter());
            println!("{what}: {:.3}% of pixels differ, mean {:.3}", share * 100.0, d.mean);
            let (most, mean) = if boxes { (0.015, 1.5) } else { (0.005, 0.5) };
            assert!(share <= most && d.mean <= mean, "{what}: {} pixels differ, mean {}", d.different, d.mean);
        }
    }
}

#[test]
fn new_views_match_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn new_views_match_the_cpu_on_warp() {
    check(true);
}

#[test]
fn culling_never_changes_an_orthographic_or_clipped_picture() {
    let scene = World::Stress { objects: 1_500 }.build(None);
    for camera in [top(), clipped(), Camera { far: 30.0, ..top() }] {
        let mut culled = open(false);
        culled.render(&scene, &camera, TIME).unwrap();
        let mut everything = open(false);
        everything.set_culling(false);
        everything.render(&scene, &camera, TIME).unwrap();
        assert!(culled.pixels().unwrap() == everything.pixels().unwrap(), "{camera:?}");
    }
}

#[test]
fn a_hidden_layer_is_gone_from_that_camera_only() {
    let (_, scene, panes) = cases().pop().expect("the hidden layer case is last");
    let red = scene.find("red sphere").unwrap();
    let mut gpu = open(false);
    gpu.render_panes(&scene, &panes, TIME).unwrap();
    let with_layer = gpu.pixels().unwrap();
    let mut plain = scene.clone();
    plain.objects[red].layers = 0;
    gpu.render_panes(&plain, &panes, TIME).unwrap();
    let without = gpu.pixels().unwrap();
    // The sphere sits in the middle of the main view: hidden there, it changes the picture.
    let middle = (H / 2) * W + W / 2;
    assert_ne!(with_layer[middle], without[middle]);
    // The corner pane doesn't hide it: its pixels are the same either way.
    let [x, y, w, h] = CORNER.pixels(W, H).unwrap();
    for row in y..y + h {
        assert!(with_layer[row * W + x..row * W + x + w] == without[row * W + x..row * W + x + w], "row {row}");
    }
}

#[test]
fn the_debug_layer_reports_nothing_with_several_panes() {
    let options = GpuOptions { software: false, debug: true };
    for (name, scene, panes) in cases() {
        let mut gpu = GpuRenderer::headless(W, H, settings(View::Lit), options).unwrap();
        for _ in 0..3 {
            gpu.render_panes(&scene, &panes, TIME).unwrap();
        }
        gpu.pixels().unwrap();
        let messages = gpu.debug_messages();
        assert!(messages.is_empty(), "{name}: {messages:?}");
    }
}
