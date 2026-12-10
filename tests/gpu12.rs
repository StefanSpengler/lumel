//! The Direct3D 12 renderer against the CPU reference: the same scene,
//! camera and settings must stay within each test's limits of the CPU's
//! picture (the worst it measured, with a margin), and draw on the card what
//! it drew before (`saved/mod.rs`: no pixel more than 3 levels off), WARP
//! without shadows bit for bit. Also: no allocation per frame, nothing alive
//! grows over many resizes and scene switches (the debug layer:
//! `tests/gpu12_debug.rs`). Runs on the graphics card and on WARP; a PC
//! without Direct3D 12 skips quietly.

#![cfg(windows)]

#[path = "saved/mod.rs"]
mod saved;

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;
const STRESS: World = World::Stress { objects: 1_500 };

fn settings(view: View) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false }
}

/// A Direct3D 12 renderer, or `None` where Direct3D 12 can't open (the test then has nothing to check).
fn open12(s: RenderSettings, software: bool) -> Option<D3d12Renderer> {
    let gpu = D3d12Renderer::headless(W, H, s, software).ok()?;
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but Direct3D 12 opened on WARP");
    }
    Some(gpu)
}

/// The scenes compared: built-in worlds and scene files, each from its start camera.
fn scenes() -> Vec<(String, Scene, Camera)> {
    let mut out: Vec<(String, Scene, Camera)> = Vec::new();
    for world in [World::Demo, STRESS, World::Textured { objects: 600 }] {
        out.push((world.name().to_string(), world.build(None), world.default_camera()));
    }
    let mut prepass = World::Demo.build(None);
    prepass.env.depth_prepass = true;
    out.push(("demo prepass".into(), prepass, World::Demo.default_camera()));
    // The physical sky (as tests/sky.rs sets it up): high sun, low sun, a sun just set.
    for (turn, height) in [(-40.0f32, 45.0f32), (30.0, 5.0), (-10.0, -2.0)] {
        let mut sky = World::Demo.build(None);
        let (st, ct) = turn.to_radians().sin_cos();
        let (sh, ch) = height.to_radians().sin_cos();
        sky.env.sun_dir = lumel::math::Vec3::new(ch * st, sh, -ch * ct);
        sky.env.atmosphere.physical = true;
        sky.env.atmosphere.sun = lumel::math::Vec3::splat(1.6);
        sky.env.sun_color = lumel::math::Vec3::splat(1.6) * height.clamp(0.0, 1.0);
        out.push((format!("physical sky {height}"), sky, World::Demo.default_camera()));
    }
    for name in ["lights", "materials", "showcase", "glass", "particles", "exposure", "far-shadows", "fog"] {
        let (file, problems) = lumel::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
        assert!(problems.is_empty(), "{name}: {problems:?}");
        out.push((name.into(), file.build(std::path::Path::new("scenes")).unwrap(), file.start_camera()));
    }
    out
}

/// Each test's limit against the CPU: (pixels more than 3 levels off, mean), the
/// worst it measured on the RTX 3060 Ti and WARP (2026-12-10) with about 10% over,
/// of the 57,600 at 320x180 (`tests/gpu.rs`'s old blanket was 288 pixels, mean 0.5).
/// The card: 138 pixels (showcase), mean 0.396 (demo's cascades view).
const CARD_VIEWS: (usize, f64) = (152, 0.44);
/// WARP: 143 pixels (showcase), mean 0.369 (demo's cascades view).
const WARP_VIEWS: (usize, f64) = (158, 0.41);
/// WARP without shadows: 65 pixels, mean 0.209 (the physical sky, sun 5 and -2).
const WARP_PLAIN: (usize, f64) = (72, 0.23);
/// Two panes over twelve frames: 169 pixels (frame 1), mean 0.078.
const PANES: (usize, f64) = (186, 0.09);
/// Films and spinners: 167 pixels (spinners frame 1), mean 0.101 (lens and bloom).
const FILMS: (usize, f64) = (184, 0.12);

