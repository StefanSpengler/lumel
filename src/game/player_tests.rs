//! The player as the scene sets it: `player-*` lines and `set scene` change
//! the very next step, a new eye height keeps the feet, and `set player`
//! moves, launches and turns it and moves its checkpoint.

use super::*;
use crate::control::command::Command;
use crate::control::{Input, Key, Player};
use crate::render::RenderSettings;

/// A walk scene on a 40 m floor whose top is at 0, starting at the origin.
fn world(lines: &str) -> (Game, Player) {
    let text = format!(
        "lumel scene 1\nstart 0 1.601 0 0 0\nplayer walk\n{lines}\nobject floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n"
    );
    let (scene_file, problems) = crate::scene_file::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_scene_file(&scene_file, Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

fn step(game: &mut Game, player: &mut Player, input: Input) -> Vec<Event> {
    advance(player, game, &input, &mut RenderSettings::default())
}

fn run(game: &mut Game, line: &str) {
    game.run(&Command::parse_line(line).unwrap()).unwrap();
}

/// The highest the eyes get in a second of holding jump.
fn jump_top(game: &mut Game, player: &mut Player) -> f32 {
    let mut top = f32::MIN;
    for _ in 0..60 {
        step(game, player, Input::default().hold(Key::Space));
        top = top.max(player.camera.position.y);
    }
    top
}

#[test]
fn jump_height_lines_and_set_scene_change_the_jump() {
    let (mut game, mut player) = world("");
    let rise = jump_top(&mut game, &mut player) - 1.601;
    assert!((rise - 1.5).abs() < 0.01, "the default jump: {rise}");
    let (mut game, mut player) = world("player-jump-height 3");
    let rise = jump_top(&mut game, &mut player) - 1.601;
    assert!((rise - 3.0).abs() < 0.01, "a 3 m jump from the line: {rise}");
    let (mut game, mut player) = world("");
    run(&mut game, "set scene player-jump-height 0.5");
    let rise = jump_top(&mut game, &mut player) - 1.601;
    assert!((rise - 0.5).abs() < 0.01, "set scene counts from the next step: {rise}");
}

#[test]
fn walk_speed_and_fly_speed_set_how_far_a_second_goes() {
    // (it starts in the air for a step, so both rates)
    let (mut game, mut player) = world("player-walk-speed 10\nplayer-ground-accel 1000\nplayer-air-accel 1000");
    for _ in 0..60 {
        step(&mut game, &mut player, Input::default().hold(Key::W));
    }
    assert!(player.camera.position.z < -9.8 && player.camera.position.z > -10.01, "{:?}", player.camera.position);
    let (mut game, mut player) = world("player-fly-speed 2");
    player.set_mode(crate::control::Mode::Fly);
    for _ in 0..60 {
        step(&mut game, &mut player, Input::default().hold(Key::W));
    }
    assert!((player.camera.position.z + 2.0).abs() < 1e-4, "{:?}", player.camera.position);
}

#[test]
fn a_new_eye_height_keeps_the_feet_and_sizes_the_body() {
    let (mut game, mut player) = world("");
    step(&mut game, &mut player, Input::default());
    let feet = player.body().bounds().min.y;
    run(&mut game, "set scene player-eye-height 0.8");
    run(&mut game, "set scene player-height 1");
    step(&mut game, &mut player, Input::default());
    assert!((player.camera.position.y - (feet + 0.8)).abs() < 1e-3, "{:?}", player.camera.position);
    assert!((player.body().bounds().max.y - (feet + 1.0)).abs() < 1e-3, "a 1 m body");
}

#[test]
fn the_eyes_start_at_the_start_line_whatever_the_scenes_eye_height() {
    // As a respawn puts them: the start line is where the eyes are, not the feet plus 1.6 m.
    let (mut game, mut player) = world("player-eye-height 1");
    step(&mut game, &mut player, Input::default());
    assert!(player.camera.position.y > 1.55, "not shifted down by 0.6 m: {:?}", player.camera.position);
    for _ in 0..60 {
        step(&mut game, &mut player, Input::default());
    }
    assert!((player.camera.position.y - 1.0).abs() < 0.01, "standing on the floor: {:?}", player.camera.position);
}

#[test]
fn moves_follow_their_buttons_and_an_options_screen_can_remap_them() {
    use crate::control::bind::Button;
    let bits = |names: &[&str]| names.iter().fold(0u64, |m, n| m | Button::from_name(n).unwrap().bit());
    let (mut game, _) = world("bind e move jump\nbind w emit forward-pressed");
    assert_eq!(game.held_moves(bits(&["a", "shift", "left"])), [Key::A, Key::Shift, Key::Left], "the defaults");
    assert_eq!(game.held_moves(bits(&["w", "e"])), [Key::Space], "W is bound, so it walks no more; E jumps");
    assert_eq!(game.held_moves(bits(&["space"])), [Key::Space], "Space still jumps: nothing binds it");
    // Remapping jump to F: no button jumps, then F does.
    run(&mut game, "unbind move jump");
    assert!(game.held_moves(bits(&["space", "e"])).is_empty(), "neither the default nor the old binding");
    run(&mut game, "bind f move jump");
    let lines = game.binds.list.len();
    run(&mut game, "bind f move jump");
    assert_eq!(game.binds.list.len(), lines, "the same line twice binds once");
    assert_eq!(game.held_moves(bits(&["f"])), [Key::Space]);
    run(&mut game, "unbind w");
    assert_eq!(game.held_moves(bits(&["w"])), [Key::W], "unbound, W walks again");
    run(&mut game, "unbind space");
    assert_eq!(game.held_moves(bits(&["space", "f"])), [Key::Space], "Space's none line went: it jumps again");
}

#[test]
fn only_keys_picked_while_it_ran_carry_to_the_next_scene_unless_it_binds_that_move() {
    use crate::control::bind::Button;
    let bits = |names: &[&str]| names.iter().fold(0u64, |m, n| m | Button::from_name(n).unwrap().bit());
    let next = |lines: &str, from: &Game| {
        let text = format!("lumel scene 1\nstart 0 1.601 0 0 0\nplayer walk\n{lines}\n");
        let (scene_file, _) = crate::scene_file::parse(&text);
        let textures = SceneFileTextures::default();
        Game::from_scene_file_carrying(&scene_file, Path::new("."), &textures, from.carry_for_reload()).unwrap()
    };
    // Space and W have other jobs here, so they neither jump nor walk; the player moved run to E.
    let (mut game, _) = world("bind space emit boost\nbind w emit forward-pressed");
    run(&mut game, "set scene key-run e");
    let carried = next("", &game);
    assert_eq!(carried.held_moves(bits(&["space", "w", "e"])), [Key::W, Key::Space, Key::Shift], "only E moved");
    // A scene that binds run itself keeps its own key.
    let own = next("bind r move run", &game);
    assert_eq!(own.held_moves(bits(&["e", "r"])), [Key::Shift]);
    assert_eq!(own.move_button(Key::Shift), "r");
}

#[test]
fn scripts_read_moves_not_keys_and_how_long_the_player_rested() {
    let dir = std::env::temp_dir().join("lumel-player-tests-action");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_step()\n\
        print(str(action(\"jump\")) .. \" \" .. str(action(\"forward\")) .. \" \" .. str(round(idle_time() * 60)))\n\
        end\n";
    std::fs::write(dir.join("a.script"), script).unwrap();
    let text = "lumel scene 1\nstart 0 1.601 0 0 0\nplayer walk\nscript a.script\nbind e move jump\n";
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    let log = |game: &mut Game, player: &mut Player, input: Input| {
        let events = step(game, player, input);
        events.iter().map(|e| e.to_string()).find(|e| e.starts_with("log ")).unwrap_or_default()
    };
    // The window turns E (bound to jump) into the jump move: the script hears jump, not E.
    let e = crate::control::bind::Button::from_name("e").unwrap().bit();
    let jump = game.held_moves(e);
    let input = jump.iter().fold(Input::default(), |i, k| i.hold(*k));
    assert_eq!(log(&mut game, &mut player, input), "log true false 0");
    assert_eq!(log(&mut game, &mut player, Input::default()), "log false false 1");
    assert_eq!(log(&mut game, &mut player, Input::default().hold(Key::W)), "log false true 0");
    std::fs::write(dir.join("b.script"), "function on_step()\n  print(action(\"fly\"))\nend\n").unwrap();
    let (other, _) = crate::scene_file::parse(&text.replace("a.script", "b.script"));
    let mut bad = Game::from_scene_file(&other, &dir).unwrap();
    let events = step(&mut bad, &mut player, Input::default());
    assert!(events.iter().any(|e| e.to_string().contains("no move called fly")), "{events:?}");
}

#[test]
fn scripts_read_and_set_the_player_the_window_and_the_keys_and_hear_respawns() {
    let dir = std::env::temp_dir().join("lumel-player-tests-script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = "function on_start()\n\
        print(get_scene(\"player_jump_height\"), get_scene(\"key_jump\"), get_scene(\"fullscreen\"))\n\
        set_scene(\"player_jump_height\", 3)\n\
        set_scene(\"player_walk_speed\", 7, 0.5, \"in-out\")\n\
        set_scene(\"key_jump\", \"e\")\n\
        set_scene(\"fullscreen\", true)\n\
        set_scene(\"window_size\", [800, 600])\n\
        set_scene(\"antialias\", false)\n\
        print(get_scene(\"key_jump\"), get_scene(\"fullscreen\"), get_scene(\"window_size\")[1])\n\
        run(\"set player start 0 1.601 3 0 0\")\n\
        end\n\
        function on_respawned(why) print(\"respawned \" .. why) end\n";
    std::fs::write(dir.join("player.script"), script).unwrap();
    let text = "lumel scene 1\nstart 0 1.601 0 0 0\nplayer walk\nplayer-fall-limit -5\nscript player.script\n\
                object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n";
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    let mut settings = RenderSettings::default();
    let mut log = Vec::new();
    let mut steps = |game: &mut Game, player: &mut Player, n: usize| {
        for _ in 0..n {
            let events = advance(player, game, &Input::default(), &mut settings);
            log.extend(events.iter().map(|e| e.to_string()).filter(|e| e.starts_with("log ")));
        }
        settings.antialias
    };
    let antialias = steps(&mut game, &mut player, 2);
    use crate::control::command::{SceneValue, Value};
    assert_eq!(game.scene_property(SceneValue::PlayerJumpHeight), Value::numbers(&[3.0]));
    assert_eq!(game.scene_property(SceneValue::Fullscreen), Value::Switch(true));
    assert_eq!(game.scene_property(SceneValue::KeyJump), Value::Name("e".into()));
    let e = crate::control::bind::Button::from_name("e").unwrap().bit();
    assert_eq!(game.held_moves(e), [Key::Space], "the script remapped jump to E");
    assert!(!antialias, "the renderer took antialias off from the next step");
    run(&mut game, "set player at 30 1.601 0");
    steps(&mut game, &mut player, 120);
    assert!((player.camera.position.z - 3.0).abs() < 1e-3, "back at the script's checkpoint: {:?}", player.camera);
    assert_eq!(log, ["log 1.5 space false", "log e true 800", "log respawned fell"]);
}

#[test]
fn set_player_teleports_launches_turns_and_moves_the_checkpoint() {
    let (mut game, mut player) = world("player-fall-limit -5");
    step(&mut game, &mut player, Input::default());
    run(&mut game, "set player at 5 1.601 5");
    step(&mut game, &mut player, Input::default());
    assert!(game.player_sent(), "a teleport, not motion");
    assert!((player.camera.position - Vec3::new(5.0, 1.601, 5.0)).length() < 1e-3, "{:?}", player.camera.position);
    step(&mut game, &mut player, Input::default());
    assert!(!game.player_sent());
    run(&mut game, "set player start here");
    run(&mut game, "set player turn 90 0");
    run(&mut game, "add player velocity 0 10 0");
    step(&mut game, &mut player, Input::default());
    assert!((player.camera.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(player.camera.position.y > 1.7 && !player.walker.on_ground, "launched: {:?}", player.camera.position);
    // Off the floor's edge: it falls past -5 m and comes back at the checkpoint.
    run(&mut game, "set player at 30 1.601 0");
    let mut fell = false;
    for _ in 0..120 {
        fell |= step(&mut game, &mut player, Input::default()).contains(&Event::Fell);
    }
    assert!(fell && (player.camera.position.x - 5.0).abs() < 1e-3, "{:?}", player.camera.position);
    run(&mut game, "set player mode fly");
    step(&mut game, &mut player, Input::default());
    assert_eq!(player.mode, crate::control::Mode::Fly);
}
