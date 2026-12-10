//! The Direct3D 12 debug layer watching whole frames reports nothing. In a
//! test binary of its own: the layer has to be on before the process makes
//! its first device (turning it on later removes the devices that exist), so
//! these tests make every device with it and run one at a time.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, View};

fn open() -> Option<D3d12Renderer> {
    open_with(false)
}

/// With `boxes`: every object's box and number drawn over the picture.
fn open_with(boxes: bool) -> Option<D3d12Renderer> {
    std::env::set_var("LUMEL_GPU_DEBUG", "1");
    let s = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes };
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

#[test]
fn the_debug_layer_reports_nothing_with_several_panes() {
    use lumel::camera::{Camera, Projection, Viewport};
    use lumel::render::Pane;
    let mut top = Camera::new(lumel::math::Vec3::new(0.5, 30.0, 1.0)).looking_at(lumel::math::Vec3::ZERO);
    (top.projection, top.ortho_size, top.near, top.far) = (Projection::Orthographic, 14.0, 1.0, 60.0);
    let clipped = Camera { near: 9.0, far: 16.0, ..World::Demo.default_camera() };
    let corner = Viewport { x: 0.62, y: 0.05, width: 0.33, height: 0.45 };
    let main = World::Demo.default_camera();
    let demo = World::Demo.build(None);
    let mut layered = demo.clone();
    let red = layered.find("red sphere").unwrap();
    layered.objects[red].layers = 1;
    let cases = [
        ("orthographic", &demo, vec![Pane::full(top)]),
        ("near and far", &demo, vec![Pane::full(clipped)]),
        ("two viewports", &demo, vec![Pane::full(main), Pane { camera: top, viewport: corner, hide: 0 }]),
        ("only a corner", &demo, vec![Pane { camera: top, viewport: corner, hide: 0 }]),
        (
            "hidden layer",
            &layered,
            vec![Pane { hide: 1, ..Pane::full(main) }, Pane { camera: top, viewport: corner, hide: 0 }],
        ),
    ];
    for (name, scene, panes) in cases {
        let Some(mut gpu) = open() else { return };
        for _ in 0..3 {
            gpu.render_panes(scene, &panes, 1.0).unwrap();
        }
        gpu.pixels().unwrap();
        let messages = gpu.debug_messages();
        assert!(messages.is_empty(), "{name}: {messages:?}");
    }
}

#[test]
fn the_debug_layer_reports_nothing_for_text() {
    // Frames with text, then without, then with again: every bind and unbind is clean.
    use lumel::text::{self, Align, Glyphs, TextDraw};
    let font = lumel::font::Font::load("scenes/fonts/strokes.ttf").unwrap();
    let layouts = [
        text::layout(&font, 18.0, "Small text at 18 px: 0123456789", None, Align::Left),
        text::layout(&font, 64.0, "Big 64", None, Align::Left),
        text::layout(&font, 40.0, "Over and off the edge", None, Align::Left),
    ];
    let draws: Vec<TextDraw> = layouts
        .iter()
        .zip([(6, 4), (150, 60), (200, 160)])
        .map(|(l, (x, y))| TextDraw { alpha: 200, ..TextDraw::new(l, x, y, 0xffffff) })
        .collect();
    let Some(mut gpu) = open() else { return };
    let world = World::Demo;
    let scene = world.build(None);
    let mut glyphs = Glyphs::default();
    for i in 0..6 {
        gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
        if i != 3 {
            gpu.draw_text(&mut glyphs, &draws).unwrap();
        }
    }
    gpu.pixels().unwrap();
    let messages = gpu.debug_messages();
    assert!(messages.is_empty(), "{messages:#?}");
}

#[test]
fn the_debug_layer_reports_nothing_with_auto_exposure() {
    let Some(mut gpu) = open() else { return };
    let scene = World::Demo.build(None);
    let film =
        lumel::render::Film { auto: lumel::render::Auto { on: true, ..Default::default() }, ..Default::default() };
    let camera = lumel::camera::Camera { film, ..World::Demo.default_camera() };
    for time in [0.0, 0.5, 1.0] {
        gpu.render(&scene, &camera, time).unwrap();
    }
    gpu.pixels().unwrap();
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}

/// The meshes' blocks change state as a whole (`gpu12::pool`): poses copied over each frame,
/// the motion view keeping the vertices they replace, scenes switched out and back.
#[test]
fn the_debug_layer_reports_nothing_for_poses_and_switched_meshes() {
    let Some(mut gpu) = open() else { return };
    gpu.settings.view = View::Motion;
    let mut scene = World::Demo.build(None);
    let posed = scene.objects[0].mesh;
    for i in 0..12 {
        scene.pose_mesh(posed, |v| v.iter_mut().for_each(|v| v.pos.x += 0.02));
        // Every fourth frame another world's meshes, then these again: every range goes and comes.
        let shown = if i % 4 == 3 { World::Textured { objects: 300 }.build(None) } else { scene.clone() };
        gpu.render(&shown, &World::Demo.default_camera(), i as f32 * 0.1).unwrap();
    }
    gpu.pixels().unwrap();
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}

#[test]
fn the_debug_layer_reports_nothing_with_boxes_over_many_frames() {
    // More frames than the timer keeps in flight, so reused queries are covered too.
    let Some(mut gpu) = open_with(true) else { return };
    let scene = World::Demo.build(None);
    for i in 0..20 {
        let time = i as f32 / 2.0;
        gpu.render(&scene, &World::Demo.orbit_camera(time), time).unwrap();
    }
    gpu.finish().unwrap();
    gpu.render(&scene, &World::Demo.default_camera(), 1.0).unwrap();
    gpu.pixels().unwrap();
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}
