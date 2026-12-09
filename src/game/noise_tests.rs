//! Tests for noise blocks: smooth noise on top of any number property
//! (a camera's shake, a light's flicker), eased, decaying, falling off with
//! distance, from files, commands and scripts, the same on every run.

use super::camera_motion_tests::{run_with, scene_text, start};
use super::*;
use crate::control::command::{Command, ObjectValue, Value};
use crate::control::noise_command::NoiseValue;
use crate::control::Input;

/// A hit: noise on the camera's rotate, still until something sets its amount.
const HIT: &str = "noise hit\n  drives camera c rotate\n  amount 0\n  scale 2 2 5\n  frequency 12\n  decay 0.3\n";
const ORBIT: &str = "  mode orbit\n  collide 0\n";

/// The view after `steps`, running `commands` (step, line) on their way.
fn shaken(camera: &str, commands: &[(usize, &str)], steps: usize) -> crate::camera::Camera {
    let (mut game, mut player) = start(&scene_text(camera));
    for i in 0..steps {
        for (_, line) in commands.iter().filter(|(at, _)| *at == i) {
            game.run(&Command::parse_line(line).unwrap()).unwrap();
        }
        run_with(&mut game, &mut player, 1, &Input::default());
    }
    game.view(&player)
}

#[test]
fn camera_shake_is_noise_on_rotate_that_dies_down_to_the_calm_bits() {
    let still = format!("{ORBIT}{HIT}");
    let plain = shaken(ORBIT, &[], 20);
    let calm = shaken(&still, &[], 20);
    assert_eq!(calm, plain, "amount 0 changes no bit");
    let hit = shaken(&still, &[(10, "set noise hit amount 1")], 20);
    assert_eq!(hit.position, calm.position, "rotate turns the view only");
    assert!((hit.yaw - calm.yaw).abs() > 1e-4 || (hit.roll - calm.roll).abs() > 1e-4, "it shakes");
    assert!((hit.roll - calm.roll).abs() <= 5f32.to_radians() + 1e-5, "within its scale");
    assert_eq!(shaken(&still, &[(10, "set noise hit amount 1")], 20), hit, "the same twice: no clock, no random state");
    // A half-life of 0.3 s: below a thousandth (about 3 s) it is calm again, bit for bit.
    assert_eq!(shaken(&still, &[(10, "set noise hit amount 1")], 260), shaken(&still, &[], 260));
    let off = shaken(&still, &[(0, "set scene noise-scale 0"), (10, "set noise hit amount 1")], 20);
    assert_eq!(off, calm, "a player's noise-scale 0 turns every noise off");
    let moved = shaken(&format!("{ORBIT}{}", HIT.replace("rotate", "offset")), &[(10, "set noise hit amount 1")], 20);
    assert!((moved.position - calm.position).length() > 1e-3, "on offset it moves the camera instead");
    let hand = shaken(&format!("{ORBIT}{}", HIT.replace("amount 0", "amount 0.1")), &[], 20);
    assert!((hand.yaw - calm.yaw).abs() > 1e-5, "a standing amount is a handheld sway");
}

#[test]
fn an_add_from_an_object_falls_off_with_the_distance_of_what_the_noise_moves() {
    let (mut game, mut player) = start(&scene_text(&format!("  mode fixed\n  at 0 5 10\n  look 0 0 0\n{HIT}")));
    run_with(&mut game, &mut player, 1, &Input::default());
    let amount = |game: &Game| game.noise_value("hit", NoiseValue::Amount).unwrap()[0];
    // The cart is about 15.8 m from the camera.
    for (line, want) in [
        ("add noise hit amount 0.8 from cart 20 30", 0.8),
        ("add noise hit amount 0.8 from cart 1 10", 0.0),
        ("add noise hit amount 0.8 from cart 15.8 15.9", 0.8),
    ] {
        game.run(&Command::parse_line("set noise hit amount 0").unwrap()).unwrap();
        game.run(&Command::parse_line(line).unwrap()).unwrap();
        assert!((amount(&game) - want).abs() < 0.05, "{line}: {}", amount(&game));
    }
    game.run(&Command::parse_line("set noise hit amount 0").unwrap()).unwrap();
    game.run(&Command::parse_line("add noise hit amount 0.8 from cart 10 20").unwrap()).unwrap();
    assert!(amount(&game) > 0.1 && amount(&game) < 0.7, "between: {}", amount(&game));
    assert!(game.run(&Command::parse_line("add noise hit amount 1 from nothing 1 2").unwrap()).is_err());
    assert!(game.run(&Command::parse_line("set noise miss amount 1").unwrap()).is_err());
    // The same falloff works on any camera number: a zoom kick from the cart.
    game.run(&Command::parse_line("add camera c fov 10 from cart 20 30").unwrap()).unwrap();
    let fov = game.cameras().unwrap().value("c", crate::control::command::CameraValue::Fov);
    assert_eq!(fov, Some(Value::numbers(&[70.0])), "60 plus all of 10");
}

