//! Height fog seen from far above, on every renderer: the eye hundreds of
//! metres over the fog's height once made the closed form inf (the ground
//! fully hazed) or NaN (black). The middle of the picture must look as a
//! uniform fog with the same optical depth along that ray looks, which an
//! f64 integral gives.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;

const W: usize = 96;
const H: usize = 54;
const DENSITY: f64 = 0.05;
const FALLOFF: f64 = 0.35;

fn scene(fog: &str) -> Scene {
    let text = format!(
        "lumel scene 1\n{fog}\nobject ground\n  shape box\n  at 0 -0.5 0\n  size 400 1 400\n  color 0.2 0.6 0.2\n"
    );
    let (file, problems) = lumel::scene_file::parse(&text);
    assert!(problems.is_empty(), "{problems:?}");
    file.build(std::path::Path::new(".")).unwrap()
}

/// The 4x4 pixels around the middle.
fn middle(pixels: &[u32]) -> Vec<u32> {
    (H / 2 - 2..H / 2 + 2).flat_map(|y| (W / 2 - 2..W / 2 + 2).map(move |x| pixels[y * W + x])).collect()
}

fn channels_apart(a: &[u32], b: &[u32]) -> u32 {
    let level = |p: u32, k: u32| ((p >> (8 * k)) & 0xff) as i32;
    a.iter().zip(b).flat_map(|(&p, &q)| (0..3).map(move |k| level(p, k).abs_diff(level(q, k)))).max().unwrap()
}

#[test]
fn ground_far_below_the_eye_is_fogged_by_the_integral_on_every_renderer() {
    let s = RenderSettings { shadows: false, antialias: false, threads: 4, view: View::Lit, boxes: false };
    for eye_y in [260.0f32, 300.0] {
        let camera = Camera::new(Vec3::new(0.0, eye_y, 40.0)).looking_at(Vec3::ZERO);
        let dist = Vec3::new(0.0, eye_y, 40.0).length() as f64;
        // The density's mean over the ray down to the ground at height 0, in f64.
        let k = FALLOFF * eye_y as f64;
        let uniform = DENSITY * (1.0 - (-k).exp()) / k;
        assert!(uniform * dist > 0.05, "enough fog to see: {}", uniform * dist);
        let height = scene(&format!("fog-density {DENSITY}\nfog-falloff {FALLOFF}"));
        let flat = scene(&format!("fog-density {uniform:.9}"));
        let mut draws: Vec<(&str, Vec<u32>, Vec<u32>)> = Vec::new();
        let mut cpu = Renderer::with_settings(W, H, s);
        cpu.render(&height, &camera, 1.0);
        let a = middle(cpu.pixels());
        cpu.render(&flat, &camera, 1.0);
        draws.push(("cpu", a, middle(cpu.pixels())));
        let mut d11 = GpuRenderer::headless(W, H, s, GpuOptions { software: false, debug: false }).unwrap();
        d11.render(&height, &camera, 1.0).unwrap();
        let a = middle(&d11.pixels().unwrap());
        d11.render(&flat, &camera, 1.0).unwrap();
        draws.push(("direct3d 11", a, middle(&d11.pixels().unwrap())));
        if let Ok(mut d12) = D3d12Renderer::headless(W, H, s, false) {
            d12.render(&height, &camera, 1.0).unwrap();
            let a = middle(&d12.pixels().unwrap());
            d12.render(&flat, &camera, 1.0).unwrap();
            draws.push(("direct3d 12", a, middle(&d12.pixels().unwrap())));
        }
        for (name, height, flat) in draws {
            let apart = channels_apart(&height, &flat);
            assert!(apart <= 2, "{name}, eye {eye_y} m: {apart} levels from the integral's fog");
        }
    }
}
