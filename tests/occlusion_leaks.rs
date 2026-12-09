//! Occlusion culling's card resources (`src/gpu/occlusion.rs`) come and go
//! with what they serve: the pyramid is made again at each new size, the
//! read-back ring once, nothing per frame, and all of it goes with a world.
//! Its own test binary, so nothing else in the process moves the numbers.

#![cfg(windows)]

use lumel::demo::World;
use lumel::game::Game;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::RenderSettings;
use lumel::sys::{com, memory};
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

/// 50 rounds of resizing, turning occlusion off and on, and switching
/// worlds under one renderer: after the first 5, the COM references, the
/// handles and the heap stay where they were, and dropping the renderer
/// releases every reference. The process's private bytes and video memory
/// are printed, not judged: the driver's pools grow by a few MB now and then
/// over resizes with occlusion off too, then settle.
#[test]
fn resizing_toggling_and_switching_worlds_leaves_nothing_behind() {
    let make =
        |software| GpuRenderer::headless(320, 180, RenderSettings::default(), GpuOptions { software, debug: false });
    let mut gpu = make(false).or_else(|_| make(true)).expect("a device opens");
    let (file, _, textures) = lumel::scene_file::read_with_images("scenes/city.scene").unwrap();
    let game = Game::from_scene_file_with(&file, std::path::Path::new("scenes"), &textures).unwrap();
    let mut city = game.scene().clone();
    let stress = World::Stress { objects: 5_000 };
    let other = stress.build(None);
    let mut round = |i: usize| {
        for k in 0..12 {
            if k % 4 == 0 {
                let size = [(320, 180), (400, 240), (640, 360)][(i + k / 4) % 3];
                gpu.resize(size.0, size.1).unwrap();
            }
            // On long enough to turn on, then off, then on again.
            city.env.occlusion_culling = !(6..9).contains(&k);
            gpu.render(&city, &file.orbit_camera(k as f32 * 0.1), 0.0).unwrap();
        }
        // Another world and back: everything the renderer kept for the city goes.
        for k in 0..3 {
            gpu.render(&other, &stress.orbit_camera(k as f32), 0.0).unwrap();
        }
        gpu.finish().unwrap();
    };
    let held = || {
        let m = memory::now().expect("the process's memory");
        let mb = |b: f64| (b / 1048576.0 * 10.0).round() / 10.0;
        let video = mb(memory::video_memory().unwrap_or(0) as f64);
        (com::live(), m.handles, LIVE_BYTES.load(Ordering::Relaxed), mb(m.private_bytes as f64), video)
    };
    (0..5).for_each(&mut round);
    let start = held();
    (5..50).for_each(&mut round);
    let end = held();
    println!("after 5 rounds {start:?}, after 50 {end:?} (COM references, handles, heap bytes, private MB, video MB)");
    assert_eq!(end.0, start.0, "COM references held");
    assert!(end.1 <= start.1 + 4, "handles: {start:?} then {end:?}");
    assert!(end.2 - start.2 < 64 * 1024, "the heap grew by {} bytes over 45 rounds", end.2 - start.2);
    drop(gpu);
    assert_eq!(com::live(), 0, "dropping the renderer releases every reference it held");
}
