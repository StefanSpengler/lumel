//! Tests for how the player turns a camera: yaw limits, timed turns,
//! and how switches between cameras move (blend curves and spaces).

use super::camera_motion_tests::{run_with, scene_text, start};
use crate::control::Input;

fn turning(degrees: f32) -> Input {
    let mut input = Input::default();
    input.turn = [(degrees * 1000.0) as i32, 0];
    input
}

#[test]
fn yaw_limits_hold_the_players_turn_and_start_sets_it() {
    let (mut game, mut player) = start(&scene_text("  mode orbit\n  collide 0\n  yaw 20 -45 45\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    assert!((player.camera.yaw - 20f32.to_radians()).abs() < 1e-5, "START on going live: {}", player.camera.yaw);
    run_with(&mut game, &mut player, 1, &turning(90.0));
    assert!((player.camera.yaw - 45f32.to_radians()).abs() < 1e-5, "held at MAX: {}", player.camera.yaw);
    assert!(!game.cameras().unwrap().turns_with_mouse(), "frames don't show the mouse past the limit");
    run_with(&mut game, &mut player, 1, &turning(-30.0));
    assert!((player.camera.yaw - 15f32.to_radians()).abs() < 1e-5, "back inside: {}", player.camera.yaw);
    assert!(game.cameras().unwrap().turns_with_mouse());
    run_with(&mut game, &mut player, 1, &turning(-400.0));
    assert!((player.camera.yaw + 45f32.to_radians()).abs() < 1e-5, "a turn past a full circle stops at MIN");
    // The default limits nothing.
    let (mut free, mut p) = start(&scene_text("  mode orbit\n  collide 0\n"));
    run_with(&mut free, &mut p, 1, &turning(300.0));
    assert!((p.camera.yaw - 300f32.to_radians()).abs() < 1e-4);
}

/// The view `steps` after switching from fixed camera a to fixed camera b, with `lines` on top.
fn switched(lines: &str, b_lines: &str, steps: usize) -> (crate::camera::Camera, crate::camera::Camera) {
    let text = format!(
        "lumel scene 1\nstart 0 1.6 0 0 0\n{lines}\ncamera a\n  mode fixed\n  at 0 5 10\n  look 0 1 0\n  \
         priority 1\n\ncamera b\n  mode fixed\n  at 10 5 0\n  look 0 1 0\n{b_lines}\nobject floor\n  shape box\n  \
         at 0 -0.5 0\n  size 40 1 40\n"
    );
    let (mut game, mut player) = start(&text);
    run_with(&mut game, &mut player, 1, &Input::default());
    let a = game.view(&player);
    game.use_camera("b").unwrap();
    run_with(&mut game, &mut player, steps, &Input::default());
    (a, game.view(&player))
}

#[test]
fn blend_curves_time_the_switch_and_blend_space_picks_its_path() {
    let (_, end) = switched("blend 1", "", 61);
    let (a, half) = switched("blend 1 linear", "  blend-space straight\n", 30);
    assert!((half.position - a.position.lerp(end.position, 0.5)).length() < 1e-3, "straight, linear: half way");
    let (_, smooth_early) = switched("blend 1", "  blend-space straight\n", 6);
    let (_, linear_early) = switched("blend 1 linear", "  blend-space straight\n", 6);
    let gone = |c: &crate::camera::Camera| (c.position - a.position).length();
    assert!(gone(&smooth_early) < gone(&linear_early), "smooth starts gently");
    let (_, out_early) = switched("blend 1 out", "  blend-space straight\n  blend-exp 4\n", 6);
    assert!(gone(&out_early) > gone(&linear_early), "out starts fast");
    let (_, cut) = switched("blend 1 cut", "", 1);
    assert_eq!(cut, end, "a cut is there at once");
    // Orbit (the default) swings around the look point: the distance to it holds, unlike a straight line.
    let (_, swing) = switched("blend 1 linear", "", 30);
    let reach = |c: &crate::camera::Camera| (c.position - crate::math::Vec3::new(0.0, 1.0, 0.0)).length();
    assert!((reach(&swing) - reach(&a)).abs() < 1e-3 && (reach(&half) - reach(&a)).abs() > 1.0);
    let (_, round) = switched("blend 1 linear", "  blend-space cylinder\n", 30);
    assert!((round.position.y - 5.0).abs() < 1e-3, "cylinder keeps level: {:?}", round.position);
}

#[test]
fn the_mouse_starts_at_its_line_commands_change_it_and_zooming_slows_it() {
    use crate::control::command::Command;
    let lines = "  mode orbit\n  collide 0\n  fov 60\n  fov-scale 1\n";
    let (mut game, mut player) = start(&scene_text(lines).replacen("\n", "\nmouse 0.4 0.2 invert-x\n", 1));
    run_with(&mut game, &mut player, 1, &Input::default());
    let m = game.mouse();
    assert_eq!((m.sensitivity, m.sensitivity_y, m.invert_x, m.invert_y), (0.4, 0.2, true, false));
    assert!(game.scene_props().is_none(), "the mouse line alone sets no scene property for inspect");
    assert_eq!(game.mouse_with(m), m, "at the file's fov nothing changes");
    for line in ["set scene mouse-sensitivity 0.3 0.1", "set scene mouse-invert-y on", "set camera c fov 30"] {
        game.run(&Command::parse_line(line).unwrap()).unwrap();
    }
    run_with(&mut game, &mut player, 1, &Input::default());
    let m = game.mouse();
    assert_eq!((m.sensitivity, m.sensitivity_y, m.invert_y), (0.3, 0.1, true));
    // fov-scale 1: tan(15) / tan(30) as far per count at 30 degrees.
    let zoomed = game.mouse_with(m);
    let want = 0.3 * (15f32.to_radians().tan() / 30f32.to_radians().tan());
    assert!((zoomed.sensitivity - want).abs() < 1e-5, "{} vs {want}", zoomed.sensitivity);
    let (mut plain, mut p) = start(&scene_text("  mode orbit\n  fov 60\n"));
    plain.run(&Command::parse_line("set camera c fov 30").unwrap()).unwrap();
    run_with(&mut plain, &mut p, 1, &Input::default());
    assert_eq!(plain.mouse_with(plain.mouse()), plain.mouse(), "fov-scale 0 never scales");
    let schema = &crate::game::schema::SCHEMA;
    let source = "function f()\nset_scene(\"mouse_invert_x\", true)\nlocal s = get_scene(\"mouse_sensitivity\")\nend\n";
    let problems = crate::script::check(source, schema);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
}

#[test]
fn a_timed_turn_goes_the_short_way_and_a_turn_of_the_players_stops_it() {
    use crate::control::command::Command;
    let (mut game, mut player) = start(&scene_text("  mode orbit\n  collide 0\n"));
    run_with(&mut game, &mut player, 1, &turning(170.0));
    assert_eq!(game.idle_time(), 0.0, "it just turned");
    run_with(&mut game, &mut player, 30, &Input::default());
    assert!((game.idle_time() - 0.5).abs() < 1e-6, "idle since the turn: {}", game.idle_time());
    assert!((game.player_turn()[0] - 170.0).abs() < 1e-3);
    // 170 to -170 is 20 degrees across the back, not 340 round the front.
    game.run(&Command::parse_line("set player turn -170 0 0.5 in-out").unwrap()).unwrap();
    run_with(&mut game, &mut player, 15, &Input::default());
    let half = player.camera.yaw.to_degrees();
    assert!((half.abs() - 180.0).abs() < 0.5, "half way, at the back: {half}");
    run_with(&mut game, &mut player, 15, &Input::default());
    assert!((player.camera.yaw.to_degrees() - 190.0).abs() < 1e-3, "there: {}", player.camera.yaw.to_degrees());
    // A turn of the player's own ends a blend under way.
    game.run(&Command::parse_line("set player turn 0 0 1").unwrap()).unwrap();
    run_with(&mut game, &mut player, 10, &Input::default());
    run_with(&mut game, &mut player, 1, &turning(1.0));
    let mine = player.camera.yaw;
    run_with(&mut game, &mut player, 20, &Input::default());
    assert_eq!(player.camera.yaw, mine, "the blend let go");
    assert!(game.idle_time() < 0.5, "and the rest started again");
}

#[test]
fn a_timed_turn_tilts_within_the_pitch_limits_and_waits_out_a_pause() {
    use crate::control::command::Command;
    use crate::control::Toggle;
    let (mut game, mut player) = start(&scene_text("  mode orbit\n  collide 0\n  pitch -10 -30 30\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    // Under half a step's time: done at once.
    game.run(&Command::parse_line("set player turn 90 20 0.001").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default());
    assert!(
        (player.camera.yaw.to_degrees() - 90.0).abs() < 1e-3 && (player.camera.pitch.to_degrees() - 20.0).abs() < 1e-3
    );
    // Past the camera's pitch limit: it stops at 30.
    game.run(&Command::parse_line("set player turn 90 -85.9 0.5 out").unwrap()).unwrap();
    run_with(&mut game, &mut player, 30, &Input::default());
    assert!((player.camera.pitch.to_degrees() + 30.0).abs() < 1e-3, "{}", player.camera.pitch.to_degrees());
    // Paused (P), neither the turn nor the rest goes on.
    game.run(&Command::parse_line("set player turn 0 0 1").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default().press(Toggle::Pause));
    let (held, idle) = (player.camera.yaw, game.idle_time());
    run_with(&mut game, &mut player, 20, &Input::default());
    assert_eq!((player.camera.yaw, game.idle_time()), (held, idle), "both wait");
    run_with(&mut game, &mut player, 1, &Input::default().press(Toggle::Pause));
    run_with(&mut game, &mut player, 70, &Input::default());
    assert!(player.camera.yaw.abs() < 1e-4, "then it carries on to 0: {}", player.camera.yaw.to_degrees());
}
