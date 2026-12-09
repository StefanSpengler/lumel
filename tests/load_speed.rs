//! (ignored) How long a big scene file takes to load, in its two steps:
//! reading it (`scene_file::parse`, every check included) and making the
//! world from it (`Game::from_scene_file`), for 1,000, 10,000 and 50,000
//! boxes, and 10,000 that each name two others. Median and spread of 5 runs, in milliseconds. Both steps must grow
//! about in step with the object count (no step that compares every object
//! with every other one).
//! `cargo test --release --test load_speed -- --ignored --nocapture`

use lumel::game::Game;
use std::time::Instant;

/// `n` boxes on a square grid, every seventh spinning; with `names`, each
/// also names two others (a trigger and a rule's command).
fn grid(n: usize, names: bool) -> String {
    let side = (n as f64).sqrt().ceil() as usize;
    let mut text = String::from("lumel scene 1\nstart 0 1.6 9 0 0\n");
    for i in 0..n {
        let (x, z) = ((i % side) as f32 * 2.0, (i / side) as f32 * 2.0);
        text += &format!("object b{i}\n  shape box\n  at {x} 0.5 {z}\n  size {}\n", 0.5 + (i % 3) as f32 * 0.5);
        if i % 7 == 0 {
            text += "  spin 0 1 0\n";
        }
        if names {
            text +=
                &format!("  trigger remove b{}\n  on touched set object b{} color 1 0 0\n", (i + 1) % n, (i * 7) % n);
        }
    }
    text
}

fn spread(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    format!("{:.1} ms (from {:.1} to {:.1})", ms[ms.len() / 2], ms[0], ms[ms.len() - 1])
}

#[test]
#[ignore]
fn load_speed() {
    for (n, names) in [(1_000, false), (10_000, false), (50_000, false), (10_000, true)] {
        let text = grid(n, names);
        let (mut parse, mut build) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            let t = Instant::now();
            let (scene_file, problems) = lumel::scene_file::parse(&text);
            parse.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(problems.iter().all(|p| !p.error), "{:?}", &problems[..1]);
            let t = Instant::now();
            let game = Game::from_scene_file(&scene_file, std::path::Path::new("scenes")).unwrap();
            build.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(game.scene().objects.len(), n);
        }
        let what = if names { ", each naming two others" } else { "" };
        println!("{n} boxes{what}: parse {}, world {}", spread(parse), spread(build));
    }
}
