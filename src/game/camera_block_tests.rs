//! Tests for the camera building blocks: offset and rotate (roll too),
//! following any object and turning with it.

use super::*;
use crate::control::command::{CameraValue, Command, Value};
use crate::control::{Input, Player};
use crate::render::RenderSettings;

fn start(text: &str) -> (Game, Player) {
    let (level, problems) = crate::level::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_level(&level, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(level.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

fn run(game: &mut Game, player: &mut Player, steps: usize) {
    let mut settings = RenderSettings::default();
    for _ in 0..steps {
        advance(player, game, &Input::default(), &mut settings);
    }
}

fn level(camera: &str) -> String {
    format!(
        "lumel level 1\nstart 0 1.6 0 0 0\n\ncamera c\n{camera}\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n\n\
         object cart\n  shape box\n  at 0 0.5 -5\n  turn 0 -90 0\n  mover 4 0.5 -5 2\n"
    )
}

fn view(camera: &str, steps: usize) -> crate::camera::Camera {
    let (mut game, mut player) = start(&level(camera));
    run(&mut game, &mut player, steps);
    game.view(&player)
}

#[test]
fn an_offset_is_the_old_shoulder_and_height_exactly() {
    let old = view("  mode orbit\n  distance 4\n  shoulder 0.5\n  height 1.2\n  collide 0\n", 3);
    let new = view("  mode orbit\n  distance 4\n  offset 0.5 1.2 0\n  collide 0\n", 3);
    assert_eq!(old, new, "same bits");
    // Back moves it along the ground behind the yaw (facing -z: towards +z).
    let back = view("  mode orbit\n  distance 0\n  offset 0 1.6 2\n  collide 0\n", 1);
    assert!((back.position - Vec3::new(0.0, 1.6, 2.0)).length() < 1e-5, "{:?}", back.position);
}

#[test]
fn rotate_turns_the_view_and_rolls_it_without_moving_the_camera() {
    let plain = view("  mode orbit\n  distance 4\n  collide 0\n", 2);
    let turned = view("  mode orbit\n  distance 4\n  collide 0\n  rotate 10 -5 20\n", 2);
    assert_eq!(turned.position, plain.position);
    assert!((turned.yaw - plain.yaw - 10f32.to_radians()).abs() < 1e-6);
    assert!((turned.pitch - plain.pitch + 5f32.to_radians()).abs() < 1e-6);
    assert!((turned.roll - 20f32.to_radians()).abs() < 1e-6 && plain.roll == 0.0);
    let eyes = view("  mode first-person\n  rotate 0 0 -15\n", 1);
    assert!((eyes.roll + 15f32.to_radians()).abs() < 1e-6, "a lean in first person");
}

#[test]
fn a_fixed_camera_rides_on_a_moving_object_and_turns_with_it() {
    // The cart faces +x (turned 90 degrees) and slides 4 m along x over 2 s.
    let riding = "  mode fixed\n  target cart\n  offset 0 1 2\n  turn-with on\n";
    let at_start = view(riding, 1);
    let later = view(riding, 61);
    // Its feet are at y 0; 2 m back of a cart facing +x is -x (it has barely moved after one step).
    assert!((at_start.position - Vec3::new(-2.0, 1.0, -5.0)).length() < 0.05, "{:?}", at_start.position);
    assert!(later.position.x > at_start.position.x + 1.5, "it rode along: {:?}", later.position);
    assert!((at_start.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "looks where the cart faces: {}", at_start.yaw);
    let still = view("  mode fixed\n  target cart\n  offset 0 1 2\n", 1);
    assert!((still.position.z - -3.0).abs() < 1e-4 && still.yaw == 0.0, "turn-with off: the offset stays in the world");
}

fn fov(game: &Game) -> f32 {
    match game.cameras().unwrap().value("c", CameraValue::Fov).unwrap() {
        Value::Numbers(v) => v[0],
        other => panic!("{other:?}"),
    }
}

#[test]
fn set_blends_over_its_seconds_in_world_steps_and_add_adds() {
    let (mut game, mut player) = start(&level("  mode orbit\n  fov 60\n"));
    run(&mut game, &mut player, 1);
    game.run(&Command::parse_line("set camera c fov 40 0.5").unwrap()).unwrap();
    run(&mut game, &mut player, 15);
    assert!((fov(&game) - 50.0).abs() < 1e-3, "half way through 30 steps, eased: {}", fov(&game));
    run(&mut game, &mut player, 15);
    assert_eq!(fov(&game), 40.0, "exactly there at the end");
    assert!((game.view(&player).fov_y - 40f32.to_radians()).abs() < 1e-6, "and the view shows it");
    game.run(&Command::parse_line("add camera c fov -500").unwrap()).unwrap();
    assert_eq!(fov(&game), 1.0, "kept in range");
    let err = game.run(&Command::parse_line("set camera nowhere fov 40").unwrap()).unwrap_err();
    assert!(err.contains("no camera called 'nowhere'"), "{err}");
}

#[test]
fn a_track_plays_from_the_step_count_loops_and_stops() {
    let text = level("  mode orbit\n  fov 60\n")
        .replace("\nobject floor", "\ntrack zoom\n  camera c\n  key 0 fov 60\n  key 1 fov 30\n\nobject floor");
    let (mut game, mut player) = start(&text);
    run(&mut game, &mut player, 10);
    assert_eq!(fov(&game), 60.0, "not playing until asked");
    game.run(&Command::PlayTrack("zoom".into())).unwrap();
    run(&mut game, &mut player, 30);
    assert!((fov(&game) - 45.0).abs() < 1e-4, "half a second in: {}", fov(&game));
    run(&mut game, &mut player, 40);
    assert_eq!(fov(&game), 30.0, "once: it ends on its last key");
    assert!(game.cameras().unwrap().tracks_playing().is_empty());
    let looping = text.replace("  camera c\n  key", "  camera c\n  loop\n  playing\n  key");
    let (mut game, mut player) = start(&looping);
    run(&mut game, &mut player, 90);
    assert!((fov(&game) - 45.0).abs() < 1e-4, "1.5 s of a 1 s loop: {}", fov(&game));
    game.run(&Command::StopTrack("zoom".into())).unwrap();
    run(&mut game, &mut player, 7);
    assert!((fov(&game) - 45.0).abs() < 1e-4, "stopped where it was");
}

#[test]
fn a_touched_part_runs_its_commands_and_says_so() {
    let text = level("  mode orbit\n  fov 60\n")
        + "\nobject pad\n  shape box\n  at 0 1.6 -1\n  size 0.5\n  solid off\n  set camera c fov 30\n";
    let (mut game, mut player) = start(&text);
    let mut settings = RenderSettings::default();
    let mut ran = Vec::new();
    for _ in 0..30 {
        let forward = Input::default().hold(crate::control::Key::W);
        ran.extend(advance(&mut player, &mut game, &forward, &mut settings).into_iter().map(|e| e.to_string()));
    }
    assert_eq!(ran, ["pad ran set camera c fov 30"]);
    assert_eq!(fov(&game), 30.0);
}

#[test]
fn the_same_commands_give_the_same_views() {
    let views = || {
        let text = level("  mode orbit\n  fov 60\n  collide 0\n");
        let (mut game, mut player) = start(&text);
        let mut seen = Vec::new();
        for step in 0..60 {
            if step == 5 {
                game.run(&Command::parse_line("set camera c offset 1 2 3 0.3").unwrap()).unwrap();
                game.run(&Command::parse_line("set camera c rotate 0 0 15 0.2").unwrap()).unwrap();
            }
            run(&mut game, &mut player, 1);
            seen.push(game.view(&player));
        }
        seen
    };
    assert_eq!(views(), views());
}

#[test]
fn an_orbit_follows_any_object_and_turns_with_it() {
    let chase = view("  mode orbit\n  target cart\n  distance 3\n  offset 0 1 0\n  turn-with on\n  collide 0\n", 1);
    // Behind the cart (it faces +x), 1 m above its feet.
    assert!(chase.position.x < 0.0 && (chase.position.z - -5.0).abs() < 1e-3, "{:?}", chase.position);
    assert!((chase.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
}
