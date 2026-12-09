//! Channels: one per key whatever moves it, `finished` for every kind
//! (object blends and tracks, scene blends and tracks), and that starting,
//! finishing and cancelling many leaves nothing behind.

use super::*;
use crate::control::command::{Command, SceneValue};
use crate::control::{Input, Player};
use crate::render::RenderSettings;

fn world(lines: &str) -> Game {
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, Path::new(".")).unwrap()
}

fn steps(game: &mut Game, player: &mut Player, n: usize) -> Vec<String> {
    let mut events = Vec::new();
    for _ in 0..n {
        advance(player, game, &Input::default(), &mut RenderSettings::default());
        events.extend(game.event_lines().iter().cloned());
    }
    events
}

fn player() -> Player {
    Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false)
}

#[test]
fn a_scene_track_and_a_scene_blend_both_send_scene_finished() {
    let mut game = world(
        "on scene_finished emit done\ntrack dusk\n  scene\n  playing\n  key 0 sky-color 1 1 1\n  key 0.5 sky-color 0 0 0\n\
         object a\n  shape box\n",
    );
    let mut p = player();
    let events = steps(&mut game, &mut p, 40);
    assert!(events.iter().any(|e| e == "scene_finished sky-color"), "{events:?}");
    assert!(events.iter().any(|e| e == "event done"), "a rule hears it: {events:?}");
    game.run(&Command::parse_line("set scene sun-brightness 0.5 0.25").unwrap()).unwrap();
    let events = steps(&mut game, &mut p, 20);
    assert!(events.iter().any(|e| e == "scene_finished sun-brightness"), "{events:?}");
    assert!(game.channels().is_empty(), "every channel ended");
}

#[test]
fn one_channel_per_key_and_a_track_takes_its_properties_back() {
    let mut game = world("track up\n  moves a\n  key 0 at 0 0 0\n  key 2 at 0 4 0\nobject a\n  shape box\n");
    let mut p = player();
    game.run(&Command::parse_line("set object a at 5 0 0 3").unwrap()).unwrap();
    game.run(&Command::parse_line("set object a at 6 0 0 3").unwrap()).unwrap();
    assert_eq!(game.channels().len(), 1, "the newer set took the key over");
    game.run(&Command::parse_line("play-track up").unwrap()).unwrap();
    steps(&mut game, &mut p, 1);
    assert_eq!(game.channels().len(), 1, "the track took it back");
    assert!(matches!(game.channels()[0].source, Source::Track { .. }));
}

#[test]
fn a_destroyed_objects_channels_go_with_it_and_the_newest_command_wins() {
    let mut game = world(
        "timer kill 0.5\non timer kill destroy lift\ntrack up\n  moves b\n  key 0 at 0 0 0\n  key 2 at 0 4 0\n\
         object lift\n  shape box\n  on start set object self at 0 5 0 2\nobject b\n  shape box\n",
    );
    let mut p = player();
    for _ in 0..40 {
        steps(&mut game, &mut p, 1);
        assert_eq!(game.broken(), None, "step {}", game.steps());
    }
    assert!(game.channels().is_empty(), "the lift's blend went with it");
    // play-track then set in one go: the set came last, so it owns at.
    let b = game.find("b").unwrap();
    game.run(&Command::parse_line("play-track up").unwrap()).unwrap();
    game.set_property(b, ObjectValue::At, Value::numbers(&[0.0, 9.0, 0.0]), 0.5, Ease::Linear).unwrap();
    steps(&mut game, &mut p, 40);
    assert_eq!(game.property(b, ObjectValue::At).unwrap(), Value::numbers(&[0.0, 9.0, 0.0]));
}

#[test]
fn ten_thousand_channels_start_finish_and_cancel_and_leave_nothing() {
    let mut game = world("object a\n  shape box\nobject b\n  shape box\n");
    let mut p = player();
    let (a, b) = (game.find("a").unwrap(), game.find("b").unwrap());
    steps(&mut game, &mut p, 1);
    let mut most = 0;
    for round in 0..10_000u32 {
        let x = (round % 7) as f32;
        // Started, then most cancelled by a newer one or a set now, some run out.
        game.set_property(a, ObjectValue::At, Value::numbers(&[x, 0.0, 0.0]), 0.05, Ease::Out).unwrap();
        game.set_property(b, ObjectValue::Color, Value::numbers(&[0.5, 0.5, 0.5]), 0.1, Ease::In).unwrap();
        game.set_scene(SceneValue::FogDensity, Value::numbers(&[x / 10.0]), 0.02, Ease::Linear).unwrap();
        if round % 3 == 0 {
            game.set_property(a, ObjectValue::At, Value::numbers(&[1.0, 0.0, 0.0]), 0.0, Ease::Linear).unwrap();
        }
        if round % 5 == 0 {
            steps(&mut game, &mut p, 8);
        }
        most = most.max(game.channels().len());
    }
    assert!(most <= 3, "one per key at most: {most}");
    steps(&mut game, &mut p, 10);
    assert!(game.channels().is_empty(), "{:?}", game.channels());
    assert!(game.rules.channels.capacity() <= 8, "the list never grew past its keys");
    // A destroyed object's channel goes with it.
    game.set_property(b, ObjectValue::At, Value::numbers(&[0.0, 9.0, 0.0]), 5.0, Ease::Linear).unwrap();
    game.destroy(b);
    steps(&mut game, &mut p, 2);
    assert!(game.channels().is_empty());
}
