//! Nothing piles up on the graphics card renderer: switching between
//! scenes (objects, images, spinners, see-through objects, shadowed spots)
//! and resizing, again and again on one renderer, leaves as many live
//! Direct3D objects (`sys::com::live`) and as much heap as after
//! the first rounds. One test in its own file: the counts are per process.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{RenderSettings, View};
use lumel::scene::{Light, Scene};
use lumel::sys::com::live;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

/// Heap bytes in use, all threads.
static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The demo world with a see-through object and two spots casting shadows.
fn lit() -> Scene {
    let mut scene = World::Demo.build(None);
    scene.objects[1].opacity = 0.5;
    for x in [-2.0, 2.0] {
        let spot = Light::spot(Vec3::new(x, 4.0, 1.0), Vec3::new(0.0, -1.0, -0.2));
        scene.lights.push(Light { brightness: 30.0, range: 9.0, cone: [20.0, 30.0], shadows: true, ..spot });
    }
    scene
}

/// One round: every scene for a few frames, each at another picture size.
fn round(gpu: &mut GpuRenderer, scenes: &[(Scene, World)]) {
    for (k, (scene, world)) in scenes.iter().enumerate() {
        gpu.resize(160 + 32 * k, 90 + 18 * k).expect("resizes");
        for f in 0..3 {
            let time = f as f32 * 0.4;
            gpu.render(scene, &world.orbit_camera(time), time).expect("the frame draws");
        }
    }
    gpu.finish().expect("the card finishes");
}

#[test]
fn switching_scenes_and_resizing_leaves_nothing_behind() {
    let worlds = [World::Demo, World::Stress { objects: 2_000 }, World::Textured { objects: 300 }, World::Demo];
    let mut scenes: Vec<(Scene, World)> = worlds.iter().map(|w| (w.build(None), *w)).collect();
    scenes[3].0 = lit();
    let settings = RenderSettings { shadows: true, antialias: true, threads: 2, view: View::Lit, boxes: false };
    let mut gpu = GpuRenderer::headless(160, 90, settings, GpuOptions::default()).expect("a device opens");
    for _ in 0..3 {
        round(&mut gpu, &scenes);
    }
    let (objects, heap) = (live(), LIVE_BYTES.load(Ordering::Relaxed));
    let working_set = || lumel::sys::memory::now().map_or(0, |m| m.working_set);
    let memory = working_set();
    for _ in 0..12 {
        round(&mut gpu, &scenes);
    }
    let (objects_after, heap_after) = (live(), LIVE_BYTES.load(Ordering::Relaxed));
    let memory_after = working_set();
    eprintln!(
        "live Direct3D objects {objects} -> {objects_after}, heap {heap} -> {heap_after} bytes, \
         working set {} -> {} MB",
        memory >> 20,
        memory_after >> 20
    );
    assert_eq!(objects_after, objects, "Direct3D objects piled up over 12 rounds");
    assert!(heap_after - heap < 64 * 1024, "the heap grew by {} bytes over 12 rounds", heap_after - heap);
    drop(gpu);
    assert_eq!(live(), 0, "dropping the renderer releases every object it held");
}
