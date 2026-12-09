//! Tests for where a camera aims and stands: lookahead, confine and
//! occlude-time.

use super::camera_motion_tests::{run_with, scene_text, start};
use crate::control::command::{CameraValue, Command, RigValue, Value};
use crate::control::Input;

/// The live camera's report after `steps` of `camera` (scene_text's cart slides along +x).
fn report(camera: &str, steps: usize) -> super::cameras::Report {
    let (mut game, mut player) = start(&scene_text(camera));
    run_with(&mut game, &mut player, steps, &Input::default());
    game.cameras().unwrap().report(&game, &player)
}

#[test]
fn lookahead_aims_ahead_of_a_moving_target_by_its_velocity() {
    let base = "  mode orbit\n  target cart\n  collide 0\n";
    let plain = report(base, 40);
    let off = report(&format!("{base}  lookahead 0\n"), 40);
    assert_eq!((off.position, off.target), (plain.position, plain.target), "0 changes no bit");
    let sharp = report(&format!("{base}  lookahead 0.5\n  lookahead-smooth 0\n"), 40);
    let ahead = sharp.target - plain.target;
    // The cart slides along +x at several metres a second: half a second of it.
    assert!(ahead.x > 1.0 && ahead.y.abs() < 1e-4 && ahead.z.abs() < 1e-4, "ahead along x: {ahead:?}");
    let smooth = report(&format!("{base}  lookahead 0.5\n  lookahead-smooth 0.3\n"), 40);
    let eased = smooth.target.x - plain.target.x;
    assert!(eased > 0.0 && eased <= ahead.x + 1e-3, "the smoothed lead builds up to it: {eased} {}", ahead.x);
}

#[test]
fn confine_keeps_the_camera_in_a_box_facing_the_same_way() {
    let room = "object room\n  shape box\n  at 0 2 2\n  size 6 4 6\n  visible off\n  solid off\n";
    let base = "  mode orbit\n  collide 0\n  distance 8\n";
    let text = |camera: &str| format!("{}{room}", scene_text(camera));
    let view = |text: &str| {
        let (mut game, mut player) = start(text);
        run_with(&mut game, &mut player, 5, &Input::default());
        (game.view(&player), game)
    };
    let (free, _) = view(&text(base));
    assert!(free.position.z > 5.5, "it wants to be 8 m back: {:?}", free.position);
    let (kept, mut game) = view(&text(&format!("{base}  confine room\n")));
    let p = kept.position;
    assert!(p.z <= 5.0 + 1e-4 && p.x.abs() <= 3.0 + 1e-4 && (0.0..=4.0 + 1e-4).contains(&p.y), "inside: {p:?}");
    assert_eq!((kept.yaw, kept.pitch), (free.yaw, free.pitch), "it slides, still facing the same way");
    // A command ends it, as any camera property.
    game.run(&Command::parse_line("set camera c confine none").unwrap()).unwrap();
    let value = game.cameras().unwrap().value("c", CameraValue::Rig(RigValue::Confine));
    assert_eq!(value, Some(Value::Name("none".into())));
    let problems = crate::scene_file::parse(&scene_text("  mode orbit\n  confine nowhere\n")).1;
    assert!(problems.iter().any(|p| p.error && p.what.contains("'nowhere'")), "check names it: {problems:?}");
}

/// Steps after a wall drops between the player and the camera until the camera pulls in.
fn pull_in_after(camera: &str) -> usize {
    let wall = "object wall\n  shape box\n  at 0 1.6 50\n  size 6 6 0.2\n";
    let (mut game, mut player) = start(&format!("{}{wall}", scene_text(camera)));
    run_with(&mut game, &mut player, 30, &Input::default());
    let far = game.cameras().unwrap().report(&game, &player).distance;
    game.run(&Command::parse_line("set object wall at 0 1.6 3").unwrap()).unwrap();
    for i in 1..200 {
        run_with(&mut game, &mut player, 1, &Input::default());
        if game.cameras().unwrap().report(&game, &player).distance < far - 1.0 {
            return i;
        }
    }
    panic!("it never pulled in");
}

#[test]
fn occlude_time_lets_a_brief_block_pass_before_pulling_in() {
    let base = "  mode orbit\n  collide 0.2\n  distance 6\n";
    let at_once = pull_in_after(base);
    assert!(at_once <= 2, "at once by default: {at_once}");
    let late = pull_in_after(&format!("{base}  occlude-time 0.5\n"));
    assert!((29..=32).contains(&late), "after half a second: {late} steps");
}

#[test]
fn check_knows_the_new_lines() {
    for (camera, wanted) in [
        ("  mode orbit\n  lookahed 0.3\n", "did you mean lookahead"),
        ("  mode orbit\n  lookahead 5\n", "out of range"),
        ("  mode orbit\n  occlude-time -1\n", "out of range"),
    ] {
        let problems = crate::scene_file::parse(&scene_text(camera)).1;
        let all = format!("{problems:?}");
        assert!(problems.iter().any(|p| p.error) && all.contains(wanted), "{camera}: {all}");
    }
    let warned = crate::scene_file::parse(&scene_text("  mode first-person\n  lookahead 0.3\n")).1;
    assert!(warned.iter().any(|p| !p.error), "first person doesn't use it: {warned:?}");
    // A layer name no object is in, in a line or a command: a warning with the name it may mean.
    let glass = "object pane\n  shape box\n  layer glass\n";
    let typo = format!("{}{glass}", scene_text("  mode orbit\n  collides-with glas default\n"));
    let problems = crate::scene_file::parse(&typo).1;
    assert!(problems.iter().any(|p| !p.error && p.fix.contains("did you mean glass?")), "{problems:?}");
    let line = format!("{}{glass}  set camera c collides-with glas\n", scene_text("  mode orbit\n"));
    let found = crate::scene_file::parse(&line).1;
    assert!(found.iter().any(|p| !p.error && p.fix.contains("did you mean glass?")), "{found:?}");
    // At run time (a command or a script) it is an error, not walls quietly gone.
    let (mut game, _) = start(&format!("{}{glass}", scene_text("  mode orbit\n")));
    let mut host = super::script_host::World { game: &mut game, me: None, other: None };
    assert_eq!(crate::script::Host::camera_names(&mut host), ["c"], "camera_names(), as every table lists");
    let typo = game.run(&Command::parse_line("set camera c collides-with glas").unwrap());
    assert!(typo.is_err_and(|e| e.contains("'glas'")), "an unknown layer");
    game.run(&Command::parse_line("set camera c collides-with glass").unwrap()).unwrap();
    // The old object line says what replaced it, as a command does.
    let old = crate::scene_file::parse(&format!("{}object hedge\n  shape box\n  see-through\n", scene_text(""))).1;
    assert!(old.iter().any(|p| p.error && p.kind == "old_line" && p.fix.contains("collides-with")), "{old:?}");
    let set = Command::parse_line("set object hedge see-through on");
    assert!(set.is_err_and(|(_, _, fix)| fix.contains("collides-with")), "a command says it too");
}
