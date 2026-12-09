//! Tests for how cameras move: per-axis smoothing, rotation lag, lag-max
//! and lead in the running world, and scripts reading and setting every
//! camera property (`get_camera`, `set_camera`).

use super::*;
use crate::control::command::{CameraValue, Command, RigValue, Value};
use crate::control::{Input, Player};
use crate::render::RenderSettings;

pub(super) fn start(text: &str) -> (Game, Player) {
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

pub(super) fn run_with(game: &mut Game, player: &mut Player, steps: usize, input: &Input) {
    let mut settings = RenderSettings::default();
    for _ in 0..steps {
        advance(player, game, input, &mut settings);
    }
}

/// A floor, the camera `c` from `camera`, and a cart that slides 12 m along x in 2 s.
pub(super) fn scene_text(camera: &str) -> String {
    format!(
        "lumel scene 1\nstart 0 1.6 0 0 0\n\ncamera c\n{camera}\nobject floor\n  shape box\n  at 0 -0.5 0\n  \
         size 80 1 80\n\nobject cart\n  shape box\n  at 0 0.5 -5\n  mover 12 0.5 -5 2\n"
    )
}

fn pivot(camera: &str, steps: usize) -> Vec3 {
    let (mut game, mut player) = start(&scene_text(camera));
    run_with(&mut game, &mut player, steps, &Input::default());
    game.cameras().unwrap().report(&game, &player).target
}

#[test]
fn lead_stops_the_trail_behind_a_moving_target_and_lag_max_caps_it() {
    let base = "  mode orbit\n  target cart\n  collide 0\n  smooth 0.4\n";
    // Half way across: the cart is at x 6, moving 6 m/s.
    let trailing = pivot(base, 60).x;
    let leading = pivot(&format!("{base}  smooth-lead 1\n"), 60).x;
    let capped = pivot(&format!("{base}  lag-max 0.5\n"), 60).x;
    let exact = pivot("  mode orbit\n  target cart\n  collide 0\n", 60).x;
    assert!(exact - trailing > 2.0, "a 0.4 s half-life trails: {exact} vs {trailing}");
    assert!((exact - leading).abs() < 0.15, "lead 1 keeps up: {exact} vs {leading}");
    assert!((exact - capped - 0.5).abs() < 0.01, "lag-max 0.5: {exact} vs {capped}");
}

#[test]
fn smooth_per_axis_lags_only_the_axis_it_slows() {
    // The cart moves along x; facing -z, x is the view's right. A slow up axis changes nothing.
    let base = "  mode orbit\n  target cart\n  collide 0\n";
    let exact = pivot(base, 30);
    assert_eq!(pivot(&format!("{base}  smooth 0 2 0\n"), 30), exact, "up is slow, the cart doesn't rise");
    assert!(pivot(&format!("{base}  smooth 0.5 0 0\n"), 30).x < exact.x - 1.0, "right is slow");
    let one = pivot(&format!("{base}  smooth 0.3\n"), 30);
    assert_eq!(pivot(&format!("{base}  smooth 0.3 0.3 0.3\n"), 30), one, "one number is all three");
}

#[test]
fn smooth_turn_trails_the_players_turn_and_catches_up() {
    let (mut game, mut player) = start(&scene_text("  mode orbit\n  collide 0\n  smooth-turn 0.2\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    // A quick 90 degree turn in one step (90 000 thousandths of a degree).
    let mut turn = Input::default();
    turn.turn = [90_000, 0];
    run_with(&mut game, &mut player, 1, &turn);
    let yaw = |game: &Game| game.cameras().unwrap().now.yaw;
    let wanted = player.camera.yaw;
    assert!(yaw(&game) < wanted * 0.2, "it trails at first: {} of {wanted}", yaw(&game));
    assert!(!game.cameras().unwrap().turns_with_mouse(), "frames blend the trailing view, not the mouse");
    run_with(&mut game, &mut player, 12, &Input::default());
    assert!((yaw(&game) - wanted * 0.5).abs() < wanted * 0.15, "about half way after one half-life");
    run_with(&mut game, &mut player, 120, &Input::default());
    assert!((yaw(&game) - wanted).abs() < 1e-3, "caught up");
    let (plain, mut p2) = start(&scene_text("  mode orbit\n  collide 0\n"));
    let mut plain = plain;
    run_with(&mut plain, &mut p2, 1, &turn);
    assert!(plain.cameras().unwrap().turns_with_mouse() && plain.cameras().unwrap().now.yaw == p2.camera.yaw);
}

#[test]
fn every_camera_property_reads_and_sets_through_set_camera_and_get_camera() {
    let (mut game, mut player) = start(&scene_text("  mode orbit\n  collide 0\n"));
    run_with(&mut game, &mut player, 1, &Input::default());
    for p in CameraValue::ALL.into_iter().filter(|p| p.count() > 0) {
        let now = game.cameras().unwrap().value("c", p).unwrap();
        let line = format!("set camera c {} {}", p.name(), p.text(&now));
        game.run(&Command::parse_line(&line).unwrap()).unwrap_or_else(|e| panic!("{line}: {e}"));
        assert_eq!(game.cameras().unwrap().value("c", p), Some(now), "{line} changes nothing");
    }
    assert_eq!(
        game.cameras().unwrap().value("c", CameraValue::Rig(RigValue::SmoothTurn)),
        Some(Value::numbers(&[0.0])),
        "off by default"
    );
}

#[test]
fn a_script_reads_sets_and_eases_camera_properties() {
    let dir = std::env::temp_dir().join("lumel-camera-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_start()\n  print(get_camera(\"c\", \"fov\"), get_camera(\"c\", \"smooth_turn\"))\n  \
                  set_camera(\"c\", \"smooth_turn\", 0.25)\n  set_camera(\"c\", \"smooth\", 0.2)\n  \
                  set_camera(\"c\", \"fov\", 40, 1, \"linear\")\n  set_camera(\"c\", \"offset\", vec(1, 2, 0), 1)\n  \
                  print(get_camera(\"c\", \"smooth-turn\"), get_camera(\"c\", \"smooth\").y)\nend\n";
    std::fs::write(dir.join("cam.script"), script).unwrap();
    let text = "lumel scene 1\nscript cam.script\ncamera c\n  mode orbit\n  offset 0 1.6 0\n";
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    run_with(&mut game, &mut player, 31, &Input::default());
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    assert_eq!(game.script_lines().log, ["60 0", "0.25 0.2"]);
    let get = |game: &Game, p| game.cameras().unwrap().value("c", p).unwrap();
    // Half way through a linear blend from 60 to 40 is exactly 50; the smooth (default) one is at its middle too.
    assert_eq!(get(&game, CameraValue::Fov), Value::numbers(&[50.0]));
    let Value::Numbers(offset) = get(&game, CameraValue::Offset) else { panic!() };
    assert!((offset[0] - 0.5).abs() < 1e-5 && (offset[1] - 1.8).abs() < 1e-5, "{offset:?}");
    let schema = &crate::game::schema::SCHEMA;
    for (source, wanted) in [
        ("set_camera(\"c\", \"smooth_trun\", 1)", "did you mean smooth_turn"),
        ("set_camera(\"c\", \"fov\", vec(1, 2, 3))", "fov takes a number"),
        ("set_camera(\"c\", \"turn_with\", true, 2)", "can't blend"),
        ("set_camera(\"c\", \"fov\", 40, 1, \"bouncy\")", "no ease called bouncy"),
        ("local x = get_camera(\"c\", \"zoom\")", "cameras have no property zoom"),
    ] {
        let problems = crate::script::check(&format!("function f()\n{source}\nend\n"), schema);
        assert!(problems.iter().any(|p| p.error && p.what.contains(wanted)), "{source}: {problems:?}");
    }
    let good =
        "function f()\nset_camera(\"c\", \"smooth\", 0.3, 2, \"smooth\")\nlocal v = get_camera(\"c\", \"offset\")\n\
                print(v.x)\nend\n";
    let fine = crate::script::check(good, schema);
    assert!(fine.iter().all(|p| !p.error), "{fine:?}");
    // At run time the range is the camera line's.
    let mut host = super::script_host::World { game: &mut game, me: None, other: None };
    use crate::script::Host;
    let err = host.set_camera("c", "fov", &crate::script::Value::Num(500.0), 0.0, "smooth").unwrap_err();
    assert!(err.contains("out of range"), "{err}");
    let err = host.get_camera("nope", "fov").unwrap_err();
    assert!(err.contains("no camera called 'nope'"), "{err}");
}