/// `card` against the CPU reference within `most` (pixels more than 3 levels off, mean).
fn close(cpu: &[u32], card: &[u32], what: &str, most: (usize, f64)) {
    let c = compare(cpu, card, W, 3);
    eprintln!("{what}: {} pixels differ from the CPU, mean {:.3}", c.different, c.mean);
    assert!(
        c.different <= most.0 && c.mean <= most.1,
        "{what}: {} pixels differ from the CPU, mean {}",
        c.different,
        c.mean
    );
}

/// A file name for a saved picture: letters, digits and dashes.
fn file_name(what: &str) -> String {
    what.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect()
}

fn check(software: bool) {
    let mut changed = Vec::new();
    for (name, scene, camera) in scenes() {
        let views: &[View] = match name.as_str() {
            "demo" | "stress" => &[View::Lit, View::Depth, View::Shadow, View::Objects, View::Cascades],
            _ => &[View::Lit],
        };
        for &view in views {
            let s = settings(view);
            let Some(mut d12) = open12(s, software) else { return };
            // Bounce light's probes from the processor: the same numbers in as the CPU's.
            // The card's own tracer is held to the processor's in tests/gpu12_bounce.rs.
            d12.set_bounce_on_processor(true);
            d12.render(&scene, &camera, TIME).unwrap();
            let mut cpu = Renderer::with_settings(W, H, s);
            cpu.render(&scene, &camera, TIME);
            let (card, most) = (d12.pixels().unwrap(), if software { WARP_VIEWS } else { CARD_VIEWS });
            close(cpu.pixels(), &card, &format!("{} {name} {view:?}", d12.adapter()), most);
            if !software {
                let what = file_name(&format!("gpu12 {name} {view:?}"));
                changed.extend(saved::CARD.check(d12.adapter(), &what, &card, W).err());
            }
        }
    }
    saved::assert_none(&changed, "gpu12");
}

#[test]
fn direct3d_12_draws_what_the_cpu_draws_on_the_graphics_card() {
    check(false);
}

/// The card's saved pictures see a small change: a ball moved 5 cm.
#[test]
fn a_five_centimetre_move_on_the_card_differs_from_what_was_saved() {
    let Some(mut d12) = open12(settings(View::Lit), false) else { return };
    let mut scene = World::Demo.build(None);
    let ball = scene.find("red sphere").unwrap();
    scene.objects[ball].position.x += 0.05;
    d12.render(&scene, &World::Demo.default_camera(), TIME).unwrap();
    let (moved, adapter) = (d12.pixels().unwrap(), d12.adapter().to_string());
    if saved::CARD.mode(&adapter).unwrap() == saved::Mode::Compare {
        assert!(saved::CARD.check(&adapter, "gpu12-demo-lit", &moved, W).is_err(), "3 levels see a 5 cm move");
    }
}

/// One WARP Direct3D 12 renderer drawing at a time in this process: two
/// drawing at once from two threads crash WARP (a segfault, or a frame that
/// never ends) within a few runs, on this branch and before the port alike;
/// one at a time (43 runs) and on the card at once (25 runs) never did. The
/// engine draws from one thread.
fn warp_alone() -> std::sync::MutexGuard<'static, ()> {
    static WARP: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WARP.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn direct3d_12_draws_what_the_cpu_draws_on_warp() {
    let _alone = warp_alone();
    check(true);
}

