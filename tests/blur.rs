//! Motion blur (`render::blur`, `gpu12/blur.rs`) on the demo world with its spinners made fast: still
//! frames are exactly the unblurred picture, a turning camera and spinners smear along their motion, and
//! Direct3D 12 matches the CPU. With `LUMEL_BLUR_PICTURES=DIR` set the pictures are saved there, at
//! `LUMEL_BLUR_SIZE=960x540` if given, for looking at.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::{motion_blur_warning, D3d12Renderer};
use lumel::render::blur::Source;
use lumel::render::{Pane, RenderSettings, Renderer};

/// The frame before's time: one step earlier.
const THEN: f32 = 1.0 - 1.0 / 60.0;

fn size() -> (usize, usize) {
    let given = std::env::var("LUMEL_BLUR_SIZE").ok();
    let parsed =
        given.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    parsed.unwrap_or((320, 180))
}

/// The demo with its spinners (a cube and a ring) turning 20 times faster: about 10 radians a second.
fn demo() -> lumel::scene::Scene {
    let mut scene = World::Demo.build(None);
    scene.objects.iter_mut().for_each(|o| o.spin = o.spin * 20.0);
    scene
}

fn settings() -> RenderSettings {
    RenderSettings { threads: 4, ..RenderSettings::default() }
}

/// The demo camera with a `shutter` degree shutter.
fn camera(shutter: f32, turn: f32) -> Camera {
    let mut c = World::Demo.default_camera();
    c.yaw += turn;
    c.film.blur.shutter = shutter;
    c
}

/// A frame before and the frame, drawn on the CPU: the camera turns `turn` radians between them.
fn cpu(shutter: f32, turn: f32, source: Source) -> Vec<u32> {
    let (w, h) = size();
    let scene = demo();
    let mut r = Renderer::with_settings(w, h, settings());
    let mut c = camera(shutter, 0.0);
    c.film.blur.source = source;
    r.render(&scene, &c, THEN);
    c.yaw += turn;
    r.render(&scene, &c, 1.0);
    r.pixels().to_vec()
}

fn card(shutter: f32, turn: f32, source: Source, software: bool) -> (Vec<u32>, String) {
    let (w, h) = size();
    let scene = demo();
    let mut g = D3d12Renderer::headless(w, h, settings(), software).expect("a device opens");
    let mut c = camera(shutter, 0.0);
    c.film.blur.source = source;
    g.render(&scene, &c, THEN).expect("the frame draws");
    c.yaw += turn;
    g.render(&scene, &c, 1.0).expect("the frame draws");
    (g.pixels().expect("the pixels read back"), format!("Direct3D 12 {}", g.adapter()))
}

fn save(name: &str, pixels: &[u32]) {
    if let Some(dir) = std::env::var_os("LUMEL_BLUR_PICTURES") {
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).expect("the folder is made");
        let (w, h) = size();
        lumel::png::save(dir.join(format!("{name}.png")).to_str().expect("utf-8"), w, h, pixels).expect("saved");
    }
}

fn differing(a: &[u32], b: &[u32]) -> usize {
    compare(a, b, size().0, 3).different
}

#[test]
fn a_shutter_of_zero_is_the_picture_without_it() {
    let (w, h) = size();
    let a = cpu(0.0, 0.05, Source::Both);
    let scene = demo();
    let mut r = Renderer::with_settings(w, h, settings());
    let mut c = camera(0.0, 0.05);
    c.film.blur = Default::default();
    r.render(&scene, &c, 1.0);
    assert_eq!(a, r.pixels());
    save("cpu-off", &a);
}

#[test]
fn a_still_world_and_camera_are_not_smeared() {
    // The spinners move with the time; the same time twice moves nothing.
    let (w, h) = size();
    let scene = demo();
    let mut on = Renderer::with_settings(w, h, settings());
    let mut off = Renderer::with_settings(w, h, settings());
    for _ in 0..3 {
        on.render(&scene, &camera(180.0, 0.0), 1.0);
        off.render(&scene, &camera(0.0, 0.0), 1.0);
    }
    assert_eq!(on.pixels(), off.pixels());
}

#[test]
fn a_camera_cut_is_not_smeared() {
    let (w, h) = size();
    let scene = World::Demo.build(None);
    let mut on = Renderer::with_settings(w, h, settings());
    on.render(&scene, &camera(360.0, 0.0), 1.0);
    on.render(&scene, &camera(360.0, 1.5), 1.0); // turned a long way in one frame
    let mut off = Renderer::with_settings(w, h, settings());
    off.render(&scene, &camera(0.0, 1.5), 1.0);
    assert_eq!(on.pixels(), off.pixels());
}

#[test]
fn a_turning_camera_smears_everything_and_spinners_smear_along_their_path() {
    let (w, h) = size();
    let off = cpu(0.0, 0.03, Source::Both);
    let both = cpu(360.0, 0.03, Source::Both);
    let camera_only = cpu(360.0, 0.03, Source::Camera);
    save("cpu-off", &off);
    save("cpu-both", &both);
    save("cpu-camera", &camera_only);
    assert!(differing(&off, &both) > w * h / 20, "a turn smears every edge in the picture");
    // Spinners alone, the camera still: only the cube and the ring (a small part of the picture).
    let off = cpu(0.0, 0.0, Source::Both);
    let objects = cpu(360.0, 0.0, Source::Objects);
    save("cpu-still-off", &off);
    save("cpu-objects", &objects);
    let n = differing(&off, &objects);
    assert!(n > 50 && n < w * h / 4, "only the spinners smear: {n} pixels");
    // The camera's alone smears nothing when it is still, whatever spins.
    assert_eq!(cpu(360.0, 0.0, Source::Camera), off, "a still camera, camera motion only: the picture as it is");
}

