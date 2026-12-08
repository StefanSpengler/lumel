//! How long a world step takes with and without rules: a plain scene (no
//! rules: must cost what it did before rules existed), the rules example,
//! and 1000 tweens running at once. Ignored by default (timing depends on
//! the machine); run with
//! `cargo test --release --test rules_speed -- --ignored --nocapture`.
//! Each case prints the median and spread of 9 runs, in microseconds per step.

use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::render::RenderSettings;
use std::time::Instant;

/// Microseconds per step over `steps` steps of a fresh world, median and spread of 9 runs.
fn per_step(text: &str, dir: &str, steps: usize) -> Option<(f64, f64, f64)> {
    let (scene_file, problems) = lumel::scene_file::parse(text);
    if problems.iter().any(|p| p.error) {
        return None;
    }
    let mut runs: Vec<f64> = (0..9)
        .map(|_| {
            let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(dir)).unwrap();
            let mut player = Player::new(scene_file.start_camera(), 0.0, false);
            let mut settings = RenderSettings::default();
            let input = Input::default();
            advance(&mut player, &mut game, &input, &mut settings); // the start, not timed
            let start = Instant::now();
            for _ in 0..steps {
                advance(&mut player, &mut game, &input, &mut settings);
            }
            start.elapsed().as_secs_f64() * 1e6 / steps as f64
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    Some((runs[4], runs[0], runs[8]))
}

/// `n` objects in a grid; `extra` goes in each one's block.
fn grid(n: usize, extra: &str) -> String {
    let mut text = String::from("lumel scene 1\nstart 0 50 0 0 0\n");
    for i in 0..n {
        let (x, z) = ((i % 40) as f32 * 2.0, (i / 40) as f32 * 2.0);
        text += &format!("object box {i}\n  shape box\n  at {x} 0 {z}\n  spin 0 1 0\n{extra}");
    }
    text
}

#[test]
#[ignore]
fn step_time_with_and_without_rules() {
    let coins = std::fs::read_to_string("scenes/coins.scene").unwrap();
    // Missing in builds from before rules (the speed test is also run on those, for before/after).
    let rules = std::fs::read_to_string("scenes/rules.scene").unwrap_or_default();
    let cases = [
        ("coins.scene (plain)", coins, 2000),
        ("1000 plain spinning boxes", grid(1000, "  collectible\n"), 300),
        ("rules.scene", rules, 2000),
        ("1000 boxes, 1000 tweens running", grid(1000, "  on start set object self at 0 9 0 600\n"), 300),
        ("1000 boxes, 1000 color tweens", grid(1000, "  on start set object self color 1 0 0 600\n"), 300),
    ];
    for (name, text, steps) in cases {
        match per_step(&text, "scenes", steps) {
            Some((median, lo, hi)) => println!("{name}: {median:.2} us per step (from {lo:.2} to {hi:.2})"),
            None => println!("{name}: not in this build"),
        }
    }
}
