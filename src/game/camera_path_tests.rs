//! Tests for cameras riding paths: where path-at puts them, each
//! path-follow, the path's roll, saving, and every problem `check` reports.

use super::camera_motion_tests::{run_with, start};
use crate::control::command::{CameraValue, Command, RigValue, Value};
use crate::control::Input;
use crate::math::Vec3;

/// A straight 20 m path at height 3 (rolled 20 degrees at its end), a cart
/// sliding 12 m along x in 2 s, and fixed camera `c` with `lines` on it.
fn scene(lines: &str) -> String {
    format!(
        "lumel scene 1\nstart 0 1.6 10 0 0\n\npath rail\n  point -10 3 5\n  point 10 3 5 20\n\ncamera c\n  mode fixed\n  \
         look-at cart\n  path rail\n{lines}\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 80 1 80\n\nobject cart\n  \
         shape box\n  at 0 0.5 -5\n  mover 12 0.5 -5 2\n"
    )
}

fn path_at(game: &super::Game) -> f32 {
    match game.cameras().unwrap().value("c", CameraValue::Rig(RigValue::PathAt)).unwrap() {
        Value::Numbers(v) => v[0],
        other => panic!("{other:?}"),
    }
}

#[test]
fn path_at_places_the_camera_and_set_moves_it() {
    let (mut game, mut player) = start(&scene("  path-at 5\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    let at = game.view(&player).position;
    assert!((at - Vec3::new(-5.0, 3.0, 5.0)).length() < 1e-3, "5 m along: {at:?}");
    game.run(&Command::parse_line("set camera c path-at 15").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default());
    assert!((game.view(&player).position - Vec3::new(5.0, 3.0, 5.0)).length() < 1e-3);
    game.run(&Command::parse_line("set camera c path-at 500").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default());
    assert!((path_at(&game) - 20.0).abs() < 1e-4, "kept on the path and written back: {}", path_at(&game));
    assert!((game.view(&player).position - Vec3::new(10.0, 3.0, 5.0)).length() < 1e-3);
    let err = game.run(&Command::parse_line("set camera c path nope").unwrap()).unwrap_err();
    assert!(err.contains("no path called 'nope'"), "{err}");
    // Off the path again: back at the camera's at line (none written: the origin).
    game.run(&Command::parse_line("set camera c path none").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default());
    assert_eq!(game.view(&player).position, Vec3::ZERO);
}

#[test]
fn path_follow_speed_moves_it_and_nearest_tracks_what_it_looks_at() {
    let (mut game, mut player) = start(&scene("  path-follow speed\n  path-speed 2\n"));
    run_with(&mut game, &mut player, 30, &Input::default());
    assert!((path_at(&game) - 1.0).abs() < 1e-4, "2 m/s for half a second: {}", path_at(&game));
    run_with(&mut game, &mut player, 600, &Input::default());
    assert!((path_at(&game) - 20.0).abs() < 1e-4, "stops at the end: {}", path_at(&game));
    let (mut near, mut p) = start(&scene("  path-follow nearest\n"));
    for steps in [1, 30, 30] {
        run_with(&mut near, &mut p, steps, &Input::default());
        let cart = near.cameras().unwrap().report(&near, &p).target;
        let at = near.view(&p).position;
        assert!((at.x - cart.x).abs() < 0.05, "level with the cart: {} vs {}", at.x, cart.x);
    }
}

#[test]
fn the_path_rolls_the_view_and_saves_and_checks() {
    let (mut game, mut player) = start(&scene("  path-at 20\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    let view = game.view(&player);
    let right = view.right();
    assert!(right.y.abs() > 0.3, "rolled 20 degrees at the end: {right:?}");
    let text = scene("  path-at 4\n  path-follow speed\n  path-speed -1.5\n");
    let (file, problems) = crate::scene_file::parse(&text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(file.to_text(), text, "a path and its camera lines save byte for byte");
    let problem = |text: &str, wanted: &str| {
        let (_, problems) = crate::scene_file::parse(text);
        assert!(
            problems.iter().any(|p| p.error && format!("{} {}", p.what, p.fix).contains(wanted)),
            "{wanted}: {problems:?}"
        );
    };
    problem(&scene("").replace("  path rail\n", "  path rial\n"), "did you mean rail");
    problem(&scene("").replace("  point 10 3 5 20\n", ""), "a path needs two or more");
    problem(&scene("").replace("path rail\n", ""), "'point' must be inside a path");
    problem(&scene("").replace("  point -10 3 5\n", "  point -10 3\n"), "point X Y Z [ROLL]");
    problem(
        &scene("").replace("\nobject floor", "\nbind k set camera c path rial\n\nobject floor"),
        "no path called 'rial'",
    );
}
