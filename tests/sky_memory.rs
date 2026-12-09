//! The physical sky holds its memory flat: changing every sky setting and
//! resizing the picture over and over, after a warm-up, leaves the same
//! number of card objects alive (`sys::com::live`), the same heap (counted by
//! this binary's allocator) and about the same working set. One test, so
//! nothing else in this binary allocates meanwhile.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

struct Counting;

static HEAP: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HEAP.fetch_add(layout.size() as isize, Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HEAP.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        HEAP.fetch_add(new_size as isize - layout.size() as isize, Ordering::Relaxed);
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[repr(C)]
#[derive(Default)]
struct Counters {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
}

/// This process's working set, in megabytes.
fn working_set() -> f64 {
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.working_set as f64 / (1024.0 * 1024.0)
}

const SETTINGS: RenderSettings =
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };

/// Variant `k` of the demo's sky: the sun, Mie's g and the sun's light every
/// time, the air (and so every table) every fourth, and once the gradient.
fn sky(k: usize) -> Scene {
    let mut scene = World::Demo.build(None);
    let f = k as f32;
    let (s, c) = (f * 3.7 - 5.0).to_radians().sin_cos();
    let env = &mut scene.env;
    env.sun_dir = Vec3::new(c * (f * 0.7).sin(), s, c * (f * 0.7).cos());
    let (a, air) = (&mut env.atmosphere, (k / 4) as f32);
    a.physical = k != 10;
    a.mie_g = 0.6 + 0.03 * f;
    a.sun = Vec3::splat(1.0 + 0.1 * f);
    a.rayleigh = a.rayleigh * (1.0 + 0.05 * air);
    a.ozone = a.ozone * (1.0 + 0.1 * air);
    a.ground_albedo = Vec3::splat(0.1 + 0.05 * air);
    a.height = 80.0 + 10.0 * air;
    a.aerial_scale = [1.0, 30.0, 0.0][k % 3];
    scene
}

const SIZES: [(usize, usize); 4] = [(320, 180), (200, 120), (480, 270), (96, 64)];

#[test]
fn the_sky_settings_and_resizes_leave_no_memory_behind() {
    let camera = World::Demo.default_camera();
    let mut gpu = GpuRenderer::headless(320, 180, SETTINGS, GpuOptions { software: false, debug: false })
        .expect("a device opens");
    let mut cpu = Renderer::with_settings(160, 90, SETTINGS);
    let scenes: Vec<Scene> = (0..12).map(sky).collect();
    let round = |gpu: &mut GpuRenderer, cpu: &mut Renderer| {
        for (k, scene) in scenes.iter().enumerate() {
            let (w, h) = SIZES[k % SIZES.len()];
            gpu.resize(w, h).expect("the card resizes");
            gpu.render(scene, &camera, 1.0).expect("the frame draws");
            gpu.pixels().expect("the pixels read back");
            cpu.render(scene, &camera, 1.0);
        }
    };
    // Warm-up: every size, every kind of change and every lazily made object once.
    round(&mut gpu, &mut cpu);
    round(&mut gpu, &mut cpu);
    let (objects, heap, set) = (lumel::sys::com::live(), HEAP.load(Ordering::Relaxed), working_set());
    for _ in 0..4 {
        round(&mut gpu, &mut cpu);
    }
    let (objects2, heap2, set2) = (lumel::sys::com::live(), HEAP.load(Ordering::Relaxed), working_set());
    println!(
        "after warm-up / after 48 more changes and resizes: card objects {objects} / {objects2}, \
         heap {heap} / {heap2} bytes, working set {set:.1} / {set2:.1} MB"
    );
    assert_eq!(objects2, objects, "card objects alive");
    // The same scene ends both, so the same tables are held: the heap is back where it was
    // (measured: to the byte; the slack is for a thread's buffers).
    assert!((heap2 - heap).abs() < 64 * 1024, "heap {heap} -> {heap2} bytes");
    assert!(set2 - set < 16.0, "working set {set:.1} -> {set2:.1} MB");
}
