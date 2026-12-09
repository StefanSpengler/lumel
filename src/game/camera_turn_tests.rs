//! Tests for how the player turns a camera: yaw limits and recentring,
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

#[test]
fn recenter_turns_back_after_the_wait_and_never_while_turning() {
    let (mut game, mut player) =
        start(&scene_text("  mode orbit\n  collide 0\n  yaw 10 -180 180\n  recenter 0.5 0.1\n"));
    run_with(&mut game, &mut player, 1, &turning(40.0));
    let turned = player.camera.yaw;
    assert!((turned - 50f32.to_radians()).abs() < 1e-5);
    run_with(&mut game, &mut player, 25, &Input::default());
    assert_eq!(player.camera.yaw, turned, "waits half a second first");
    run_with(&mut game, &mut player, 6, &Input::default());
    assert!(player.camera.yaw < turned, "then turns back");
    // Turning again restarts the wait.
    run_with(&mut game, &mut player, 1, &turning(5.0));
    let again = player.camera.yaw;
    run_with(&mut game, &mut player, 20, &Input::default());
    assert_eq!(player.camera.yaw, again, "the wait starts again after a turn");
    run_with(&mut game, &mut player, 120, &Input::default());
    assert!((player.camera.yaw - 10f32.to_radians()).abs() < 1e-3, "back at START: {}", player.camera.yaw);
}
