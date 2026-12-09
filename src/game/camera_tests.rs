//! Tests for the cameras of a running scene: placing, pulling in, switching,
//! blending, the body, and the same views for the same inputs.

use super::*;
use crate::control::command::{CameraValue, Command, RigValue, Value};
use crate::control::{Input, Key, Player};
use crate::render::RenderSettings;
use crate::scene_file::CameraMode;

/// A floor, a wall 3 m behind the start (the start faces -z), a glass wall
/// (layer glass, which the follow camera doesn't collide with) to the left,
/// a mat that switches to the room camera.
const SCENE: &str = "\
lumel scene 1
start 0 1.601 0 0 0
player walk
blend 0.5
blend * cut 0

camera follow
  mode orbit
  distance 4
  pitch 0 -30 30
  priority 5
  collides-with default

camera room
  mode fixed
  at 6 4 6
  look 0 1 0

camera cut
  mode top-down
  distance 10

camera eyes
  mode first-person

object floor
  shape box
  at 0 -0.5 0
  size 40 1 40

object wall
  shape box
  at 0 1.5 3
  size 6 3 0.2

object glass
  shape box
  at -3 1.5 -6
  size 0.2 3 12
  layer glass

object mat
  shape box
  at 0 0.01 -6
  size 2 0.02 2
  solid off
  trigger camera room
";

fn start(text: &str) -> (Game, Player) {
    let scene_file = crate::scene_file::parse(text).0;
    let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

fn run(game: &mut Game, player: &mut Player, input: Input, steps: usize) {
    let mut settings = RenderSettings::default();
    for _ in 0..steps {
        advance(player, game, &input, &mut settings);
    }
}

/// Looking up by `milli` thousandths of a degree in one step.
fn up(milli: i32) -> Input {
    let mut input = Input::default();
    input.turn = [0, milli];
    input
}

fn report(game: &Game, player: &Player) -> Report {
    game.camera_report(player).expect("the scene has cameras")
}

#[test]
fn without_camera_lines_the_view_is_the_players_own_camera() {
    let text = "lumel scene 1\nstart 0 1.6 5 0 0\nobject box\n  shape box\n";
    let (mut game, mut player) = start(text);
    run(&mut game, &mut player, Input::default().hold(Key::W), 30);
    assert!(game.cameras().is_none() && game.camera_report(&player).is_none());
    assert_eq!(game.view(&player), player.camera);
    assert_eq!(game.scene().objects.len(), 1, "no body drawn");
    assert_eq!(player.pitch_limits, [-1.5, 1.5]);
}

#[test]
fn the_highest_priority_orbit_sits_behind_the_player_pulled_in_by_the_wall() {
    let (mut game, mut player) = start(SCENE);
    run(&mut game, &mut player, Input::default(), 1);
    let r = report(&game, &player);
    assert_eq!((r.name.as_str(), r.mode), ("follow", CameraMode::Orbit));
    // The wall's near face is at z = 2.9; the 0.2 m ball stops 0.201 m before it.
    assert!((r.position.z - (2.9 - 0.2 - 0.001)).abs() < 1e-3, "{r:?}");
    assert!((r.wanted - 4.0).abs() < 1e-5 && r.distance < 2.8, "{r:?}");
    assert!(r.target_visible && !r.body_hidden && r.blend == 1.0, "{r:?}");
    assert_eq!(game.scene().objects.last().unwrap().name[..], *"player", "the body is drawn last");
}

#[test]
fn a_pull_in_snaps_in_holds_then_eases_out_over_its_time() {
    let (mut game, mut player) = start(SCENE);
    run(&mut game, &mut player, Input::default(), 1);
    let pulled = report(&game, &player).distance;
    // Walk away from the wall (5 m/s): the camera may go out again, but holds first.
    let mut out = Vec::new();
    for _ in 0..40 {
        run(&mut game, &mut player, Input::default().hold(Key::W), 1);
        out.push(report(&game, &player).distance);
    }
    // Held 0.2 s: 12 steps, counted from the pull-in at the first step.
    assert!(out[..11].iter().all(|d| (d - pulled).abs() < 1e-5), "{pulled} then {out:?}");
    let grew: Vec<f32> = out.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 1e-4).collect();
    // Out at 4 m per 0.5 s: 0.1333 m a step, never faster.
    assert!(!grew.is_empty() && grew.iter().all(|d| *d <= 4.0 / 30.0 + 1e-4), "{grew:?}");
    assert!((out.last().unwrap() - 4.0).abs() < 1e-4, "all the way out: {out:?}");
}

