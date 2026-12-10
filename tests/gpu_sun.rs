//! The scene's sun, ambient light, sky and fog properties on the graphics
//! card against the CPU: the demo world under a low tinted sun, a dimmed sun
//! with a tinted dim sky light (reflections too), a sun without shadows and
//! no sun at all, lit and in the shadow view, within what it measured (as
//! every other view, `tests/gpu.rs`). On the card and on WARP.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

/// Scene lines put above the demo world's objects, each a look both renderers must agree on.
const LOOKS: [&str; 5] = [
    // Softer edges: the near zones widen their filter (`zone_lit`'s second half).
    "shadow-softness 0.3\nshadow-split 0.8\n",
    "sun-angle 70 9\nsun-color 1 0.6 0.35\nsun-brightness 1.2\nambient-brightness 0.6\n",
    "sun-angle -30 25\nsun-brightness 0.15\nambient-color 0.4 0.5 1\nambient-brightness 0.3\nsky-color 0.1 0.05 0.2\n\
     horizon-color 0.6 0.4 0.3\nground-color 0.05 0.1 0.05\nfog-density 0.04\n",
    "sun-shadows off\nsun-angle 10 60\n",
    "sun off\nambient-brightness 2\n",
];

/// The demo scene's text (a checkout may end its lines with \r\n).
fn demo() -> String {
    std::fs::read_to_string("scenes/demo.scene").unwrap().replace('\r', "")
}

fn check(software: bool) {
    let demo = demo();
    for look in LOOKS {
        let text = demo.replacen("lumel scene 1\n", &format!("lumel scene 1\n{look}"), 1);
        let (scene_file, problems) = lumel::scene_file::parse(&text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        let scene = scene_file.build(std::path::Path::new("scenes")).unwrap();
        assert_ne!(scene.env, lumel::scene::Environment::default(), "{look}: the lines changed the environment");
        let camera = Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(Vec3::new(0.0, 1.0, 0.0));
        for view in [View::Lit, View::Shadow] {
            let s = RenderSettings { shadows: true, antialias: true, threads: 4, view, boxes: false };
            let mut gpu = D3d12Renderer::headless(W, H, s, software).unwrap();
            gpu.render(&scene, &camera, TIME).unwrap();
            let mut cpu = Renderer::with_settings(W, H, s);
            cpu.render(&scene, &camera, TIME);
            let d = compare(cpu.pixels(), &gpu.pixels().unwrap(), W, 3);
            let what =
                format!("{} {view:?} {look:?}: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
            println!("{what}");
            // Measured (2026-12-10): at worst 22 pixels, mean 0.111 on the RTX 3060 Ti; 26, 0.137
            // on WARP. About 10% over.
            let most = if software { (29, 0.151) } else { (25, 0.123) };
            assert!(d.different <= most.0 && d.mean <= most.1, "{what} (at most {most:?})");
        }
    }
}

#[test]
fn scene_properties_match_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn scene_properties_match_the_cpu_on_warp() {
    check(true);
}

#[test]
fn the_lines_change_the_picture_and_the_shadow_follows_the_sun() {
    let demo = demo();
    let camera = Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(Vec3::new(0.0, 1.0, 0.0));
    let picture = |look: &str| {
        let text = demo.replacen("lumel scene 1\n", &format!("lumel scene 1\n{look}"), 1);
        let scene = lumel::scene_file::parse(&text).0.build(std::path::Path::new("scenes")).unwrap();
        let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Shadow, boxes: false };
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&scene, &camera, TIME);
        cpu.pixels().to_vec()
    };
    let (left, right, off) =
        (picture("sun-angle 90 20\n"), picture("sun-angle -90 20\n"), picture("sun-shadows off\n"));
    let changed = compare(&left, &right, W, 3).different;
    assert!(changed > W * H / 50, "moving the sun moves the shadows: {changed} pixels changed");
    assert!(compare(&left, &off, W, 3).different > 0, "no shadows: the shadow view has none");
}
