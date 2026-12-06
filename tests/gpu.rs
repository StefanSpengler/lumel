//! The graphics card renderer against the CPU reference: the same scene,
//! camera and settings must give the same picture within a few levels.
//! Runs on the graphics card if the PC has one, and always on WARP
//! (Windows' software rasterizer), so it also runs on PCs without one.

#![cfg(windows)]

use lumel::compare::{compare, Difference};
use lumel::demo;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::{RenderSettings, Renderer, View};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings(view: View, boxes: bool) -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes }
}

fn cpu_picture(settings: RenderSettings) -> Vec<u32> {
    let mut r = Renderer::with_settings(W, H, settings);
    r.render(&demo::build_scene(None), &demo::default_camera(), TIME);
    r.pixels().to_vec()
}

fn gpu_picture(gpu: &mut GpuRenderer) -> Vec<u32> {
    gpu.render(&demo::build_scene(None), &demo::default_camera(), TIME).expect("the frame draws");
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
    for view in View::ALL {
        for boxes in [false, true] {
            let s = settings(view, boxes);
            let mut gpu = open(s, software);
            let d: Difference = compare(&cpu_picture(s), &gpu_picture(&mut gpu), W, 3);
            let share = d.different as f64 / (W * H) as f64;
            let what =
                format!("{} {view:?} boxes={boxes}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
            let (most, mean) = allowed(boxes);
            assert!(share <= most && d.mean <= mean, "{what}");
        }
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
fn the_same_frame_twice_gives_the_same_pixels() {
    let mut gpu = open(settings(View::Lit, true), false);
    let first = gpu_picture(&mut gpu);
    assert!(first == gpu_picture(&mut gpu));
}

#[test]
fn a_resized_renderer_draws_like_a_new_one() {
    let s = settings(View::Lit, false);
    let mut resized = GpuRenderer::headless(64, 36, s, GpuOptions::default()).unwrap();
    gpu_picture(&mut resized);
    resized.resize(W, H).unwrap();
    assert_eq!((resized.width(), resized.height()), (W, H));
    assert!(gpu_picture(&mut resized) == gpu_picture(&mut open(s, false)));
}

#[test]
fn the_debug_layer_reports_nothing() {
    // Without the Windows "Graphics Tools" feature the layer is missing, the
    // device opens without it, and there is simply nothing to report.
    // More frames than the timer keeps in flight, so reused queries are covered too.
    let options = GpuOptions { software: false, debug: true };
    let mut gpu = GpuRenderer::headless(W, H, settings(View::Lit, true), options).unwrap();
    let scene = demo::build_scene(None);
    for i in 0..20 {
        gpu.render(&scene, &demo::orbit_camera(i as f32 / 60.0), i as f32 / 60.0).unwrap();
    }
    gpu.finish().unwrap();
    gpu_picture(&mut gpu);
    assert_eq!(gpu.debug_messages(), Vec::<String>::new());
}