/// A lamp whose brightness flickers, and a sign that sways.
fn lamp_scene(extra: &str) -> String {
    format!(
        "lumel scene 1\nstart 0 1.6 6 0 0\nnoise flicker\n  drives object lamp brightness\n  scale 4\n  frequency 8\n\
         noise sway\n  drives object sign turn\n  scale 0 0 6\n  frequency 0.5\n  seed 2\n{extra}\nobject lamp\n  \
         at 0 2 0\n  light point\n  brightness 10\nobject sign\n  shape box\n  at 2 1 0\n"
    )
}

fn numbers(v: Value) -> [f32; 4] {
    match v {
        Value::Numbers(n) => n,
        other => panic!("{other:?}"),
    }
}

#[test]
fn noise_moves_any_object_number_on_top_of_its_own_value() {
    let (mut game, mut player) = start(&lamp_scene(""));
    let lamp = game.find("lamp").unwrap();
    let sign = game.find("sign").unwrap();
    let mut seen = Vec::new();
    for _ in 0..30 {
        run_with(&mut game, &mut player, 1, &Input::default());
        let b = numbers(game.property_now(lamp, ObjectValue::Brightness).unwrap())[0];
        assert!((6.0..=14.0).contains(&b), "within 10 +- 4: {b}");
        seen.push(b);
    }
    assert!(seen.windows(2).any(|w| w[0] != w[1]), "it flickers: {seen:?}");
    let turn = numbers(game.property_now(sign, ObjectValue::Turn).unwrap());
    assert!(turn[0] == 0.0 && turn[1] == 0.0 && turn[2] != 0.0 && turn[2].abs() <= 6.0, "sways on z only: {turn:?}");
    // A set between steps is the new base; the noise goes on top of it.
    game.run(&Command::parse_line("set object lamp brightness 100").unwrap()).unwrap();
    run_with(&mut game, &mut player, 2, &Input::default());
    let b = numbers(game.property_now(lamp, ObjectValue::Brightness).unwrap())[0];
    assert!((96.0..=104.0).contains(&b), "on top of 100: {b}");
    // Off, the plain value comes back exactly.
    game.run(&Command::parse_line("set noise flicker amount 0").unwrap()).unwrap();
    run_with(&mut game, &mut player, 2, &Input::default());
    assert_eq!(numbers(game.property_now(lamp, ObjectValue::Brightness).unwrap())[0], 100.0);
    // Scene properties take noise too.
    let (mut game, mut player) = start(&lamp_scene("noise wind\n  drives scene sun-angle\n  scale 3"));
    run_with(&mut game, &mut player, 10, &Input::default());
    let sun = numbers(game.scene_property(crate::control::command::SceneValue::SunAngle));
    let (mut plain, mut p2) = start(&lamp_scene(""));
    run_with(&mut plain, &mut p2, 10, &Input::default());
    let calm = numbers(plain.scene_property(crate::control::command::SceneValue::SunAngle));
    assert_ne!(sun, calm, "the sun moves");
    assert!(sun.iter().zip(calm).all(|(a, b)| (a - b).abs() <= 3.0 + 1e-4), "{sun:?} {calm:?}");
}

#[test]
fn two_noises_on_one_property_and_commands_between_steps_leave_its_own_value_alone() {
    // A second block on the sign's turn: both on, then both off, and it is exactly where it was.
    let both = "noise gust\n  drives object sign turn\n  scale 0 0 4\n  frequency 3\n  seed 5";
    let (mut game, mut player) = start(&lamp_scene(both));
    let sign = game.find("sign").unwrap();
    run_with(&mut game, &mut player, 300, &Input::default());
    assert_ne!(numbers(game.property_now(sign, ObjectValue::Turn).unwrap()), [0.0; 4], "it sways");
    for line in ["set noise sway amount 0", "set noise gust amount 0"] {
        game.run(&Command::parse_line(line).unwrap()).unwrap();
    }
    run_with(&mut game, &mut player, 2, &Input::default());
    assert_eq!(numbers(game.property_now(sign, ObjectValue::Turn).unwrap()), [0.0; 4]);
    // The same on a camera, with an add between steps (a bound wheel): it adds to the plain value.
    let two = format!(
        "{ORBIT}noise hit\n  drives camera c fov\n  scale 3\n  frequency 5\nnoise sway\n  drives camera c fov\n  \
         scale 2\n  frequency 2\n  seed 4\n"
    );
    let (mut game, mut player) = start(&scene_text(&two));
    run_with(&mut game, &mut player, 200, &Input::default());
    let shown = game.cameras().unwrap().value("c", crate::control::command::CameraValue::Fov);
    assert_ne!(shown, Some(Value::numbers(&[60.0])), "the fov wobbles");
    game.run(&Command::parse_line("add camera c fov -5").unwrap()).unwrap();
    run_with(&mut game, &mut player, 100, &Input::default());
    for line in ["set noise hit amount 0", "set noise sway amount 0"] {
        game.run(&Command::parse_line(line).unwrap()).unwrap();
    }
    run_with(&mut game, &mut player, 2, &Input::default());
    let fov = game.cameras().unwrap().value("c", crate::control::command::CameraValue::Fov);
    assert_eq!(fov, Some(Value::numbers(&[55.0])), "60 less 5, no noise kept");
}

