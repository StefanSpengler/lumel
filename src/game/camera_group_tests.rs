//! Tests for group framing in the running world: the centre standing in
//! for the target, each framing-adjust, weights, and `check`.

use super::camera_motion_tests::{run_with, start};
use crate::control::command::Command;
use crate::control::Input;
use crate::math::Vec3;

/// Boxes `a` at x -5 and `b` at x 5 (both 1 m, centres at height 0.5), and camera `c` with `lines`.
fn scene(lines: &str) -> String {
    format!(
        "lumel scene 1\nstart 0 1.6 10 0 0\n\ncamera c\n{lines}\nobject floor\n  shape box\n  at 0 -0.5 0\n  \
         size 80 1 80\n\nobject a\n  shape box\n  at -5 0.5 0\n\nobject b\n  shape box\n  at 5 0.5 0\n"
    )
}

/// The radius around both boxes, over the framing size of 0.5.
fn wanted() -> f32 {
    (5.0 + 3f32.sqrt() * 0.5) / 0.5
}

fn after_a_step(lines: &str) -> (super::Game, crate::camera::Camera, Vec3) {
    let (mut game, mut player) = start(&scene(lines));
    run_with(&mut game, &mut player, 1, &Input::default());
    let target = game.cameras().unwrap().report(&game, &player).target;
    let view = game.view(&player);
    (game, view, target)
}

#[test]
fn an_orbit_turns_round_the_groups_centre_at_the_distance_that_frames_it() {
    let (_, view, target) = after_a_step("  mode orbit\n  collide 0\n  fov 60\n  group a, b\n  framing-size 0.5\n");
    assert!((target - Vec3::new(0.0, 0.5, 0.0)).length() < 1e-5, "{target:?}");
    let distance = (view.position - target).length();
    assert!((distance - wanted() / 30f32.to_radians().tan()).abs() < 1e-3, "{distance}");
    assert!((view.fov_y - 60f32.to_radians()).abs() < 1e-6, "dolly leaves the fov");
    // Weights pull the centre to the heavy member.
    let (_, _, heavy) = after_a_step("  mode orbit\n  collide 0\n  group a, b\n  group-weights 3 1 1 1\n");
    assert!((heavy.x + 2.5).abs() < 1e-5, "{heavy:?}");
}

#[test]
fn a_fixed_camera_zooms_or_dollies_to_frame_its_group() {
    let fixed = "  mode fixed\n  at 0 5 20\n  look 0 0 0\n  fov 60\n  group a, b\n  framing-size 0.5\n";
    let (_, view, _) = after_a_step(&format!("{fixed}  framing-adjust fov\n"));
    let away = (Vec3::new(0.0, 5.0, 20.0) - Vec3::new(0.0, 0.5, 0.0)).length();
    assert_eq!(view.position, Vec3::new(0.0, 5.0, 20.0), "fov stays put");
    assert!((view.fov_y - 2.0 * (wanted() / away).atan()).abs() < 1e-5, "{}", view.fov_y);
    // dolly-fov: in to the range's end along its line, the fov making up the rest.
    let (_, view, _) =
        after_a_step(&format!("{fixed}  framing-adjust dolly-fov\n  dolly-range 1 10\n  fov-range 10 120\n"));
    assert!(((view.position - Vec3::new(0.0, 0.5, 0.0)).length() - 10.0).abs() < 1e-4, "{:?}", view.position);
    assert!((view.fov_y - 2.0 * (wanted() / 10.0).atan()).abs() < 1e-5);
    // About 99 degrees wanted: the default range stops it at 90.
    let (_, view, _) = after_a_step(&format!("{fixed}  framing-adjust dolly-fov\n  dolly-range 1 10\n"));
    assert!((view.fov_y - 90f32.to_radians()).abs() < 1e-5, "{}", view.fov_y.to_degrees());
    // The group goes from a command, and the camera looks where its file says again.
    let (mut game, mut player) = start(&scene(fixed));
    game.run(&Command::parse_line("set camera c group none").unwrap()).unwrap();
    run_with(&mut game, &mut player, 1, &Input::default());
    assert_eq!(
        (game.view(&player).position, game.view(&player).fov_y),
        (Vec3::new(0.0, 5.0, 20.0), 60f32.to_radians())
    );
}

#[test]
fn check_names_group_members_that_are_not_objects() {
    let (_, problems) = crate::scene_file::parse(&scene("  mode orbit\n  group a, nope\n"));
    assert!(problems.iter().any(|p| p.error && p.what.contains("'nope'")), "{problems:?}");
    let (_, problems) = crate::scene_file::parse(&scene("  mode orbit\n  group a, b\n  group-weights 2 1 1 1\n"));
    assert!(problems.is_empty(), "{problems:?}");
}
