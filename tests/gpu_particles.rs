//! Particles on the graphics card against the CPU: `scenes/particles.scene`
//! (fire and sparks that add light, lit smoke, stretched rain, local motes,
//! a glass pane in front of the fire) stepped 1, 2 and 3.5 seconds, from its
//! camera and from inside the smoke, within what it measured (as every
//! other view, `tests/gpu.rs`). On the card and on WARP.
//! `PARTICLE_PICTURES=DIR` also saves each pair there to look at.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::compare::compare;
use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::render::{RenderSettings, Renderer, View};

const W: usize = 320;
const H: usize = 180;

/// The example scene's world after `seconds` of steps, and the animation time then.
fn world_after(seconds: f32) -> (Game, f32) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes/particles.scene");
    let text = std::fs::read_to_string(&path).unwrap();
    let (file, problems) = lumel::scene_file::parse(&text);
    assert!(problems.is_empty(), "{problems:?}");
    let mut game = Game::from_scene_file(&file, path.parent().unwrap()).unwrap();
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 2.0, 12.0)), 0.0, false);
    for _ in 0..(seconds * 60.0).round() as usize {
        advance(&mut player, &mut game, &Input::default(), &mut RenderSettings::default());
    }
    // Between two steps: particles move on along their velocity.
    (game, player.time() + 0.007)
}

fn views() -> [(&'static str, Camera); 2] {
    let mut view = Camera::new(Vec3::new(0.0, 3.2, 10.0)).looking_at(Vec3::new(0.0, 1.6, 0.0));
    view.fov_y = 50f32.to_radians();
    let smoke = Camera::new(Vec3::new(-0.6, 2.4, 3.0)).looking_at(Vec3::new(-2.0, 2.2, 0.0));
    [("view", view), ("in-smoke", smoke)]
}

fn check(software: bool) {
    let settings = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut gpu = D3d12Renderer::headless(W, H, settings, software).expect("a device opens");
    let mut cpu = Renderer::with_settings(W, H, settings);
    let save = std::env::var("PARTICLE_PICTURES").ok();
    for seconds in [1.0, 2.0, 3.5] {
        let (game, time) = world_after(seconds);
        let count: usize = game.scene().particles.iter().map(|s| s.particles.len()).sum();
        assert!(count > 500, "{seconds} s: only {count} particles");
        // And with no see-through object at all: the particles alone after the sky.
        let mut solid = game.scene().clone();
        solid.objects.iter_mut().for_each(|o| o.opacity = 1.0);
        let scenes = [(game.scene(), ""), (&solid, "-solid")];
        for ((name, camera), (scene, kind)) in views().into_iter().flat_map(|v| scenes.map(|s| (v, s))) {
            let name = format!("{name}{kind}");
            cpu.render(scene, &camera, time);
            gpu.render(scene, &camera, time).expect("the frame draws");
            let (a, b) = (cpu.pixels().to_vec(), gpu.pixels().expect("the pixels read back"));
            if let Some(dir) = &save {
                // Bigger, to look at.
                let (w, h) = (960, 540);
                let at = |r: &str| format!("{dir}/{name}-{seconds}s-{r}.png");
                let mut big = Renderer::with_settings(w, h, settings);
                big.render(scene, &camera, time);
                lumel::png::save(&at("cpu"), w, h, big.pixels()).unwrap();
                let mut card = D3d12Renderer::headless(w, h, settings, software).unwrap();
                card.render(scene, &camera, time).unwrap();
                lumel::png::save(&at(if software { "warp" } else { "gpu" }), w, h, &card.pixels().unwrap()).unwrap();
            }
            let d = compare(&a, &b, W, 3);
            let what =
                format!("{} {name} at {seconds} s: {} pixels differ, mean {:.3}", gpu.adapter(), d.different, d.mean);
            println!("{what}");
            // Measured (2026-12-10): at worst 8 pixels, mean 0.088 on the RTX 3060 Ti; 12, 0.081
            // on WARP. About 10% over.
            let most = if software { (15, 0.09) } else { (11, 0.097) };
            assert!(d.different <= most.0 && d.mean <= most.1, "{what} (at most {most:?})");
        }
    }
}

#[test]
fn particles_match_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn particles_match_the_cpu_on_warp() {
    check(true);
}

#[test]
fn particles_change_the_picture_and_draw_the_same_on_one_thread_and_on_seven() {
    let (game, time) = world_after(2.0);
    let camera = views()[0].1;
    let picture = |threads, scene: &lumel::scene::Scene| {
        let settings = RenderSettings { threads, ..RenderSettings::default() };
        let mut r = Renderer::with_settings(W, H, settings);
        r.render(scene, &camera, time);
        r.pixels().to_vec()
    };
    let with = picture(1, game.scene());
    assert!(with == picture(7, game.scene()), "the same pixels for any thread count");
    let mut without = game.scene().clone();
    without.particles.clear();
    let d = compare(&with, &picture(4, &without), W, 3);
    assert!(d.different > 1000, "the particles show: {} pixels", d.different);
}