#[test]
fn a_still_noise_block_leaves_a_falling_body_alone() {
    let fall = |noise: &str| {
        let text =
            format!("lumel scene 1\nstart 0 1.6 9 0 0\n{noise}\nobject crate\n  shape box\n  at 0 5 0\n  body\n");
        let (mut game, mut player) = start(&text);
        run_with(&mut game, &mut player, 30, &Input::default());
        let id = game.find("crate").unwrap();
        numbers(game.property_now(id, ObjectValue::At).unwrap())
    };
    let plain = fall("");
    assert!(plain[1] < 4.0, "it falls: {plain:?}");
    assert_eq!(fall("noise hit\n  drives object crate at\n  amount 0"), plain);
}

#[test]
fn set_noise_eases_and_a_script_reads_and_sets_it() {
    let (mut game, mut player) = start(&lamp_scene(""));
    game.run(&Command::parse_line("set noise flicker amount 0 1 linear").unwrap()).unwrap();
    run_with(&mut game, &mut player, 30, &Input::default());
    let half = game.noise_value("flicker", NoiseValue::Amount).unwrap()[0];
    assert!((half - 0.5).abs() < 0.02, "half way down: {half}");
    let dir = std::env::temp_dir().join("lumel-noise-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_start()\n  print(get_noise(\"flicker\", \"frequency\"), get_noise(\"sway\", \"scale\").z)\n  \
                  set_noise(\"flicker\", \"frequency\", 3)\n  set_noise(\"sway\", \"scale\", 2)\n  \
                  set_noise(\"flicker\", \"amount\", 0, 1, \"out\")\n  print(get_noise(\"flicker\", \"frequency\"))\nend\n";
    std::fs::write(dir.join("noise.script"), script).unwrap();
    let text = lamp_scene("script noise.script");
    let (scene_file, problems) = crate::scene_file::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    run_with(&mut game, &mut player, 2, &Input::default());
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    assert_eq!(game.script_lines().log, ["8 6", "3"]);
    assert_eq!(game.noise_value("sway", NoiseValue::Scale).unwrap(), [2.0, 2.0, 2.0, 0.0], "one number for all three");
    let schema = &crate::game::schema::SCHEMA;
    for (source, wanted) in [
        ("set_noise(\"n\", \"amout\", 1)", "did you mean amount"),
        ("set_noise(\"n\", \"amount\", 1, 1, \"bouncy\")", "no ease called bouncy"),
        ("local x = get_noise(\"n\", \"loudness\")", "noise blocks have no property loudness"),
    ] {
        let problems = crate::script::check(&format!("function f()\n{source}\nend\n"), schema);
        assert!(problems.iter().any(|p| p.error && p.what.contains(wanted)), "{source}: {problems:?}");
    }
    let mut host = super::script_host::World { game: &mut game, me: None, other: None };
    use crate::script::Host;
    let err = host.set_noise("flicker", "amount", &crate::script::Value::Num(500.0), 0.0, "linear").unwrap_err();
    assert!(err.contains("out of range"), "{err}");
    let err = host.get_noise("nope", "amount").unwrap_err();
    assert!(err.contains("no noise called 'nope'"), "{err}");
    // Listed as every table is (T_names): noise_names, camera_names (none in this scene).
    assert_eq!(
        (host.noise_names(), host.camera_names()),
        (vec!["flicker".into(), "sway".into()], Vec::<String>::new())
    );
}

#[test]
fn check_names_what_a_noise_block_or_command_gets_wrong() {
    let base = "lumel scene 1\ncamera c\n  mode orbit\n";
    for (text, wanted) in [
        ("noise n\n  scale 1\n", "has no drives line"),
        ("noise n\n  drives camera d rotate\n", "no such camera"),
        ("noise n\n  drives camera c rotat\n", "did you mean rotate"),
        ("noise n\n  drives object lamp brightnes\n", "did you mean brightness"),
        ("noise n\n  drives camera c projection\n", "isn't a number property"),
        ("noise n\n  drives scene sun-angle\nnoise N\n  drives scene sun-angle\n", "two noise blocks"),
        ("noise n\n  drives scene sun-angle\n  amount 500\n", "out of range"),
        ("noise n\n  drives scene sun-angle\nobject b\n  on touched set noise m amount 1\n", "did you mean n"),
    ] {
        let problems = crate::scene_file::parse(&format!("{base}{text}")).1;
        let all = format!("{problems:?}");
        assert!(problems.iter().any(|p| p.error) && all.contains(wanted), "{text}: {all}");
    }
}
