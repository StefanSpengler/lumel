//! Temporal anti-aliasing on the graphics card against the CPU reference
//! (`render::taa`, `gpu/taa.rs`): the same frames, still and turning, give
//! the same picture within a few levels, on the card and on WARP.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::D3d12Renderer;
use lumel::render::taa::Method;
use lumel::render::{RenderSettings, Renderer};

const W: usize = 320;
const H: usize = 180;

fn temporal(turn: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.yaw += turn;
    c.film.antialiasing = Method::Taa;
    c
}

/// The share of pixels off by more than 3 levels and the mean difference
/// after `frames` frames, the camera turning `turn` radians a frame.
fn difference(software: bool, frames: usize, turn: f32) -> (f64, f64, String) {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut cpu = Renderer::with_settings(W, H, settings);
    let mut gpu = GpuRenderer::headless(W, H, settings, GpuOptions { software, debug: false }).expect("a device opens");
    for i in 0..frames {
        let camera = temporal(turn * i as f32);
        cpu.render(&scene, &camera, 1.0);
        gpu.render(&scene, &camera, 1.0).expect("the frame draws");
    }
    let d = compare(cpu.pixels(), &gpu.pixels().expect("the pixels read back"), W, 3);
    (d.different as f64 / (W * H) as f64, d.mean, gpu.adapter().to_string())
}

/// [`difference`] on Direct3D 12 (WARP when the card has no Direct3D 12).
fn difference12(software: bool, frames: usize, turn: f32) -> (f64, f64, String) {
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
    (d.different as f64 / (W * H) as f64, d.mean, format!("Direct3D 12 {}", gpu.adapter()))
}

#[test]
fn temporal_frames_match_the_cpu_on_direct3d_12() {
    for software in [false, true] {
        for (frames, turn) in [(8, 0.0), (10, 0.004)] {
            let (share, mean, adapter) = difference12(software, frames, turn);
            // WARP's Direct3D 12 rasterizer draws sun casters a texel apart at some silhouettes
            // (tests/gpu12.rs allows it 4%); measured here 1.4%, all on shadow edges.
            let most = if software { 0.04 } else { 0.005 };
            assert!(
                share <= most && mean <= 0.5,
                "{adapter}, {frames} frames turning {turn}: {share} differ, mean {mean}"
            );
        }
    }
}

#[test]
fn temporal_frames_match_the_cpu_on_the_card_and_on_warp() {
    for software in [false, true] {
        // Measured: at most 0.18% of pixels and a mean of 0.064 (settled, and turning). A single
        // frame is left out: one jitter can put the demo's far ground edge right on a row of
        // pixel centres, which the two rasterizers round differently (0.5% of pixels on one card).
        for (frames, turn) in [(8, 0.0), (10, 0.004)] {
            let (share, mean, adapter) = difference(software, frames, turn);
            assert!(
                share <= 0.005 && mean <= 0.5,
                "{adapter}, {frames} frames turning {turn}: {share} differ, mean {mean}"
            );
        }
    }
}

#[test]
fn the_cards_histories_start_again_after_a_frame_without_and_in_another_scene() {
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let scene = World::Demo.build(None);
    let mut off = temporal(0.0);
    off.film.antialiasing = Method::Fxaa;
    let mut d3d11 = GpuRenderer::headless(W, H, settings, GpuOptions { software: true, debug: false }).unwrap();
    let mut d3d12 = D3d12Renderer::headless(W, H, settings, true).expect("a device opens");
    assert!(d3d11.taa_history(0).is_none(), "no history before a temporal frame");
    // Each step: the scene and camera, then the frames both histories hold after it.
    let other = World::Demo.build(None);
    let steps = [(&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&scene, temporal(0.0), 3)]
        .into_iter()
        .chain([(&scene, off, 0), (&scene, temporal(0.0), 1), (&scene, temporal(0.0), 2), (&other, temporal(0.0), 1)]);
    for (k, (world, camera, frames)) in steps.enumerate() {
        d3d11.render(world, &camera, 1.0).unwrap();
        d3d12.render(world, &camera, 1.0).unwrap();
        if frames > 0 {
            assert_eq!((d3d11.taa_frames(0), d3d12.taa_frames(0)), (frames, frames), "step {k}");
        }
    }
    assert!(d3d11.taa_history(0).is_some(), "the history the other passes read");
}

#[test]
fn a_temporal_camera_changes_the_cards_picture() {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let options = GpuOptions { software: true, debug: false };
    let mut taa = GpuRenderer::headless(W, H, settings, options).expect("a device opens");
    let mut fxaa = GpuRenderer::headless(W, H, settings, options).expect("a device opens");
    for _ in 0..8 {
        taa.render(&scene, &temporal(0.0), 1.0).expect("the frame draws");
    }
    fxaa.render(&scene, &World::Demo.default_camera(), 1.0).expect("the frame draws");
    let d = compare(&taa.pixels().unwrap(), &fxaa.pixels().unwrap(), W, 3);
    assert!(d.different > 100, "only {} pixels differ", d.different);
}
