//! Fog on every renderer (the CPU, Direct3D 11 and 12), checked by how it
//! looks rather than against another renderer:
//! - Height fog seen from far above: the eye hundreds of metres over the
//!   fog's height once made the closed form inf (the ground fully hazed) or
//!   NaN (black). The middle of the picture must look as a uniform fog with
//!   the same optical depth along that ray looks, which an f64 integral gives.
//! - Lit fog is one colour wherever it hides a surface: above or below eye
//!   level, inside the light volume's reach or past it. It once hid what lay
//!   ahead behind the sky's light around the view (dark looking down, bright
//!   looking up) and past the reach behind the haze: ground and trees at the
//!   same distance fogged unlike, and a hard line at the reach.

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

fn scene(text: &str) -> Scene {
    let (file, problems) = lumel::scene_file::parse(&format!("lumel scene 1\n{text}"));
    assert!(problems.is_empty(), "{problems:?}");
    file.build(std::path::Path::new(".")).unwrap()
}

fn ground(fog: &str) -> Scene {
    scene(&format!("{fog}\nobject ground\n  shape box\n  at 0 -0.5 0\n  size 400 1 400\n  color 0.2 0.6 0.2\n"))
}

/// Each renderer's pictures of `scenes` from `camera`: the CPU, Direct3D 11, and 12 where it opens.
fn pictures(scenes: &[&Scene], camera: &Camera) -> Vec<(&'static str, Vec<Vec<u32>>)> {
    let s = RenderSettings { shadows: false, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let mut out = Vec::new();
    let mut cpu = Renderer::with_settings(W, H, s);
    let drawn = scenes.iter().map(|sc| {
        cpu.render(sc, camera, 1.0);
        cpu.pixels().to_vec()
    });
    out.push(("cpu", drawn.collect()));
    let mut d11 = GpuRenderer::headless(W, H, s, GpuOptions { software: false, debug: false }).unwrap();
    let drawn = scenes.iter().map(|sc| {
        d11.render(sc, camera, 1.0).unwrap();
        d11.pixels().unwrap()
    });
    out.push(("direct3d 11", drawn.collect()));
    if let Ok(mut d12) = D3d12Renderer::headless(W, H, s, false) {
        let drawn = scenes.iter().map(|sc| {
            d12.render(sc, camera, 1.0).unwrap();
            d12.pixels().unwrap()
        });
        out.push(("direct3d 12", drawn.collect()));
    }
    out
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
    for eye_y in [260.0f32, 300.0] {
        let camera = Camera::new(Vec3::new(0.0, eye_y, 40.0)).looking_at(Vec3::ZERO);
        let dist = Vec3::new(0.0, eye_y, 40.0).length() as f64;
        // The density's mean over the ray down to the ground at height 0, in f64.
        let k = FALLOFF * eye_y as f64;
        let uniform = DENSITY * (1.0 - (-k).exp()) / k;
        assert!(uniform * dist > 0.05, "enough fog to see: {}", uniform * dist);
        let height = ground(&format!("fog-density {DENSITY}\nfog-falloff {FALLOFF}"));
        let flat = ground(&format!("fog-density {uniform:.9}"));
        for (name, drawn) in pictures(&[&height, &flat], &camera) {
            let apart = channels_apart(&middle(&drawn[0]), &middle(&drawn[1]));
            assert!(apart <= 2, "{name}, eye {eye_y} m: {apart} levels from the integral's fog");
        }
    }
}

#[test]
fn fog_noise_makes_the_fog_uneven_without_fog_light_and_the_cards_agree() {
    // A ground and a wall in a fog with no light of its own: the noise alone
    // must thin and thicken it (it once did nothing below fog-light 0).
    let world = |noise: f32| {
        scene(&format!(
            "fog-density 0.1\nfog-noise {noise}\nfog-noise-size 4\n\
             object ground\n  shape box\n  at 0 -0.5 0\n  size 200 1 200\n  color 0.3 0.5 0.2\n\
             object wall\n  shape box\n  at 0 4 -15\n  size 80 10 0.2\n  color 0.6 0.6 0.6\n"
        ))
    };
    let (smooth, patchy) = (world(0.0), world(0.9));
    let camera = Camera::new(Vec3::new(0.0, 1.6, 0.0)).looking_at(Vec3::new(0.0, 1.6, -1.0));
    let drawn = pictures(&[&smooth, &patchy], &camera);
    let cpu = drawn[0].1[1].clone();
    for (name, p) in drawn {
        let changed = lumel::compare::compare(&p[0], &p[1], W, 3).different;
        assert!(changed > W * H / 10, "{name}: the noise changed only {changed} pixels");
        let off = lumel::compare::compare(&cpu, &p[1], W, 3);
        assert!(off.different < W * H / 100 && off.mean < 0.5, "{name}: {} pixels off the CPU", off.different);
    }
}

#[test]
fn the_cards_hold_the_volume_only_while_drawn_and_only_as_big_as_the_picture_needs() {
    let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let world = |fog: &str| ground(&format!("fog-quality high\nfog-distance 40\n{fog}"));
    let (lit, unlit, empty) =
        (world("fog-density 0.05\nfog-light 1"), world("fog-density 0.05"), world("fog-density 0\nfog-light 1"));
    let camera = Camera::new(Vec3::new(0.0, 1.6, 0.0)).looking_at(Vec3::new(0.0, 1.0, -10.0));
    // High: 8-pixel columns, 96 slices (97 texels a column).
    let texels = |w: usize, h: usize| w.div_ceil(8) * h.div_ceil(8) * 97;
    let mut d11 = GpuRenderer::headless(640, 360, s, GpuOptions { software: false, debug: false }).unwrap();
    let mut d12 = D3d12Renderer::headless(640, 360, s, false).ok();
    let has12 = d12.is_some();
    let expect = |n: usize| (n, has12.then_some(n));
    let mut draw = |scene: &Scene, (w, h): (usize, usize)| {
        d11.resize(w, h).unwrap();
        d11.render(scene, &camera, 1.0).unwrap();
        let held12 = d12.as_mut().map(|d| {
            d.resize(w, h).unwrap();
            d.render(scene, &camera, 1.0).unwrap();
            d.fog_held()
        });
        (d11.fog_held(), held12)
    };
    assert_eq!(draw(&lit, (640, 360)), expect(texels(640, 360)), "lit fog: the picture's grid");
    assert_eq!(draw(&lit, (160, 90)), expect(texels(160, 90)), "a much smaller picture gives memory back");
    assert_eq!(draw(&unlit, (160, 90)), expect(0), "fog-light off: nothing held");
    assert_eq!(draw(&lit, (160, 90)), expect(texels(160, 90)), "and on again");
    assert_eq!(draw(&empty, (160, 90)), expect(0), "fog-light on a fog of density 0: nothing built or held");
}

#[test]
fn with_the_sun_traced_the_fog_draws_only_a_small_map_of_its_own() {
    let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let Ok(mut d12) = D3d12Renderer::headless(320, 180, s, false) else { return };
    if d12.set_ray_traced_shadows(true).is_err() {
        return; // no ray tracing here: the maps are the scene's own
    }
    let fogged = ground(
        "fog-density 0.05\nfog-light 1\nshadow-resolution 4096\n\
         object post\n  shape box\n  at 0 2 -10\n  size 0.5 4 0.5\n",
    );
    let camera = Camera::new(Vec3::new(0.0, 1.6, 0.0)).looking_at(Vec3::new(0.0, 1.0, -10.0));
    d12.render(&fogged, &camera, 1.0).unwrap();
    // The scene asks for 4096-texel zones; the fog alone needs one of 1024 (`gpu12::fog::shadow_zones`).
    assert_eq!(d12.sun_map_size(), Some(1024));
}

#[test]
fn glass_coming_and_going_with_the_sun_traced_never_remakes_the_sun_maps() {
    let s = RenderSettings { shadows: true, antialias: false, threads: 4, view: View::Lit, boxes: false };
    let Ok(mut d12) = D3d12Renderer::headless(320, 180, s, false) else { return };
    if d12.set_ray_traced_shadows(true).is_err() {
        return;
    }
    // A pane of glass that fades in and out: while it shows, the see-through objects read the
    // scene's own zones; while it doesn't, only the fog reads them (its small ones).
    let world = |opacity: f32| {
        ground(&format!(
            "fog-density 0.05\nfog-light 1\n\
             object glass\n  shape box\n  at 0 1.5 -8\n  size 2 2 0.1\n  opacity {opacity}\n"
        ))
    };
    let (shown, gone) = (world(0.4), world(0.0));
    let camera = Camera::new(Vec3::new(0.0, 1.6, 0.0)).looking_at(Vec3::new(0.0, 1.5, -8.0));
    d12.render(&shown, &camera, 1.0).unwrap();
    let made = d12.sun_maps_made();
    for k in 0..8 {
        d12.render(if k % 2 == 0 { &gone } else { &shown }, &camera, 1.0).unwrap();
    }
    assert_eq!(d12.sun_maps_made(), made, "glass coming and going: the maps stay");
    // The fog's small zone drawn into the bigger maps shadows as it does in its own.
    d12.render(&gone, &camera, 1.0).unwrap();
    let kept = d12.pixels().unwrap();
    let mut fresh = D3d12Renderer::headless(320, 180, s, false).unwrap();
    fresh.set_ray_traced_shadows(true).unwrap();
    fresh.render(&gone, &camera, 1.0).unwrap();
    assert_eq!(fresh.sun_map_size(), Some(1024));
    let off = lumel::compare::compare(&kept, &fresh.pixels().unwrap(), 320, 1);
    assert_eq!(off.different, 0, "in the scene's maps the fog looks as in its own ({} pixels off)", off.different);
}

#[test]
fn lit_fog_hides_everything_behind_one_colour_up_down_near_and_past_its_reach() {
    // Two grey walls in a thick lit fog that hides them all but entirely: on
    // the left 30 m away (inside the volume's 64 m reach), on the right 100 m
    // (past it). Without the sun and lamps what hides them is the fog's
    // light from the sky alone, the same every way one looks.
    let walls = scene(
        "sun off\nfog-density 0.4\nfog-light 1\nfog-distance 64\n\
         object near\n  shape box\n  at -20 1.6 -30\n  size 40 20 0.2\n  color 0.5 0.5 0.5\n\
         object far\n  shape box\n  at 60 1.6 -100\n  size 120 20 0.2\n  color 0.5 0.5 0.5\n",
    );
    let camera = Camera::new(Vec3::new(0.0, 1.6, 0.0)).looking_at(Vec3::new(0.0, 1.6, -1.0));
    let at = |p: &[u32], x: usize, y: usize| vec![p[y * W + x]];
    for (name, drawn) in pictures(&[&walls], &camera) {
        let p = &drawn[0];
        let (near_up, near_down) = (at(p, W / 4, H / 2 - 6), at(p, W / 4, H / 2 + 5));
        let (near, far) = (at(p, W / 4, H / 2), at(p, 3 * W / 4, H / 2));
        let up_down = channels_apart(&near_up, &near_down);
        let near_far = channels_apart(&near, &far);
        assert!(up_down <= 2, "{name}: {up_down} levels between the fog above and below eye level");
        assert!(near_far <= 2, "{name}: {near_far} levels between the fog inside and past its reach");
    }
}
