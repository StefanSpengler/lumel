//! Walkers worked out ahead on every core step exactly as one by one: a
//! packed crowd that keeps bumping (most guesses redone), a spread out one
//! (most kept), walls, a step, a spinning plate, lifts carrying walkers,
//! walkers stacked on walkers and the walking player among them, every
//! step's bits compared.

use super::props::{ObjectValue, Value};
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

/// The scene: walkers packed 0.8 m apart and spread 7 m apart, and things to meet.
fn lines() -> String {
    let mut s = String::from("lumel scene 1\nstart 0 1 0 0 0\nplayer walk\n");
    s += "object floor\n  shape box\n  at 0 -0.5 0\n  size 300 1 300\n";
    s += "object wall\n  shape box\n  at 5 1 3\n  size 1 2 12\n";
    s += "object ledge\n  shape box\n  at -6 0.15 -6\n  size 6 0.3 6\n";
    s += "object plate\n  shape box\n  at 12 0.1 -12\n  size 8 0.2 8\n  spin 0 0.6 0\n";
    for k in 0..4 {
        s += &format!("object lift {k}\n  shape box\n  at {} 0.3 20\n  size 3 0.2 3\n  mover 6 0 0 3\n", k * 8 - 20);
    }
    let walker = |name: String, x: f32, y: f32, z: f32| {
        format!("object {name}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} {y} {z}\n  walker\n")
    };
    for i in 0..120 {
        s += &walker(format!("packed {i}"), (i % 12) as f32 * 0.8 - 4.0, 0.901, (i / 12) as f32 * 0.8 - 4.0);
    }
    for i in 0..80 {
        s += &walker(format!("spread {i}"), (i % 10) as f32 * 7.0 - 60.0, 0.901, (i / 10) as f32 * 7.0 + 30.0);
    }
    for k in 0..4 {
        s += &walker(format!("rider {k}"), (k * 8 - 20) as f32, 1.301, 20.0);
        s += &walker(format!("stacked {k}"), (k * 8 - 20) as f32, 3.111, 20.0);
    }
    s
}

/// Every walker's id, place and body, as bits.
fn state(game: &Game) -> String {
    game.walkers()
        .iter()
        .map(|(id, at, body)| format!("{id:?} {:?} {body:?}", [at.x.to_bits(), at.y.to_bits(), at.z.to_bits()]))
        .collect()
}

#[test]
fn walkers_worked_out_ahead_step_as_one_by_one() {
    let (scene_file, problems) = crate::scene_file::parse(&lines());
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut games: Vec<Game> = (0..2).map(|_| Game::from_scene_file(&scene_file, Path::new(".")).unwrap()).collect();
    games[1].walkers.as_mut().unwrap().ahead = false;
    let mut players: Vec<Player> =
        (0..2).map(|_| Player::new(Camera::new(Vec3::new(-2.0, 1.601, -2.0)), 0.0, false)).collect();
    let ids: Vec<ObjectId> = games[0].walkers().iter().map(|w| w.0).collect();
    let mut seed = 5u32;
    for step in 0..150 {
        // New wanted velocities now and then, the same for both.
        let mut wants = Vec::new();
        for &id in &ids {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if step % 20 == 0 || seed >> 29 == 0 {
                let a = (seed >> 8) as f32 / (1 << 24) as f32 * std::f32::consts::TAU;
                wants.push((id, [a.cos() * 3.0, 0.0, a.sin() * 3.0]));
            }
        }
        let input = if step % 50 < 25 { Input::default().hold(crate::control::Key::W) } else { Input::default() };
        for (game, player) in games.iter_mut().zip(&mut players) {
            for &(id, v) in &wants {
                game.set_property(id, ObjectValue::Walk, Value::numbers(&v), 0.0, Ease::Linear).unwrap();
            }
            advance(player, game, &input, &mut RenderSettings::default());
        }
        assert_eq!(state(&games[0]), state(&games[1]), "step {step}");
        assert_eq!(players[0].camera.position, players[1].camera.position, "step {step}");
    }
    let w = games[0].walkers.as_ref().unwrap();
    // One core works nothing out ahead (nothing to compare then).
    if crate::render::parallel::default_threads() > 1 {
        assert!(w.kept > 5000 && w.redone > 2000, "kept {} guesses, redid {}", w.kept, w.redone);
    }
}

#[test]
fn walkers_step_as_one_by_one_when_a_command_moves_one_among_them() {
    // A spinning walker standing still, put somewhere new by a command now
    // and then, and walkers after it in slot order walking into it.
    let mut s = String::from("lumel scene 1\nstart 0 1 -40 0 0\n");
    s += "object floor\n  shape box\n  at 0 -0.5 0\n  size 300 1 300\n";
    s += "object spinner\n  shape box\n  size 0.7 1.8 0.7\n  at 0 0.901 0\n  spin 0 2 0\n  walker\n";
    for i in 0..70 {
        let (x, z) = ((i % 10) as f32 * 1.2 - 6.0, (i / 10) as f32 * 1.2 + 4.0);
        s += &format!("object runner {i}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} 0.901 {z}\n  walker\n");
    }
    let (scene_file, problems) = crate::scene_file::parse(&s);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut games: Vec<Game> = (0..2).map(|_| Game::from_scene_file(&scene_file, Path::new(".")).unwrap()).collect();
    games[1].walkers.as_mut().unwrap().ahead = false;
    let mut players: Vec<Player> =
        (0..2).map(|_| Player::new(Camera::new(Vec3::new(0.0, 1.6, -40.0)), 0.0, false)).collect();
    let spinner = games[0].find("spinner").unwrap();
    let runners: Vec<ObjectId> = games[0].walkers().iter().map(|w| w.0).filter(|&id| id != spinner).collect();
    for step in 0..120 {
        for game in &mut games {
            if step == 0 {
                for &id in &runners {
                    game.set_property(id, ObjectValue::Walk, Value::numbers(&[0.0, 0.0, -2.5]), 0.0, Ease::Linear)
                        .unwrap();
                }
            }
            if step % 8 == 4 {
                // Into the runners' way, a little further on each time.
                let x = (step % 5) as f32 * 1.2 - 2.4;
                let at = Value::numbers(&[x, 0.901, 6.0 - step as f32 * 0.04]);
                game.set_property(spinner, ObjectValue::At, at, 0.0, Ease::Linear).unwrap();
            }
        }
        for (game, player) in games.iter_mut().zip(&mut players) {
            advance(player, game, &Input::default(), &mut RenderSettings::default());
        }
        assert_eq!(state(&games[0]), state(&games[1]), "step {step}");
    }
}
