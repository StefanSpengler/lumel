//! Tests for what a camera frames and how it looks: screen composition
//! (screen point, dead and soft zones, look-offset).

use super::camera_motion_tests::{run_with, scene_text, start};
use super::*;
use crate::control::Input;

/// Where `point` shows on `camera`'s picture, in picture heights from the centre (+x right, +y up).
fn place(camera: &crate::camera::Camera, point: Vec3) -> [f32; 2] {
    let d = point - camera.position;
    let depth = d.dot(camera.forward());
    let scale = 2.0 * (camera.fov_y * 0.5).tan() * depth;
    [d.dot(camera.right()) / scale, d.dot(camera.up()) / scale]
}

/// The camera's view and the cart's centre after `steps`.
fn look(camera: &str, steps: usize) -> (crate::camera::Camera, Vec3) {
    let (mut game, mut player) = start(&scene_text(camera));
    run_with(&mut game, &mut player, steps, &Input::default());
    let centre = target::box_of(&game, "cart", &mut None, player.time()).unwrap().center();
    (game.view(&player), centre)
}

const WATCH: &str = "  mode fixed\n  at 0 5 10\n  look-at cart\n";

#[test]
fn the_screen_point_puts_the_look_point_there() {
    let (centred, cart) = look(WATCH, 20);
    let at = place(&centred, cart);
    assert!(at[0].abs() < 1e-3 && at[1].abs() < 1e-3, "no composition: the centre {at:?}");
    let (placed, cart) = look(&format!("{WATCH}  screen 0.25 -0.1\n"), 20);
    let at = place(&placed, cart);
    assert!((at[0] - 0.25).abs() < 1e-3 && (at[1] + 0.1).abs() < 1e-3, "{at:?}");
    assert_eq!(placed.position, centred.position, "only the view turns");
}

#[test]
fn a_dead_zone_holds_the_view_and_the_soft_zone_is_never_left() {
    let zoned = format!("{WATCH}  dead-zone 0.6 0.6\n  soft-zone 0.8 0.8\n");
    let (first, _) = look(&zoned, 1);
    let (moved, cart) = look(&zoned, 10);
    let still = (moved.yaw - first.yaw).abs() < 1e-5 && (moved.pitch - first.pitch).abs() < 1e-5;
    assert!(still, "the cart is still in the dead zone: {first:?} {moved:?}");
    assert!(place(&moved, cart)[0] > 0.02, "it moved on the picture instead");
    // At full speed the cart leaves the dead zone: the view keeps it at the zone's edge (no smooth-turn).
    let (later, cart) = look(&zoned, 90);
    let at = place(&later, cart);
    assert!(later.yaw > first.yaw + 0.1, "the view turned after it: {} -> {}", first.yaw, later.yaw);
    assert!((at[0] - 0.3).abs() < 1e-3, "on the dead zone's edge: {at:?}");
    // With smooth-turn it trails into the soft zone, never past it.
    let (soft, cart) = look(&format!("{zoned}  smooth-turn 1\n"), 90);
    let at = place(&soft, cart);
    assert!(at[0] > 0.31 && at[0] <= 0.4 + 0.01, "between the zones: {at:?}");
}

#[test]
fn look_offset_frames_a_point_beside_the_look_point() {
    let plain = "  mode orbit\n  collide 0\n  pitch 0 -30 30\n";
    let (level, _) = look(plain, 2);
    let (up, _) = look(&format!("{plain}  look-offset 0 1 0\n"), 2);
    assert!(up.pitch > level.pitch + 0.1, "looks above the pivot: {} vs {}", up.pitch, level.pitch);
    assert_eq!(up.position, level.position);
    assert!(!compose::composes(&crate::scene_file::Tuning::default()), "the defaults compose nothing");
}
