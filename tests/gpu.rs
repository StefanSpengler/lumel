//! The graphics card renderer against the CPU reference: the same scene,
//! camera and settings must give the same picture within a few levels.
//! Runs on the graphics card if the PC has one, and always on WARP
//! (Windows' software rasterizer), so it also runs on PCs without one.

#![cfg(windows)]

use lumel::compare::{compare, Difference};
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::{RenderSettings, Renderer, View};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;
/// The stress world, small enough for a quick test but with most of it out of view.
const STRESS: World = World::Stress { objects: 1_500 };

fn settings(view: View, boxes: bool) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes }
}

fn cpu_picture(world: World, settings: RenderSettings) -> Vec<u32> {
    let mut r = Renderer::with_settings(W, H, settings);
    r.render(&world.build(None), &world.default_camera(), TIME);
    r.pixels().to_vec()
}

fn gpu_picture(world: World, gpu: &mut GpuRenderer) -> Vec<u32> {
    gpu.render(&world.build(None), &world.default_camera(), TIME).expect("the frame draws");
    gpu.pixels().expect("the pixels read back")
}

fn open(settings: RenderSettings, software: bool) -> GpuRenderer {
    let gpu = GpuRenderer::headless(W, H, settings, GpuOptions { software, debug: false }).expect("a device opens");
    // Without a working graphics card the hardware tests quietly run on WARP;
    // LUMEL_EXPECT_GPU=1 (set by verify.ps1 on a PC with one) makes that a failure.
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    gpu
}

/// How far the card may be from the CPU: the share of pixels off by more
/// than 3 levels, and the average difference. Measured at 320x180: at most
/// 0.02% of pixels (edges the two round differently), and 0.8% with the boxes
/// on (the ends of the box lines). Leaving out the shadows, the smoothing or
/// the boxes changes 4-8% of the pixels, so each of those fails here.
fn allowed(boxes: bool) -> (f64, f64) {
    if boxes {
        (0.015, 1.5)
    } else {
        (0.005, 0.5)
    }
}

fn check(software: bool) {
    // Every view of the demo, with and without boxes; the stress world lit and by object.
    let demo = View::ALL.into_iter().flat_map(|view| [(World::Demo, view, false), (World::Demo, view, true)]);
    let stress = [(STRESS, View::Lit, false), (STRESS, View::Objects, false), (STRESS, View::Shadow, false)];
    for (world, view, boxes) in demo.chain(stress) {
        let s = settings(view, boxes);
        let mut gpu = open(s, software);
        let d: Difference = compare(&cpu_picture(world, s), &gpu_picture(world, &mut gpu), W, 3);
        let share = d.different as f64 / (W * H) as f64;
        let what = format!(
            "{} {} {view:?} boxes={boxes}: {} pixels differ, mean {:.3}",
            gpu.adapter(),
            world.name(),
            d.different,
            d.mean
        );
        let (most, mean) = allowed(boxes);
        assert!(share <= most && d.mean <= mean, "{what}");
    }
}

#[test]
fn every_view_matches_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn every_view_matches_the_cpu_on_warp() {
    check(true);
}

#[test]
fn sliding_objects_match_the_cpu_and_move_on_the_card() {
    // Movers going back and forth, spinning too, seen while they move (culling picks their slid places).
    let text = "lumel level 1\nstart 0 2 7 look 0 1 0\nobject lift\n  shape box\n  at -2 0.5 0\n  mover -2 3 0 1.5\n  \
        spin 0 1 0\nobject runner\n  shape ball\n  at -4 1 -2\n  size 0.6\n  mover 4 1 -2 2\n  color 0.9 0.2 0.1\n\
        object floor\n  shape grid 20 8\n  checker 0.8 0.8 0.8 0.2 0.2 0.2 1\n";
    let level = lumel::level::parse(text).0;
    let scene = level.build(std::path::Path::new(".")).unwrap();
    let camera = level.start_camera();
    let mut pictures = Vec::new();
    for time in [0.4, 1.3] {
        let mut cpu = Renderer::with_settings(W, H, settings(View::Lit, false));
        cpu.render(&scene, &camera, time);
        let mut gpu = open(settings(View::Lit, false), false);
        gpu.render(&scene, &camera, time).unwrap();
        let card = gpu.pixels().unwrap();
        let d = compare(cpu.pixels(), &card, W, 3);
        let (most, mean) = allowed(false);
        assert!(d.different as f64 / (W * H) as f64 <= most && d.mean <= mean, "at {time}: {d:?}");
        pictures.push(card);
    }
    assert!(pictures[0] != pictures[1], "they moved");
}

