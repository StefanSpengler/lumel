//! The physical sky (`sky-model physical`) on both renderers: the card's
//! picture against the CPU's at sun heights from twilight to noon, and the
//! card marching its sky-view table only when the sun's height changes.

#![cfg(windows)]

use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};
use lumel::scene::Scene;

const W: usize = 320;
const H: usize = 180;
const TIME: f32 = 1.0;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

/// The demo under a physical sky with the sun `turn` degrees round and `height` up.
fn scene(turn: f32, height: f32) -> Scene {
    let mut scene = World::Demo.build(None);
    let (st, ct) = turn.to_radians().sin_cos();
    let (sh, ch) = height.to_radians().sin_cos();
    let env = &mut scene.env;
    env.sun_dir = Vec3::new(ch * st, sh, -ch * ct);
    env.atmosphere.physical = true;
    env.atmosphere.sun = Vec3::splat(1.6);
    env.sun_color = Vec3::splat(1.6) * height.clamp(0.0, 1.0);
    scene
}

fn open(software: bool) -> GpuRenderer {
    GpuRenderer::headless(W, H, settings(), GpuOptions { software, debug: false }).expect("a device opens")
}

fn pictures(scene: &Scene, gpu: &mut GpuRenderer) -> (Vec<u32>, Vec<u32>) {
    let camera = World::Demo.default_camera();
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render(scene, &camera, TIME);
    gpu.render(scene, &camera, TIME).expect("the frame draws");
    (cpu.pixels().to_vec(), gpu.pixels().expect("the pixels read back"))
}

#[test]
fn the_card_draws_the_physical_sky_as_the_cpu_does_at_every_sun_height() {
    // The same limits as tests/gpu.rs: at most 0.5% of pixels off by more than 3 levels, mean 0.5.
    let mut gpu = open(false);
    for (turn, height) in [(-30.0, -4.0), (-40.0, 0.5), (-130.0, 5.0), (170.0, 20.0), (-90.0, 60.0)] {
        let (cpu, card) = pictures(&scene(turn, height), &mut gpu);
        let d = compare(&cpu, &card, W, 3);
        let share = d.different as f64 / (W * H) as f64;
        assert!(
            share <= 0.005 && d.mean <= 0.5,
            "sun {turn} {height}: {} pixels differ, mean {:.3}",
            d.different,
            d.mean
        );
    }
}

#[test]
fn the_card_follows_a_change_of_air_as_the_cpu_does() {
    // The same card draws Earth's air first, so the new air's tables must be uploaded again.
    let mut gpu = open(false);
    pictures(&scene(-40.0, 8.0), &mut gpu);
    let mut thin = scene(-40.0, 8.0);
    let a = &mut thin.env.atmosphere;
    a.rayleigh = a.rayleigh * 3.0;
    a.mie_g = 0.5;
    a.ozone = Vec3::ZERO;
    a.height = 60.0;
    a.ground_albedo = Vec3::splat(0.6);
    let (cpu, card) = pictures(&thin, &mut gpu);
    let d = compare(&cpu, &card, W, 3);
    assert!(d.different as f64 / ((W * H) as f64) <= 0.005 && d.mean <= 0.5, "{} differ, mean {}", d.different, d.mean);
    // And it does draw something else than Earth's air.
    let (_, earth) = pictures(&scene(-40.0, 8.0), &mut gpu);
    assert!(compare(&earth, &card, W, 3).different > W * H / 10);
}

#[test]
fn the_card_lays_the_air_over_far_surfaces_as_the_cpu_does() {
    // The demo's 30 m counted as 30 km of air: thick aerial perspective at every sun height.
    let mut gpu = open(false);
    for (turn, height) in [(-40.0, 25.0), (-130.0, 3.0), (60.0, -2.0)] {
        let mut thick = scene(turn, height);
        thick.env.atmosphere.aerial_scale = 1000.0;
        let (cpu, card) = pictures(&thick, &mut gpu);
        let d = compare(&cpu, &card, W, 3);
        let share = d.different as f64 / (W * H) as f64;
        assert!(share <= 0.005 && d.mean <= 0.5, "sun {turn} {height}: {} differ, mean {:.3}", d.different, d.mean);
        // And the air shows (in daylight; at twilight it is too dark to tell): the same scene without it differs.
        if height < 0.0 {
            continue;
        }
        let mut clear = scene(turn, height);
        clear.env.atmosphere.aerial_scale = 0.0;
        let (_, without) = pictures(&clear, &mut gpu);
        assert!(compare(&without, &card, W, 3).different > W * H / 10, "sun {turn} {height}");
    }
}

