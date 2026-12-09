//! Depth of field on Direct3D 12 against the CPU reference (`render::dof`,
//! `gpu12/dof.rs`): set focus, autofocus and a bladed aperture give the same
//! picture within a few levels, on the card and on WARP, and it does blur.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::{depth_of_field_warning, D3d12Renderer};
use lumel::render::{Pane, RenderSettings, Renderer};

/// A 68 mm lens (20 degrees on a 24 mm side) at f/1.4 focused at 3 m: up to
/// about 4 pixels of blur at 180 pixels high, near and far.
fn lens(autofocus: bool, blades: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.fov_y = 20f32.to_radians();
    let d = &mut c.film.dof;
    (d.on, d.f_stop, d.focus_distance, d.max_blur) = (true, 1.4, 3.0, 0.05);
    (d.autofocus, d.blades, d.blade_rotation) = (autofocus, blades, 15.0);
    c
}

/// The share of pixels off by more than 3 levels and the mean difference, on a `w` x `h` picture.
fn difference(software: bool, camera: &Camera, (w, h): (usize, usize)) -> (f64, f64, String) {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut cpu = Renderer::with_settings(w, h, settings);
    let mut gpu = D3d12Renderer::headless(w, h, settings, software).expect("a device opens");
    cpu.render(&scene, camera, 1.0);
    gpu.render(&scene, camera, 1.0).expect("the frame draws");
    let d = compare(cpu.pixels(), &gpu.pixels().expect("the pixels read back"), w, 3);
    (d.different as f64 / (w * h) as f64, d.mean, format!("Direct3D 12 {}", gpu.adapter()))
}

#[test]
fn depth_of_field_matches_the_cpu_on_direct3d_12() {
    for software in [false, true] {
        for (camera, size) in
            [(lens(false, 0.0), (320, 180)), (lens(true, 6.0), (320, 180)), (lens(false, 5.0), (321, 181))]
        {
            let (share, mean, adapter) = difference(software, &camera, size);
            // Against the same picture without depth of field: WARP's Direct3D 12 rasterizer
            // draws sun casters a texel apart at some silhouettes (measured 2.4% of pixels,
            // mean 1.17, without it; tests/gpu12.rs allows 4%). Measured with it: at most 0.04
            // percentage points more on the card, 0.25 on WARP, and no higher mean.
            let mut sharp = camera;
            sharp.film.dof.on = false;
            let (base, base_mean, _) = difference(software, &sharp, size);
            let d = camera.film.dof;
            assert!(
                share <= base + 0.005 && mean <= base_mean + 0.1,
                "{adapter}, {size:?} autofocus {} blades {}: {share} differ, mean {mean} \
                 (without depth of field {base}, {base_mean})",
                d.autofocus,
                d.blades
            );
        }
    }
}

#[test]
fn direct3d_11_says_it_draws_no_depth_of_field() {
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let options = GpuOptions { software: true, debug: false };
    let d3d11 = GpuRenderer::headless(64, 64, settings, options).expect("a device opens");
    let d3d12 = D3d12Renderer::headless(64, 64, settings, true).expect("a device opens");
    let (on, off) = ([Pane::full(lens(false, 0.0))], [Pane::full(World::Demo.default_camera())]);
    assert!(depth_of_field_warning(&d3d11, &on).is_some_and(|w| w.contains("Direct3D 11")));
    assert_eq!(depth_of_field_warning(&d3d11, &off), None, "nothing to say without it");
    assert_eq!(depth_of_field_warning(&d3d12, &on), None, "Direct3D 12 draws it");
}

#[test]
fn depth_of_field_blurs_the_cards_picture() {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut on = D3d12Renderer::headless(320, 180, settings, true).expect("a device opens");
    let mut off = D3d12Renderer::headless(320, 180, settings, true).expect("a device opens");
    on.render(&scene, &lens(false, 0.0), 1.0).expect("the frame draws");
    let mut sharp = lens(false, 0.0);
    sharp.film.dof.on = false;
    off.render(&scene, &sharp, 1.0).expect("the frame draws");
    let mut cpu_on = Renderer::with_settings(320, 180, settings);
    let mut cpu_off = Renderer::with_settings(320, 180, settings);
    cpu_on.render(&scene, &lens(false, 0.0), 1.0);
    cpu_off.render(&scene, &sharp, 1.0);
    let cpu = compare(cpu_on.pixels(), cpu_off.pixels(), 320, 3);
    let d = compare(&on.pixels().unwrap(), &off.pixels().unwrap(), 320, 3);
    assert!(d.different > 1000 && cpu.different > 1000, "only {} and {} pixels differ", d.different, cpu.different);
}