#[test]
fn a_camera_looks_through_layers_its_collides_with_leaves_out() {
    // Turned to look along +x: the glass at x = -3 is behind the player.
    let turned = SCENE.replace("start 0 1.601 0 0 0", "start 0 1.601 -6 90 0");
    let (mut game, mut player) = start(&turned);
    run(&mut game, &mut player, Input::default(), 1);
    let r = report(&game, &player);
    assert!((r.distance - 4.0).abs() < 1e-4 && r.target_visible, "{r:?}");
    // The same glass pulls in a camera that collides with every layer: by default, or set.
    let (mut game, mut player) = start(&turned.replace("  collides-with default\n", ""));
    run(&mut game, &mut player, Input::default(), 1);
    assert!(report(&game, &player).distance < 3.0, "the default is all");
    let (mut game, mut player) = start(&turned);
    run(&mut game, &mut player, Input::default(), 1);
    let set = |game: &mut Game, line: &str| game.run(&Command::parse_line(line).unwrap()).unwrap();
    set(&mut game, "set camera follow collides-with glass default");
    run(&mut game, &mut player, Input::default(), 1);
    assert!(report(&game, &player).distance < 3.0, "set at run time");
    let mask = game.cameras().unwrap().value("follow", CameraValue::Rig(RigValue::CollidesWith));
    assert_eq!(mask, Some(Value::Name("glass default".into())));
    // `none`: nothing pulls it in; it eases back out after its hold.
    set(&mut game, "set camera follow collides-with none");
    run(&mut game, &mut player, Input::default(), 60);
    assert!((report(&game, &player).distance - 4.0).abs() < 1e-4);
}

#[test]
fn a_trigger_switches_cameras_with_a_blend_and_the_orbit_limits_pitch() {
    let (mut game, mut player) = start(SCENE);
    run(&mut game, &mut player, up(50_000), 1);
    assert!((player.camera.pitch.to_degrees() - 30.0).abs() < 1e-3, "orbit limit 30 degrees");
    // Walk onto the mat at z = -6.
    let mut steps = 0;
    while report(&game, &player).name != "room" {
        run(&mut game, &mut player, Input::default().hold(Key::W), 1);
        steps += 1;
        assert!(steps < 200, "never reached the mat");
    }
    let r = report(&game, &player);
    assert!(r.blend > 0.0 && r.blend < 0.1, "the first step of a 0.5 s blend: {r:?}");
    run(&mut game, &mut player, Input::default(), 30);
    let r = report(&game, &player);
    assert_eq!((r.mode, r.blend), (CameraMode::Fixed, 1.0));
    assert!((r.position - Vec3::new(6.0, 4.0, 6.0)).length() < 1e-4, "{r:?}");
    assert_eq!(player.pitch_limits, [-1.5, 1.5], "a fixed camera leaves the first-person limits");
}

#[test]
fn a_zero_blend_cuts_and_top_down_holds_its_pitch() {
    let (mut game, mut player) = start(SCENE);
    run(&mut game, &mut player, Input::default(), 1);
    game.use_camera("cut").unwrap();
    run(&mut game, &mut player, up(20_000), 1);
    let cams = game.cameras().unwrap();
    assert_eq!(cams.before, cams.now, "a cut: no in-between frames");
    let r = report(&game, &player);
    assert!((r.position.y - (1.601 - 1.6 + 1.6 + 10.0 * 60f32.to_radians().sin())).abs() < 1e-3, "{r:?}");
    assert!((player.camera.pitch.to_degrees() - 20.0).abs() < 1e-3, "the player's pitch is left alone");
    run(&mut game, &mut player, up(20_000), 1);
    let now = game.cameras().unwrap().now;
    assert!((now.pitch.to_degrees() + 60.0).abs() < 1e-3, "the player can't turn it: {now:?}");
    assert!(game.use_camera("nowhere").is_err());
}

