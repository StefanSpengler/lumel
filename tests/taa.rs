//! Temporal anti-aliasing on Direct3D 12 against the CPU reference
//! (`render::taa`, `gpu12/taa.rs`): the same frames, still and turning, give
//! the same picture within a few levels, on the card and on WARP.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::taa::Method;
use lumel::render::{RenderSettings, Renderer};
use std::sync::{Mutex, MutexGuard};

const W: usize = 320;
const H: usize = 180;

/// Held by every test that draws on WARP: two WARP Direct3D 12 renderers drawing at once crash it.
fn warp_alone() -> MutexGuard<'static, ()> {
    static WARP: Mutex<()> = Mutex::new(());
    WARP.lock().unwrap_or_else(|e| e.into_inner())
}

fn temporal(turn: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.yaw += turn;
    c.film.antialiasing = Method::Taa;
    c
}

/// The pixels off by more than 3 levels and the mean difference after
/// `frames` frames, the camera turning `turn` radians a frame.
fn difference(software: bool, frames: usize, turn: f32) -> (usize, f64, String) {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut cpu = Renderer::with_settings(W, H, settings);
    let mut gpu = D3d12Renderer::headless(W, H, settings, software).expect("a device opens");
    for i in 0..frames {
        let camera = temporal(turn * i as f32);
        cpu.render(&scene, &camera, 1.0);
        gpu.render(&scene, &camera, 1.0).expect("the frame draws");
    }
    let d = compare(cpu.pixels(), &gpu.pixels().expect("the pixels read back"), W, 3);
    (d.different, d.mean, format!("Direct3D 12 {}", gpu.adapter()))
}

#[test]
fn temporal_frames_match_the_cpu_on_the_card_and_on_warp() {
    let _warp = warp_alone();
    for software in [false, true] {
        // A single frame is left out: one jitter can put the demo's far ground edge right on a
        // row of pixel centres, which the two rasterizers round differently (0.5% of pixels on
        // one card).
        // Measured (2026-12-10), settled and turning: at worst 105 pixels, mean 0.055 on the
        // RTX 3060 Ti; 103, 0.064 on WARP. About 10% over.
        let most = if software { (114, 0.071) } else { (116, 0.061) };
        for (frames, turn) in [(8, 0.0), (10, 0.004)] {
            let (different, mean, adapter) = difference(software, frames, turn);
            println!("{adapter}, {frames} frames turning {turn}: {different} pixels differ, mean {mean:.3}");
            assert!(
                different <= most.0 && mean <= most.1,
                "{adapter}, {frames} frames turning {turn}: {different} differ, mean {mean} (at most {most:?})"
            );
        }
    }
}

#[test]
fn the_cards_histories_start_again_after_a_frame_without_and_in_another_scene() {
    let _warp = warp_alone();
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let scene = World::Demo.build(None);
    let mut off = temporal(0.0);
    off.film.antialiasing = Method::Fxaa;
    let mut gpu = D3d12Renderer::headless(W, H, settings, true).expect("a device opens");
    assert_eq!(gpu.taa_frames(0), 0, "no history before a temporal frame");
    // Each step: the scene and camera, then the frames the history holds after it.
    let other = World::Demo.build(None);
    let steps = [(&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&scene, temporal(0.0), 3)]
        .into_iter()
        .chain([(&scene, off, 0), (&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&other, temporal(0.0), 1)]);
    for (k, (world, camera, frames)) in steps.enumerate() {
        gpu.render(world, &camera, 1.0).unwrap();
        if frames > 0 {
            assert_eq!(gpu.taa_frames(0), frames, "step {k}");
        }
    }
}

#[test]
fn a_temporal_camera_changes_the_cards_picture() {
    let _warp = warp_alone();
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut taa = D3d12Renderer::headless(W, H, settings, true).expect("a device opens");
    for _ in 0..8 {
        taa.render(&scene, &temporal(0.0), 1.0).expect("the frame draws");
    }
    let temporal_picture = taa.pixels().unwrap();
    let mut fxaa = D3d12Renderer::headless(W, H, settings, true).expect("a device opens");
    fxaa.render(&scene, &World::Demo.default_camera(), 1.0).expect("the frame draws");
    let d = compare(&temporal_picture, &fxaa.pixels().unwrap(), W, 3);
    assert!(d.different > 100, "only {} pixels differ", d.different);
}