#[test]
fn warp_draws_it_too() {
    let mut gpu = open(true);
    let (cpu, card) = pictures(&scene(-40.0, 3.0), &mut gpu);
    let d = compare(&cpu, &card, W, 3);
    assert!(d.different as f64 / ((W * H) as f64) <= 0.005 && d.mean <= 0.5, "{} differ, mean {}", d.different, d.mean);
}

#[test]
fn the_physical_sky_is_not_the_gradient() {
    let mut gpu = open(false);
    let physical = scene(-40.0, 10.0);
    let mut gradient = scene(-40.0, 10.0);
    gradient.env.atmosphere.physical = false;
    let (_, a) = pictures(&physical, &mut gpu);
    let (_, b) = pictures(&gradient, &mut gpu);
    let d = compare(&a, &b, W, 3);
    assert!(d.different > W * H / 4, "only {} pixels changed", d.different);
}

#[test]
fn the_card_marches_its_sky_view_only_when_the_sun_climbs() {
    let mut gpu = open(false);
    let camera = World::Demo.default_camera();
    let mut s = scene(-40.0, 20.0);
    for _ in 0..5 {
        gpu.render(&s, &camera, TIME).unwrap();
    }
    assert_eq!(gpu.sky_marches(), 1, "a still sun: once");
    for k in 1..=5 {
        s = scene(-40.0, 20.0 + k as f32);
        gpu.render(&s, &camera, TIME).unwrap();
    }
    assert_eq!(gpu.sky_marches(), 6, "a climbing sun: every frame");
    for k in 1..=5 {
        s = scene(-40.0 + 10.0 * k as f32, 25.0);
        gpu.render(&s, &camera, TIME).unwrap();
    }
    assert_eq!(gpu.sky_marches(), 6, "a sun that only turns round: never");
    s.env.atmosphere.physical = false;
    gpu.render(&s, &camera, TIME).unwrap();
    assert_eq!(gpu.sky_marches(), 6, "the gradient: never");
}

#[test]
#[ignore = "prints every frame's time at 1920x1080 with the sun climbing; run with --ignored --nocapture"]
fn frame_times_with_a_climbing_sun_and_thick_air() {
    let mut gpu =
        GpuRenderer::headless(1920, 1080, settings(), GpuOptions { software: false, debug: false }).expect("a device");
    let camera = World::Demo.default_camera();
    let cases = [("gradient, still sun", 0.0, false, false), ("gradient, climbing sun", 0.0, false, true)];
    let cases = cases.into_iter().chain([
        ("physical, still sun", 1000.0, true, false),
        ("physical, aerial-scale 0, climbing sun", 0.0, true, true),
        ("physical, aerial-scale 1000, climbing sun", 1000.0, true, true),
    ]);
    for (name, scale, physical, climbs) in cases {
        let mut times = Vec::new();
        let mut s = scene(-40.0, 5.0);
        s.env.atmosphere.aerial_scale = scale;
        s.env.atmosphere.physical = physical;
        for k in 0..400 {
            // A new sun height every frame: both tables marched every frame (the worst case).
            let k = if climbs { k } else { 0 };
            s.env.sun_dir = scene(-40.0 + k as f32 * 0.3, 5.0 + k as f32 * 0.07).env.sun_dir;
            let t = std::time::Instant::now();
            gpu.render(&s, &camera, TIME).unwrap();
            let p = gpu.finish().unwrap().unwrap_or_default();
            let wall = t.elapsed().as_secs_f64() * 1000.0;
            times.push((wall, (p.shadow + p.geometry + p.pixels + p.post) as f64, p.pixels as f64));
        }
        for (what, pick) in [("wall", 0), ("card passes", 1), ("card pixels", 2)] {
            let mut sorted: Vec<f64> = times[50..].iter().map(|t| [t.0, t.1, t.2][pick]).collect();
            sorted.sort_by(f64::total_cmp);
            let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q) as usize];
            println!(
                "{name}: {what}: median {:.3} ms, p99 {:.3} ms, worst {:.3} ms over {} frames",
                at(0.5),
                at(0.99),
                sorted[sorted.len() - 1],
                sorted.len()
            );
        }
    }
}

#[test]
#[ignore = "prints the card's time per sky-view march; run with --ignored --nocapture"]
fn sky_view_march_time() {
    let mut gpu = open(false);
    gpu.render(&scene(-40.0, 20.0), &World::Demo.default_camera(), TIME).unwrap();
    gpu.time_sky_march(10).unwrap();
    let ms: Vec<f64> = (0..7).map(|_| gpu.time_sky_march(100).unwrap()).collect();
    println!("{}: sky-view march {:?} ms", gpu.adapter(), ms);
}
