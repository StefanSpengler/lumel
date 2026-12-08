//! (ignored) What the menu.scene UI costs on the card, as the window draws it:
//! the demo world, then the UI over it, at 2560x1440. Fresh at 150% text,
//! and after stepping the text size 100 -> 125 -> 150 with the same glyph
//! cache (what the window does), and the HUD alone after that. Per case:
//! median and spread of 9 runs of 60 frames, wall time per frame with the
//! card finishing each run (no vsync, so the card sets the pace), and the
//! card's own scene time (`shadow + pixels + post`, what the window's title shows).
//! `cargo test --release --test ui_gpu_speed -- --ignored --nocapture`

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::math::Vec3;
use lumel::render::RenderSettings;
use lumel::text::Glyphs;
use lumel::ui::{self, Ui, UiState, Values};
use std::time::Instant;

const SIZE: (usize, usize) = (2560, 1440);

fn run(gpu: &mut GpuRenderer, ui: &Ui, state: &UiState, glyphs: &mut Glyphs) -> String {
    let scene = World::Demo.build(None);
    let camera = Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(Vec3::new(0.0, 1.0, 0.0));
    let values = Values { score: 2, steps: 600, coins_left: 1, fps: 60, ..Values::default() };
    let frame = ui::frame(ui, state, &ui::layout(ui, state, SIZE, &values));
    let (mut wall, mut card) = (Vec::new(), Vec::new());
    for _ in 0..9 {
        gpu.finish().unwrap();
        gpu.take_average_times();
        let start = Instant::now();
        for _ in 0..60 {
            gpu.render(&scene, &camera, 1.0).unwrap();
            gpu.draw_ui(&frame, glyphs).unwrap();
        }
        gpu.finish().unwrap();
        wall.push(start.elapsed().as_secs_f64() * 1000.0 / 60.0);
        let t = gpu.take_average_times().unwrap();
        card.push((t.shadow + t.pixels + t.post) as f64);
    }
    let spread = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        format!("{:.3} ({:.3}-{:.3})", v[4], v[0], v[8])
    };
    format!("frame {} ms, scene on card {} ms", spread(&mut wall), spread(&mut card))
}

#[test]
#[ignore]
fn ui_gpu_time_after_text_size_changes() {
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let screen = |name: &str, size| UiState {
        stack: ui.screen(name).into_iter().collect(),
        text_size: size,
        size: SIZE,
        ..UiState::start(&ui)
    };
    let mut gpu = GpuRenderer::headless(SIZE.0, SIZE.1, RenderSettings::default(), GpuOptions::default()).unwrap();
    run(&mut gpu, &ui, &screen("none", 100), &mut Glyphs::default()); // warm up
    println!("no UI: {}", run(&mut gpu, &ui, &screen("none", 100), &mut Glyphs::default()));
    println!("options, fresh at 150%: {}", run(&mut gpu, &ui, &screen("options", 150), &mut Glyphs::default()));
    println!("hud, fresh at 150%: {}", run(&mut gpu, &ui, &screen("hud", 150), &mut Glyphs::default()));
    let mut glyphs = Glyphs::default();
    for size in [100, 125] {
        run(&mut gpu, &ui, &screen("options", size), &mut glyphs);
    }
    println!("options at 150% after 100 and 125: {}", run(&mut gpu, &ui, &screen("options", 150), &mut glyphs));
    println!("hud at 150% after that: {}", run(&mut gpu, &ui, &screen("hud", 150), &mut glyphs));
}

/// (ignored) The same scene with no UI at all, paced like the window with
/// vsync (one frame, then a wait to ~16 ms), for 12 seconds: the card's
/// scene time each second. Shows whether the title's number changes with
/// the card's clock (a lightly loaded card slows down) rather than with the UI.
#[test]
#[ignore]
fn scene_gpu_time_at_sixty_frames_a_second() {
    let mut gpu = GpuRenderer::headless(SIZE.0, SIZE.1, RenderSettings::default(), GpuOptions::default()).unwrap();
    let scene = World::Demo.build(None);
    let camera = Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(Vec3::new(0.0, 1.0, 0.0));
    for second in 0..12 {
        gpu.take_average_times();
        for _ in 0..60 {
            let start = Instant::now();
            gpu.render(&scene, &camera, 1.0).unwrap();
            gpu.finish().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(16).saturating_sub(start.elapsed()));
        }
        let t = gpu.take_average_times().unwrap();
        println!("second {second}: scene on card {:.3} ms", t.shadow + t.pixels + t.post);
    }
}