/// Without shadows WARP draws the same bits every time: held to what it drew before bit for bit.
#[test]
fn without_shadows_warp_draws_what_the_cpu_draws_and_the_same_bits_as_before() {
    let _alone = warp_alone();
    let s = RenderSettings { shadows: false, ..settings(View::Lit) };
    let Some(mut d12) = open12(s, true) else { return };
    let physical = scenes().into_iter().filter(|s| s.0.starts_with("physical sky") || s.0 == "fog");
    let worlds =
        [World::Demo, World::Textured { objects: 600 }].map(|w| (w.name().into(), w.build(None), w.default_camera()));
    let mut changed = Vec::new();
    for (name, scene, camera) in worlds.into_iter().chain(physical) {
        d12.render(&scene, &camera, TIME).unwrap();
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        let warp = d12.pixels().unwrap();
        close(cpu.pixels(), &warp, &format!("WARP without shadows {name}"), WARP_PLAIN);
        let what = file_name(&format!("gpu12 no shadows {name}"));
        changed.extend(saved::WARP.check(d12.adapter(), &what, &warp, W).err());
    }
    saved::assert_none(&changed, "gpu12");
}

#[test]
fn the_sky_view_table_is_marched_only_when_the_sun_moves() {
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let mut scene = World::Demo.build(None);
    scene.env.atmosphere.physical = true;
    let camera = World::Demo.default_camera();
    for _ in 0..5 {
        gpu.render(&scene, &camera, TIME).unwrap();
    }
    assert_eq!(gpu.sky_marches(), 1, "a still sun marches once");
    scene.env.sun_dir = lumel::math::Vec3::new(0.3, 0.5, -0.8).normalize();
    gpu.render(&scene, &camera, TIME).unwrap();
    assert_eq!(gpu.sky_marches(), 2, "a moved sun marches again");
}

#[test]
fn several_panes_and_a_moving_world_match_the_cpu() {
    use lumel::render::Pane;
    let s = settings(View::Lit);
    let Some(mut d12) = open12(s, false) else { return };
    let mut cpu = Renderer::with_settings(W, H, s);
    let scene = STRESS.build(None);
    let mut changed = Vec::new();
    for i in 0..12 {
        let time = i as f32 / 3.0;
        let (a, b) = (STRESS.orbit_camera(time), STRESS.orbit_camera(time + 5.0));
        let mut right = Pane::full(b);
        right.viewport = lumel::camera::Viewport { x: 0.5, y: 0.25, width: 0.5, height: 0.5 };
        let panes = [Pane::full(a), right];
        d12.render_panes(&scene, &panes, time).unwrap();
        cpu.render_panes(&scene, &panes, time);
        let card = d12.pixels().unwrap();
        close(cpu.pixels(), &card, &format!("frame {i}"), PANES);
        changed.extend(saved::CARD.check(d12.adapter(), &format!("gpu12-panes-{i}"), &card, W).err());
    }
    saved::assert_none(&changed, "gpu12");
}

#[test]
fn films_and_spinners_match_the_cpu() {
    use lumel::render::{Auto, Film, Grade, Lens};
    let s = settings(View::Lit);
    let Some(mut d12) = open12(s, false) else { return };
    let mut cpu = Renderer::with_settings(W, H, s);
    // The film's passes: the meter, the glow's chain, the grade's table and the lens.
    let auto = Film { auto: Auto { on: true, ..Auto::default() }, ..Film::default() };
    let graded = Grade { contrast: 1.25, gain: [1.1, 1.0, 0.9], saturation: 1.3, ..Grade::default() };
    let lens =
        Lens { vignette: 0.4, chromatic_aberration: 0.8, grain: 0.2, distortion: [-0.15, 0.03], ..Lens::default() };
    let films = [
        ("auto", auto),
        ("graded", Film { grade: graded, ..Film::default() }),
        ("lens and bloom", Film { lens, bloom: 0.2, ..auto }),
    ];
    let demo = World::Demo.build(None);
    let mut changed = Vec::new();
    let mut held = |d12: &mut D3d12Renderer, cpu: &Renderer, what: String| {
        let card = d12.pixels().unwrap();
        close(cpu.pixels(), &card, &what, FILMS);
        changed.extend(saved::CARD.check(d12.adapter(), &file_name(&format!("gpu12 {what}")), &card, W).err());
    };
    for (name, film) in films {
        // A few frames: auto exposure adapts from the first, so every frame must agree.
        for i in 0..3 {
            let camera = Camera { film, ..World::Demo.default_camera() };
            d12.render(&demo, &camera, i as f32).unwrap();
            cpu.render(&demo, &camera, i as f32);
            held(&mut d12, &cpu, format!("{name} frame {i}"));
        }
    }
    // Every object of a world big enough to cull on the card turning on the card.
    let mut spinning = STRESS.build(None);
    for (i, o) in spinning.objects.iter_mut().enumerate() {
        o.spin = lumel::math::Vec3::new(0.0, 0.5 + (i % 7) as f32 * 0.1, 0.2);
    }
    for i in 0..6 {
        let (camera, time) = (STRESS.orbit_camera(i as f32), i as f32 * 0.7);
        d12.render(&spinning, &camera, time).unwrap();
        cpu.render(&spinning, &camera, time);
        held(&mut d12, &cpu, format!("spinners frame {i}"));
    }
    saved::assert_none(&changed, "gpu12");
}

mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    }

    pub struct Counting;

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|a| a.set(a.get() + 1));
            System.alloc(layout)
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout)
        }
    }

    pub fn allocations() -> usize {
        ALLOCATIONS.with(|a| a.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

#[test]
fn a_frame_allocates_nothing_once_the_scene_has_been_drawn() {
    let textured = World::Textured { objects: 1_500 };
    for (world, prepass, rays) in
        [(STRESS, false, false), (textured, false, false), (STRESS, true, false), (STRESS, false, true)]
    {
        let mut scene = world.build(None);
        scene.env.depth_prepass = prepass;
        let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
        // The ray traced shadow (where the card and the build have it): the structures refit each frame.
        if rays && gpu.set_ray_traced_shadows(true).is_err() {
            continue;
        }
        // A few frames first: the ring and the frames in flight settle.
        for i in 0..4 {
            gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
        }
        let before = counting::allocations();
        for i in 1..=60 {
            let time = i as f32 / 2.0;
            gpu.render(&scene, &world.orbit_camera(time), time).unwrap();
        }
        let made = counting::allocations() - before;
        assert_eq!(made, 0, "{} prepass {prepass} rays {rays}: allocations in 60 frames", world.name());
    }
}

#[test]
fn nothing_alive_grows_over_resizes_and_scene_switches() {
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let worlds = [World::Demo, STRESS, World::Textured { objects: 300 }];
    let scenes: Vec<Scene> = worlds.iter().map(|w| w.build(None)).collect();
    let mut after_warm_up = None;
    for round in 0..12 {
        for (w, scene) in worlds.iter().zip(&scenes) {
            // Each scene anew: another meshes id, so every mesh and image uploads again.
            let fresh = if round % 2 == 0 { scene.clone() } else { w.build(None) };
            let size = [(W, H), (200, 120), (W, H)][round % 3];
            gpu.resize(size.0, size.1).unwrap();
            gpu.render(&fresh, &w.orbit_camera(round as f32), round as f32).unwrap();
        }
        gpu.finish().unwrap();
        gpu.render(&scenes[0], &worlds[0].default_camera(), TIME).unwrap();
        gpu.finish().unwrap();
        let usage = gpu.usage();
        match after_warm_up {
            None if round == 2 => after_warm_up = Some(usage),
            Some(first) => assert_eq!(usage, first, "round {round}: something grew"),
            None => {}
        }
    }
}

/// The demo world plus 300 meshes of its own (spheres or boxes, each a different size).
fn many_meshes(spheres: bool) -> Scene {
    use lumel::mesh::Mesh;
    let mut scene = World::Demo.build(None);
    for i in 0..300 {
        let size = 0.05 + i as f32 * 0.0005;
        let mesh = if spheres { Mesh::uv_sphere(size, 6 + i % 5, 8) } else { Mesh::cube(size * 2.0) };
        let id = scene.add_mesh(mesh);
        let material = scene.objects[0].material.clone();
        let (x, z) = ((i % 20) as f32 * 0.3 - 3.0, (i / 20) as f32 * -0.3);
        scene.add(lumel::scene::Object::new(id, material).at(x, 0.4, z));
    }
    scene
}

#[test]
fn new_meshes_take_ranges_of_a_few_blocks_and_gone_ones_are_reused() {
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let camera = World::Demo.default_camera();
    let mut blocks = Vec::new();
    for round in 0..10 {
        // A fresh build each time: another meshes id, so all 300 go and come again.
        gpu.render(&many_meshes(round % 2 == 0), &camera, TIME).unwrap();
        gpu.finish().unwrap();
        blocks.push(gpu.usage().mesh_blocks);
    }
    // 600 meshes' worth of ranges (each a buffer of its own before) live in at most 2 blocks: one
    // drawn from, one whose ranges wait for the card; given back, they are taken again.
    assert!(blocks.iter().all(|&b| b <= 2), "blocks held each round: {blocks:?}");
    assert_eq!(blocks[4..], blocks[2..8], "blocks held stop changing: {blocks:?}");
    // Ranges taken again hold the right bytes: the same picture as a fresh renderer's.
    let mut fresh = open12(settings(View::Lit), false).unwrap();
    fresh.render(&many_meshes(false), &camera, TIME).unwrap();
    gpu.render(&many_meshes(false), &camera, TIME).unwrap();
    assert!(gpu.pixels().unwrap() == fresh.pixels().unwrap(), "reused ranges draw what new ones do");
}

/// A big scene, then a small one whose meshes never change: the big scene's ranges are
/// given back within a few frames and its blocks let go of, not held for good.
#[test]
fn a_big_scenes_blocks_are_let_go_under_a_small_scene_that_never_changes() {
    use lumel::mesh::Mesh;
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let camera = World::Demo.default_camera();
    // A big shape (about 6 MB) added a frame: each past the room the blocks have left, so the
    // big scene spreads over blocks of growing size.
    let (mut big, shape) = (World::Demo.build(None), Mesh::uv_sphere(1.0, 256, 512));
    for _ in 0..5 {
        big.add_mesh(shape.clone());
        gpu.render(&big, &camera, TIME).unwrap();
        gpu.finish().unwrap();
    }
    let grown = gpu.usage().mesh_blocks;
    assert!(grown >= 4, "the big scene took {grown} blocks");
    let small = World::Demo.build(None);
    let mut held = Vec::new();
    for _ in 0..4 {
        gpu.render(&small, &camera, TIME).unwrap();
        gpu.finish().unwrap();
        held.push(gpu.usage().mesh_blocks);
    }
    // Left: the first block (it holds the zeros every mesh without UVs reads, made once), the
    // small scene's, and one kept empty for the next scene. Held for good, all 4 stayed.
    assert!(held[3] <= 3, "blocks held after the big scene's {grown}: {held:?}");
}

#[test]
fn a_big_worlds_first_frame_does_not_size_the_ring() {
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let world = World::Stress { objects: 50_000 };
    let scene = world.build(None);
    for i in 0..3 {
        gpu.render(&scene, &world.orbit_camera(i as f32), i as f32).unwrap();
    }
    // A frame writes about 2.7 MB (its instances); the 4.8 MB material table goes in once,
    // through its own staging buffer, so the ring stops at 4 MB a frame instead of 8.
    let ring = gpu.usage().ring_bytes;
    assert!(ring < 8 << 20, "{ring} bytes a frame");
    // Changing some materials uploads only the rows between them, and draws as a fresh renderer does.
    let camera = world.default_camera();
    let mut scene = scene;
    gpu.render(&scene, &camera, TIME).unwrap();
    let before = gpu.pixels().unwrap();
    for o in scene.objects.iter_mut().skip(20_000).step_by(97).take(60) {
        o.material.color = lumel::math::Vec3::new(1.0, 0.1, 0.6);
    }
    gpu.render(&scene, &camera, TIME).unwrap();
    assert_eq!(gpu.usage().ring_bytes, ring, "a few changed rows don't grow the ring");
    let mut fresh = open12(settings(View::Lit), false).unwrap();
    fresh.render(&scene, &camera, TIME).unwrap();
    let after = gpu.pixels().unwrap();
    assert!(after != before, "a changed material shows");
    assert!(after == fresh.pixels().unwrap(), "the changed rows went where they belong");
}

#[test]
fn a_resized_renderer_draws_like_a_new_one() {
    let s = settings(View::Lit);
    let Some(mut resized) = D3d12Renderer::headless(64, 36, s, false).ok() else { return };
    let scene = World::Demo.build(None);
    let camera = World::Demo.default_camera();
    resized.render(&scene, &camera, TIME).unwrap();
    resized.resize(W, H).unwrap();
    resized.render(&scene, &camera, TIME).unwrap();
    let mut fresh = open12(s, false).unwrap();
    fresh.render(&scene, &camera, TIME).unwrap();
    assert!(resized.pixels().unwrap() == fresh.pixels().unwrap());
    // A size no card can make fails, and the renderer keeps drawing at the old one, leaking nothing.
    let before = resized.usage();
    assert!(resized.resize(1 << 20, 64).is_err());
    assert_eq!((resized.width(), resized.height(), resized.usage()), (W, H, before));
    resized.render(&scene, &camera, TIME).unwrap();
    assert!(resized.pixels().unwrap() == fresh.pixels().unwrap());
}

#[test]
fn every_pipeline_state_is_made_before_the_first_frame() {
    use lumel::ui::{Part, Quad};
    let Some(mut gpu) = open12(settings(View::Lit), false) else { return };
    let (made, all) = gpu.pipelines_made();
    assert_eq!(made, all, "made up front");
    // Fog, the physical sky, bloom, auto exposure, see-through objects, particles and cutouts,
    // the per-pixel outputs' view, then panels, shapes and text over it: none makes another.
    for name in ["fog", "showcase", "glass", "particles", "exposure", "cutout"] {
        let (file, _) = lumel::scene_file::read(&format!("scenes/{name}.scene")).unwrap();
        let scene = file.build(std::path::Path::new("scenes")).unwrap();
        gpu.render(&scene, &file.start_camera(), TIME).unwrap();
    }
    gpu.settings = settings(View::Normals);
    gpu.render(&World::Demo.build(None), &World::Demo.default_camera(), TIME).unwrap();
    let font = lumel::font::Font::parse(&std::fs::read("scenes/fonts/SourceSans3-Regular.ttf").unwrap()).unwrap();
    let layout = std::sync::Arc::new(lumel::text::layout(&font, 14.0, "Score 12", None, lumel::text::Align::Left));
    let ink = lumel::ui::text_adapter::ink(&layout);
    let text = lumel::ui::Text { layout, x: 12, y: 10, color: 0xffffff, alpha: 255, ink, clip: None };
    let r = lumel::ui::shape::RoundBox::from_px([40.0, 40.0, 90.0, 70.0], [4.0; 4]);
    let paint = lumel::ui::shape::Paint::Solid([200, 70, 120, 230]);
    let shape = lumel::ui::shape::Shape::new(lumel::ui::shape::ShapeKind::Fill, [40, 40, 90, 70], r, paint);
    let mut frame = lumel::ui::Frame::default();
    frame.parts.push(Part::Panels(vec![Quad { x0: 8, y0: 8, x1: 100, y1: 30, rgba: [20, 30, 40, 200] }]));
    frame.parts.push(Part::Shapes(vec![shape]));
    frame.parts.push(Part::Text(vec![text]));
    gpu.draw_ui(&frame, &mut lumel::text::Glyphs::default()).unwrap();
    gpu.pixels().unwrap();
    assert_eq!(gpu.pipelines_made(), (all, all), "no frame made a pipeline state of its own");
}
