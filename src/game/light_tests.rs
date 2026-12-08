//! Objects that give light in the running world: scene lines, the drawn
//! scene's lights, attach and animate, set from a command and a script,
//! copies, taking a light away, and same input, same lights.

use super::props::{ObjectValue, Value};
use super::*;
use crate::control::{Input, Player};
use crate::render::RenderSettings;
use crate::scene::LightKind;

fn world_in(test: &str, lines: &str, scripts: &[(&str, &str)]) -> Game {
    let dir = std::env::temp_dir().join(format!("lumel-light-tests-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in scripts {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

fn steps(game: &mut Game, n: usize) {
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    for _ in 0..n {
        advance(&mut player, game, &Input::default(), &mut RenderSettings::default());
    }
}

const LAMP: &str = "object lamp\n  at 2 3 0\n  light point\n  light-color 1 0.8 0.6\n  brightness 40\n  range 8\n\
                    object torch\n  shape box\n  at 0 4 0\n  turn 0 90 0\n  light spot\n  aim 0 0 -1\n  cone 25 35\n";

#[test]
fn light_lines_put_lights_in_the_drawn_scene() {
    let game = world_in("lines", LAMP, &[]);
    let lights = &game.scene().lights;
    assert_eq!(lights.len(), 2);
    let (lamp, torch) = (&lights[0], &lights[1]);
    assert_eq!((&*lamp.name, lamp.kind, lamp.on, lamp.at), ("lamp", LightKind::Point, None, Vec3::new(2.0, 3.0, 0.0)));
    assert_eq!((lamp.color, lamp.brightness, lamp.range), (Vec3::new(1.0, 0.8, 0.6), 40.0, 8.0));
    // The torch has a shape: it rides its drawn object, its aim in the object's own turn.
    assert_eq!(
        (torch.kind, torch.on, torch.aim, torch.cone),
        (LightKind::Spot, Some(0), Vec3::new(0.0, 0.0, -1.0), [25.0, 35.0])
    );
    let placed = crate::render::lights::placed(game.scene(), 0.0);
    assert!((placed[1].dir - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-5, "turned 90 about y: {:?}", placed[1].dir);
    assert_eq!(game.property(game.find("lamp").unwrap(), ObjectValue::Light).unwrap(), Value::Name("point".into()));
    let none = game.property(game.find("torch").unwrap(), ObjectValue::Brightness).unwrap();
    assert_eq!(none, Value::numbers(&[10.0]), "the default brightness");
}

#[test]
fn commands_switch_animate_and_take_away_a_light() {
    let mut game = world_in("commands", LAMP, &[]);
    let lamp = game.find("lamp").unwrap();
    game.set_property(lamp, ObjectValue::Shine, Value::Switch(false), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.scene().lights.len(), 1, "switched off: not drawn");
    game.set_property(lamp, ObjectValue::Shine, Value::Switch(true), 0.0, Ease::Linear).unwrap();
    game.set_property(lamp, ObjectValue::Brightness, Value::numbers(&[0.0]), 1.0, Ease::Linear).unwrap();
    steps(&mut game, 30);
    let b = game.scene().lights[0].brightness;
    assert!((b - 20.0).abs() < 1e-3, "halfway through a one-second fade: {b}");
    steps(&mut game, 30);
    assert_eq!(game.scene().lights[0].brightness, 0.0);
    // Any object can be given a light, and lose it.
    let torch = game.find("torch").unwrap();
    game.set_property(torch, ObjectValue::Light, Value::Name("none".into()), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.scene().lights.len(), 1);
    let e = game.property(torch, ObjectValue::Range).unwrap_err();
    assert!(e.contains("gives no light") && e.contains("light point"), "{e}");
    game.set_property(torch, ObjectValue::Light, Value::Name("point".into()), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.scene().lights.len(), 2);
    let cmd = crate::control::command::Command::parse("set", &["object", "torch", "range", "3"]).unwrap();
    game.run(&cmd).unwrap();
    assert_eq!(game.scene().lights[1].range, 3.0);
}

#[test]
fn an_attached_light_rides_its_parent_and_copies_keep_their_light() {
    let lines = "object cart\n  shape box\n  at 0 0.5 0\n  mover 10 0.5 0 1\n\
                 object lamp\n  at 0 2 0\n  light spot\n  aim 1 0 0\n\
                 object bulb\n  at 0 1 5\n  light point\n  template\n";
    let mut game = world_in("attached", lines, &[]);
    let (cart, lamp) = (game.find("cart").unwrap(), game.find("lamp").unwrap());
    game.attach(lamp, cart).unwrap();
    let l = &game.scene().lights[0];
    assert_eq!((l.on, l.at), (Some(0), Vec3::new(0.0, 1.5, 0.0)), "rides the cart, 1.5 m above its centre");
    // The renderers place it with the cart at each frame's own time.
    let placed = crate::render::lights::placed(game.scene(), 0.5);
    assert!((placed[0].at - Vec3::new(5.0, 2.0, 0.0)).length() < 1e-4, "{:?}", placed[0].at);
    assert_eq!(game.scene().lights.len(), 1, "a template gives no light");
    let bulb = game.find("bulb").unwrap();
    let copy = game.spawn_copy(bulb, Some(Vec3::new(3.0, 1.0, 0.0)), None).unwrap();
    steps(&mut game, 1);
    let lights = &game.scene().lights;
    assert_eq!(lights.len(), 2);
    assert_eq!((&*lights[1].name, lights[1].at), ("bulb #1", Vec3::new(3.0, 1.0, 0.0)));
    game.destroy(copy);
    steps(&mut game, 1);
    assert_eq!(game.scene().lights.len(), 1, "gone with its object");
}

#[test]
fn a_script_sets_a_light_and_a_track_animates_one() {
    let lines = "script scene.script\n\
                 track sweep\n  moves torch\n  loop\n  playing\n  key 0 aim 0 -1 0\n  key 2 aim 1 -1 0\n\
                 object torch\n  at 0 4 0\n  light spot\n\
                 object lamp\n  at 0 1 0\n  light point\n";
    let script = "function on_step()\n  if step() == 3 then\n    local l = find(\"lamp\")\n    l.light_color = vec(1, 0, 0)\n    l.light = \"spot\"\n    l.brightness = l.brightness * 2\n  end\nend\n";
    let mut game = world_in("script", lines, &[("scene.script", script)]);
    steps(&mut game, 60);
    let (torch, lamp) = (&game.scene().lights[0], &game.scene().lights[1]);
    assert!((torch.aim - Vec3::new(0.5, -1.0, 0.0)).length() < 1e-4, "half way along the track: {:?}", torch.aim);
    assert_eq!((lamp.color, lamp.kind, lamp.brightness), (Vec3::new(1.0, 0.0, 0.0), LightKind::Spot, 20.0));
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
}

#[test]
fn the_same_run_gives_the_same_lights() {
    let lines = "timer flick 0.1 repeat\non timer flick add object lamp brightness 3\n\
                 object spinner\n  shape box\n  spin 0 1 0\n  light spot\n  aim 1 0 0\n\
                 object lamp\n  at 0 1 0\n  light point\n";
    let run = || {
        let mut game = world_in("same", lines, &[]);
        steps(&mut game, 50);
        format!("{:?}", game.scene().lights)
    };
    assert_eq!(run(), run());
}