#[test]
fn first_person_hides_the_body() {
    let (mut game, mut player) = start(
        &SCENE
            .replace("priority 5", "priority 0")
            .replace("camera eyes\n  mode first-person\n", "camera eyes\n  mode first-person\n  priority 9\n"),
    );
    let count = game.scene().objects.len();
    run(&mut game, &mut player, Input::default(), 1);
    let r = report(&game, &player);
    assert!(r.body_hidden && r.distance == 0.0 && r.position == player.camera.position, "{r:?}");
    assert_eq!(game.scene().objects.len(), count, "hidden: not drawn");
}

#[test]
fn the_same_inputs_give_the_same_views_bit_for_bit() {
    let views = || {
        let (mut game, mut player) = start(SCENE);
        let mut settings = RenderSettings::default();
        let mut out = Vec::new();
        for i in 0..600 {
            let mut input = Input::default().hold(if i % 200 < 120 { Key::W } else { Key::D });
            input.turn = [((i / 30) % 3) * 700 - 700, ((i / 50) % 3) * 300 - 300];
            advance(&mut player, &mut game, &input, &mut settings);
            let c = game.cameras().unwrap();
            out.push((c.now.camera().position, c.now.yaw.to_bits(), c.now.distance.to_bits()));
        }
        out
    };
    assert_eq!(views(), views());
}

#[test]
fn a_kill_cuts_back_with_the_player() {
    let text = SCENE.replace("  trigger camera room\n", "  kill\n");
    let (mut game, mut player) = start(&text);
    let mut settings = RenderSettings::default();
    for _ in 0..120 {
        let events = advance(&mut player, &mut game, &Input::default().hold(Key::W), &mut settings);
        let c = game.cameras().unwrap();
        if events.iter().any(Event::sends_back) {
            assert_eq!(c.before, c.now, "sent back: a cut, not a swing across the world");
            return;
        }
        assert_ne!(c.before, c.now, "walking moves the view every step");
    }
    panic!("never reached the lava mat");
}

#[test]
fn a_kill_that_also_switches_cameras_cuts() {
    let text = SCENE.replace("  trigger camera room\n", "  kill\n  trigger camera room\n");
    let text = text.replace("pitch 0 -30 30", "pitch -10 -30 30");
    let (mut game, mut player) = start(&text);
    let mut settings = RenderSettings::default();
    for _ in 0..120 {
        let mut input = Input::default().hold(Key::W);
        input.turn = [0, 300];
        let events = advance(&mut player, &mut game, &input, &mut settings);
        if events.iter().any(Event::sends_back) {
            let c = game.cameras().unwrap();
            assert_eq!(c.live().name, "room", "the switch still happens");
            assert_eq!(c.before, c.now, "sent back: a cut");
            advance(&mut player, &mut game, &Input::default(), &mut settings);
            let c = game.cameras().unwrap();
            assert_eq!(c.before, c.now, "the fixed camera stays still, no swing from where the player died");
            return;
        }
    }
    panic!("never reached the lava mat");
}

#[test]
fn going_back_to_the_start_starts_the_live_cameras_pitch_again() {
    let text = SCENE.replace("  trigger camera room\n", "  kill\n").replace("pitch 0 -30 30", "pitch -10 -30 30");
    let (mut game, mut player) = start(&text);
    let mut settings = RenderSettings::default();
    for _ in 0..120 {
        let mut input = Input::default().hold(Key::W);
        input.turn = [0, 300];
        if advance(&mut player, &mut game, &input, &mut settings).iter().any(Event::sends_back) {
            assert!((player.camera.pitch + 10f32.to_radians()).abs() < 1e-5, "{}", player.camera.pitch);
            return;
        }
        assert!((player.camera.pitch + 10f32.to_radians()).abs() > 1e-3, "the turns moved the pitch");
    }
    panic!("never reached the lava mat");
}

#[test]
fn the_view_before_the_first_step_is_the_first_live_camera() {
    let (game, player) = start(SCENE);
    let view = game.view(&player);
    let (mut game, mut player) = start(SCENE);
    game.start(&mut player);
    assert_eq!(view, game.cameras().unwrap().now.camera());
    assert!(view.position.z > player.camera.position.z, "behind the player");
}
