//! (ignored) What asking the world costs, in worlds of 1,000, 10,000 and
//! 50,000 boxes on a grid (2 m apart, sizes 0.5 to 1.5 m): making the index
//! at the first question, one raycast (40 m across the grid), one
//! overlap_sphere (radius 3 m), a raycast right after 100 objects moved
//! (the moving tree is rebuilt), and a whole step of a scene script asking
//! 100 raycasts, beside the same world with no script. Median and spread of 9 runs.
//! `cargo test --release --test query_speed -- --ignored --nocapture`

use lumel::camera::Camera;
use lumel::control::command::{ObjectValue, Value};
use lumel::control::{Input, Player};
use lumel::game::queries::{Ask, Filter};
use lumel::game::{advance, Ease, Game};
use lumel::math::Vec3;
use lumel::render::RenderSettings;
use std::time::Instant;

/// `n` boxes on a square grid, each with `extra` lines.
fn grid(n: usize, extra: &str) -> String {
    let side = (n as f64).sqrt().ceil() as usize;
    let mut text = String::from("lumel scene 1\nstart 0 1.6 9 0 0\n");
    for i in 0..n {
        let (x, z) = ((i % side) as f32 * 2.0, (i / side) as f32 * 2.0);
        let size = 0.5 + (i % 3) as f32 * 0.5;
        text += &format!("object b{i}\n  shape box\n  at {x} 0.5 {z}\n  size {size}\n{extra}");
    }
    text
}

fn world(text: &str, dir: &std::path::Path) -> Game {
    let (scene_file, problems) = lumel::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, dir).unwrap()
}

/// Median, lowest and highest of 9 timings in microseconds.
fn spread(mut runs: Vec<f64>) -> String {
    runs.sort_by(f64::total_cmp);
    format!("{:.2} us (from {:.2} to {:.2})", runs[4], runs[0], runs[8])
}

/// The i-th of a fixed set of rays across the grid (no randomness).
fn ray(i: usize, side: f32) -> Ask {
    let a = i as f32 * 0.618;
    let from = Vec3::new(side * 0.5 + 20.0 * a.cos(), 0.6, side * 0.5 + 20.0 * a.sin());
    Ask::Ray { from, dir: Vec3::new(-a.cos(), 0.0, -a.sin()), max: 40.0 }
}

/// Microseconds each of `count` questions takes, after the index is made.
fn each(game: &mut Game, count: usize, ask: impl Fn(usize) -> Ask) -> f64 {
    let t = Instant::now();
    for i in 0..count {
        std::hint::black_box(game.ask(&ask(i), &Filter::default()).unwrap());
    }
    t.elapsed().as_secs_f64() * 1e6 / count as f64
}

/// Microseconds a step over 120 steps.
fn per_step(game: &mut Game) -> f64 {
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.6, 9.0)), 0.0, false);
    let (input, mut settings) = (Input::default(), RenderSettings::default());
    advance(&mut player, game, &input, &mut settings);
    let t = Instant::now();
    for _ in 0..120 {
        advance(&mut player, game, &input, &mut settings);
    }
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    t.elapsed().as_secs_f64() * 1e6 / 120.0
}

#[test]
#[ignore]
fn query_speed() {
    let dir = std::env::temp_dir().join(format!("lumel_{}_query_speed", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_step()\n  local n = 0\n  for i = 1, 100 do\n    local a = i * 0.618\n    \
                  local hit = raycast(vec(cos(a) * 20, 0.6, sin(a) * 20), vec(-cos(a), 0, -sin(a)), 40)\n    \
                  if hit != nil then n = n + 1 end\n  end\nend\n";
    std::fs::write(dir.join("rays.script"), script).unwrap();
    for n in [1_000, 10_000, 50_000] {
        let side = (n as f64).sqrt().ceil() as f32 * 2.0;
        let plain = grid(n, "");
        let (mut build, mut one, mut overlap, mut moved, mut base, mut rays) =
            (vec![], vec![], vec![], vec![], vec![], vec![]);
        for _ in 0..9 {
            let mut game = world(&plain, &dir);
            let t = Instant::now();
            game.ask(&ray(0, side), &Filter::default()).unwrap();
            build.push(t.elapsed().as_secs_f64() * 1e6);
            one.push(each(&mut game, 1000, |i| ray(i, side)));
            let ball =
                |i: usize| Ask::OverlapBall { center: Vec3::new((i % 50) as f32, 0.5, (i % 37) as f32), radius: 3.0 };
            overlap.push(each(&mut game, 1000, ball));
            let ids: Vec<_> = game.things().map(|(id, _)| id).collect();
            let t = Instant::now();
            for round in 0..10 {
                for k in 0..100 {
                    let id = ids[(k * 7 + round) % n];
                    let to = Value::numbers(&[k as f32 * 2.0, 3.0 + round as f32, 1.0]);
                    game.set_property(id, ObjectValue::At, to, 0.0, Ease::Linear).unwrap();
                }
                std::hint::black_box(game.ask(&ray(round, side), &Filter::default()).unwrap());
            }
            moved.push(t.elapsed().as_secs_f64() * 1e6 / 10.0);
            base.push(per_step(&mut world(&plain, &dir)));
            let scripted = plain.replacen("start 0 1.6 9 0 0\n", "start 0 1.6 9 0 0\nscript rays.script\n", 1);
            rays.push(per_step(&mut world(&scripted, &dir)));
        }
        println!("{n} boxes: making the index at the first question {}", spread(build));
        println!("{n} boxes: one raycast {}", spread(one));
        println!("{n} boxes: one overlap_sphere {}", spread(overlap));
        println!("{n} boxes: 100 moves by commands, then one raycast {}", spread(moved));
        println!("{n} boxes: a step, no script {}", spread(base));
        println!("{n} boxes: a step, a script asking 100 raycasts {}", spread(rays));
    }
    std::fs::remove_dir_all(&dir).ok();
}