#[test]
fn direct3d_12_matches_the_cpu() {
    let (w, h) = size();
    for software in [false, true] {
        for (turn, source) in [(0.03, Source::Both), (0.03, Source::Camera), (0.0, Source::Objects)] {
            let (gpu, adapter) = card(360.0, turn, source, software);
            let cpu_pixels = cpu(360.0, turn, source);
            save(&format!("d3d12-{}-{turn}", source.name()), &gpu);
            let d = compare(&cpu_pixels, &gpu, w, 3);
            let share = d.different as f64 / (w * h) as f64;
            // Against the same pictures without blur: the cards' own differences (WARP's rasterizer
            // draws sun casters a texel apart at some silhouettes).
            let (sharp_gpu, _) = card(0.0, turn, source, software);
            let base = compare(&cpu(0.0, turn, source), &sharp_gpu, w, 3);
            let (base_share, smeared) = (base.different as f64 / (w * h) as f64, differing(&sharp_gpu, &gpu));
            eprintln!(
                "{adapter} {} turn {turn}: {share:.4} differ from the CPU (without blur {base_share:.4}), mean {:.3} (without {:.3}); {smeared} pixels smeared",
                source.name(),
                d.mean,
                base.mean
            );
            assert!(smeared > 50, "{adapter} {} turn {turn}: the card draws it", source.name());
            assert!(
                share <= base_share + 0.003 && d.mean <= base.mean + 0.05,
                "{adapter} {} turn {turn}: {share} differ (without blur {base_share}), mean {}",
                source.name(),
                d.mean
            );
        }
    }
}

/// A world big enough for the card's culling (1024 objects and up), every object turning, the camera too.
#[test]
fn a_big_world_culled_on_the_card_blurs_as_the_cpu_does() {
    let (w, h) = (320, 180);
    let world = World::Stress { objects: 1500 };
    let scene = {
        let mut s = world.build(None);
        s.objects.iter_mut().for_each(|o| o.spin = lumel::math::Vec3::new(0.0, 6.0, 0.0));
        s
    };
    let draw = |shutter: f32, on_card: bool| -> Vec<u32> {
        let mut c = world.default_camera();
        c.film.blur.shutter = shutter;
        let turn = 0.02;
        if on_card {
            let mut g = D3d12Renderer::headless(w, h, settings(), false).expect("a device opens");
            g.render(&scene, &c, THEN).expect("the frame draws");
            c.yaw += turn;
            g.render(&scene, &c, 1.0).expect("the frame draws");
            g.pixels().expect("the pixels read back")
        } else {
            let mut r = Renderer::with_settings(w, h, settings());
            r.render(&scene, &c, THEN);
            c.yaw += turn;
            r.render(&scene, &c, 1.0);
            r.pixels().to_vec()
        }
    };
    let (card, cpu_pixels) = (draw(360.0, true), draw(360.0, false));
    let (sharp_card, sharp_cpu) = (draw(0.0, true), draw(0.0, false));
    let (d, base) = (compare(&cpu_pixels, &card, w, 3), compare(&sharp_cpu, &sharp_card, w, 3));
    let (share, base_share) = (d.different as f64 / (w * h) as f64, base.different as f64 / (w * h) as f64);
    let smeared = compare(&sharp_card, &card, w, 3).different;
    eprintln!("big world: {share:.4} differ from the CPU (without blur {base_share:.4}), {smeared} smeared");
    assert!(smeared > 500, "the card blurs a culled world: {smeared}");
    assert!(
        share <= base_share + 0.01 && d.mean <= base.mean + 0.2,
        "{share} differ (without blur {base_share}), mean {}",
        d.mean
    );
}

#[test]
fn the_cards_that_draw_no_motion_blur_say_so() {
    let settings = settings();
    let on = [Pane::full(camera(180.0, 0.0))];
    let off = [Pane::full(camera(0.0, 0.0))];
    let d3d11 = GpuRenderer::headless(64, 64, settings, GpuOptions { software: true, debug: false }).expect("opens");
    let d3d12 = D3d12Renderer::headless(64, 64, settings, true).expect("opens");
    assert!(motion_blur_warning(&d3d11, &on).is_some_and(|w| w.contains("Direct3D 11") && w.contains("motion blur")));
    assert_eq!(motion_blur_warning(&d3d11, &off), None, "nothing to say without it");
    assert_eq!(motion_blur_warning(&d3d12, &on), None, "Direct3D 12 draws it");
    // Vulkan, where a device opens: the same warning, once the card trait asks.
    if let Ok(vk) = lumel::gpuvk::VulkanRenderer::headless(64, 64, settings) {
        let said = motion_blur_warning(&vk, &on).expect("Vulkan draws no motion blur");
        assert!(said.contains("Vulkan draws no motion blur"), "{said}");
    }
}
