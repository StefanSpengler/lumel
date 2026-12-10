//! Depth of field on Direct3D 12 against the CPU reference (`render::dof`,
//! `gpu12/dof.rs`): set focus, autofocus and a bladed aperture give the same
//! picture within a few levels, on the card and on WARP, and it does blur.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{RenderSettings, Renderer};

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

/// The pixels off by more than 3 levels and the mean difference, on a `w` x `h` picture.
fn difference(software: bool, camera: &Camera, (w, h): (usize, usize)) -> (usize, f64, String) {
    let scene = World::Demo.build(None);
    let settings = RenderSettings { threads: 4, ..RenderSettings::default() };
    let mut cpu = Renderer::with_settings(w, h, settings);
    let mut gpu = D3d12Renderer::headless(w, h, settings, software).expect("a device opens");
    cpu.render(&scene, camera, 1.0);
    gpu.render(&scene, camera, 1.0).expect("the frame draws");
    let d = compare(cpu.pixels(), &gpu.pixels().expect("the pixels read back"), w, 3);
    (d.different, d.mean, format!("Direct3D 12 {}", gpu.adapter()))
}

#[test]
fn depth_of_field_matches_the_cpu_on_direct3d_12() {
    for software in [false, true] {
        for (camera, size) in
            [(lens(false, 0.0), (320, 180)), (lens(true, 6.0), (320, 180)), (lens(false, 5.0), (321, 181))]
        {
            let (different, mean, adapter) = difference(software, &camera, size);
            // Against the same picture without depth of field: what blurring adds to the
            // difference the two already have. Measured (2026-12-10): at most 22 pixels and 0.005
            // of mean more on the RTX 3060 Ti, 20 and 0.002 on WARP.
            let mut sharp = camera;
            sharp.film.dof.on = false;
            let (base, base_mean, _) = difference(software, &sharp, size);
            let d = camera.film.dof;
            let what = format!("{adapter}, {size:?} autofocus {} blades {}", d.autofocus, d.blades);
            println!(
                "{what}: {different} pixels differ, mean {mean:.3} (without depth of field {base}, {base_mean:.3})"
            );
            let more = if software { (23, 0.007) } else { (25, 0.01) };
            assert!(
                different <= base + more.0 && mean <= base_mean + more.1,
                "{what}: {different} differ, mean {mean} (without depth of field {base}, {base_mean}; at most \
                 {more:?} more)",
            );
        }
    }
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