#[test]
fn a_new_scene_on_the_same_renderer_draws_like_a_fresh_one() {
    // The window keeps its renderer when a level reloads: fewer and different meshes.
    let small = "lumel level 1\nstart 0 2 7 look 0 1 0\nobject floor\n  shape grid 30 20\n\
        object ball\n  shape ball\n  at 1 1 0\n";
    let level = lumel::level::parse(small).0;
    let b = level.build(std::path::Path::new(".")).unwrap();
    let camera = level.start_camera();
    let mut reused = open(settings(View::Lit, false), false);
    gpu_picture(World::Demo, &mut reused);
    reused.render(&b, &camera, TIME).unwrap();
    let mut fresh = open(settings(View::Lit, false), false);
    fresh.render(&b, &camera, TIME).unwrap();
    assert!(reused.pixels().unwrap() == fresh.pixels().unwrap(), "the old scene's meshes stayed on the card");
    // As many meshes as before, one of them different: a smaller floor.
    let level = lumel::level::parse(&small.replace("grid 30 20", "grid 6 20")).0;
    let c = level.build(std::path::Path::new(".")).unwrap();
    reused.render(&c, &camera, TIME).unwrap();
    let mut fresh = open(settings(View::Lit, false), false);
    fresh.render(&c, &camera, TIME).unwrap();
    let (old, new) = (reused.pixels().unwrap(), fresh.pixels().unwrap());
    assert!(old == new, "the old floor stayed on the card");
}

#[test]
fn culling_never_changes_the_picture() {
    // From inside the world, looking out over it, with its edges in view: most
    // objects are culled, and many sit right on the edge of a view.
    for (world, time) in [(STRESS, 3.0), (World::Demo, 7.0)] {
        let scene = world.build(None);
        let camera = world.orbit_camera(time);
        for view in [View::Lit, View::Objects] {
            let mut culled = open(settings(view, false), false);
            culled.render(&scene, &camera, time).unwrap();
            let mut everything = open(settings(view, false), false);
            everything.set_culling(false);
            everything.render(&scene, &camera, time).unwrap();
            let same = culled.pixels().unwrap() == everything.pixels().unwrap();
            assert!(same, "{} {view:?}: culling changed pixels", world.name());
        }
    }
}

/// Counts the heap allocations each thread makes, to prove a frame makes none.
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

    /// Allocations made on this thread so far.
    pub fn allocations() -> usize {
        ALLOCATIONS.with(|a| a.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

#[test]
fn a_frame_allocates_nothing_once_the_scene_has_been_drawn() {
    let scene = STRESS.build(None);
    let mut gpu = open(settings(View::Lit, false), false);
    gpu.render(&scene, &STRESS.orbit_camera(0.0), 0.0).unwrap();
    let before = counting::allocations();
    // All the way round: what is in view changes completely.
    for i in 1..=60 {
        let time = i as f32 / 2.0;
        gpu.render(&scene, &STRESS.orbit_camera(time), time).unwrap();
    }
    assert_eq!(counting::allocations() - before, 0, "allocations in 60 frames");
}

#[test]
fn the_same_frame_twice_gives_the_same_pixels() {
    let mut gpu = open(settings(View::Lit, true), false);
    let first = gpu_picture(World::Demo, &mut gpu);
    assert!(first == gpu_picture(World::Demo, &mut gpu));
}

#[test]
fn a_resized_renderer_draws_like_a_new_one() {
    let s = settings(View::Lit, false);
    let mut resized = GpuRenderer::headless(64, 36, s, GpuOptions::default()).unwrap();
    gpu_picture(World::Demo, &mut resized);
    resized.resize(W, H).unwrap();
    assert_eq!((resized.width(), resized.height()), (W, H));
    assert!(gpu_picture(World::Demo, &mut resized) == gpu_picture(World::Demo, &mut open(s, false)));
}

#[test]
fn the_debug_layer_reports_nothing() {
    // Without the Windows "Graphics Tools" feature the layer is missing, the
    // device opens without it, and there is simply nothing to report.
    // More frames than the timer keeps in flight, so reused queries are covered too.
    // The stress world too: many objects, most of them culled; boxes only on the demo.
    let options = GpuOptions { software: false, debug: true };
    for (world, boxes) in [(World::Demo, true), (STRESS, false)] {
        let mut gpu = GpuRenderer::headless(W, H, settings(View::Lit, boxes), options).unwrap();
        let scene = world.build(None);
        for i in 0..20 {
            let time = i as f32 / 2.0;
            gpu.render(&scene, &world.orbit_camera(time), time).unwrap();
        }
        gpu.finish().unwrap();
        gpu_picture(world, &mut gpu);
        assert_eq!(gpu.debug_messages(), Vec::<String>::new(), "{}", world.name());
    }
}
