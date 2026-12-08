//! (ignored) What scripts cost the running world: microseconds per step of
//! `scenes/playground.scene` standing still, of 200 objects each running an
//! empty or a small `on_step` handler (reads `self.at`), and of the same 200
//! objects with no script (the world's own cost). Median of 9 runs of 600
//! steps each.
//! `cargo test --release --test game_script_speed -- --ignored --nocapture`

use lumel::camera::Camera;
use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::math::Vec3;
use lumel::render::RenderSettings;
use std::path::Path;
use std::time::Instant;

/// Median microseconds per step over 9 runs of 600 steps, each from a fresh world.
fn per_step(text: &str, dir: &Path) -> f64 {
    let (scene_file, problems) = lumel::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut times = Vec::new();
    for _ in 0..9 {
        let mut game = Game::from_scene_file(&scene_file, dir).unwrap();
        let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.6, 9.0)), 0.0, false);
        let (input, mut settings) = (Input::default(), RenderSettings::default());
        advance(&mut player, &mut game, &input, &mut settings);
        let t = Instant::now();
        for _ in 0..600 {
            advance(&mut player, &mut game, &input, &mut settings);
        }
        times.push(t.elapsed().as_secs_f64() * 1e6 / 600.0);
        assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    }
    times.sort_by(f64::total_cmp);
    times[4]
}

/// A scene of `n` boxes in a grid, each with `extra` lines.
fn boxes(n: usize, extra: &str) -> String {
    let mut text = String::from("lumel scene 1\nstart 0 1.6 9 0 0\n");
    for i in 0..n {
        let (x, z) = ((i % 20) as f32 * 2.0, (i / 20) as f32 * 2.0);
        text += &format!("\nobject box {}\n  shape box\n  at {x} 0.5 -{z}\n{extra}", i + 1);
    }
    text
}

#[test]
#[ignore]
fn game_script_speed() {
    let dir = std::env::temp_dir().join(format!("lumel_{}_step_speed", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let handler = "local sum = 0\nfunction on_step()\n  sum = sum + self.at.y\n  if sum > 1000000 then\n    sum = 0\n  end\nend\n";
    std::fs::write(dir.join("small.script"), handler).unwrap();
    std::fs::write(dir.join("empty.script"), "function on_step()\nend\n").unwrap();
    let playground = std::fs::read_to_string("scenes/playground.scene").unwrap();
    let rows = [
        ("playground.scene, standing still", per_step(&playground, Path::new("scenes"))),
        ("200 objects, no script", per_step(&boxes(200, ""), &dir)),
        ("200 objects, each an empty on_step", per_step(&boxes(200, "  script empty.script\n"), &dir)),
        ("200 objects, each a small on_step", per_step(&boxes(200, "  script small.script\n"), &dir)),
    ];
    std::fs::remove_dir_all(&dir).ok();
    for (name, us) in rows {
        println!("{name}: {us:.1} us a step");
    }
}
