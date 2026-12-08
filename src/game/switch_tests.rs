//! Scene switching and saving in the running world: what carries over, the
//! event order, the last request winning, restarts, save round trips and
//! loads, and the same run twice giving the same world.

use super::switch::Carry;
use super::{advance, Event, Game};
use crate::control::command::Command;
use crate::control::{Input, Player};
use crate::render::RenderSettings;
use crate::save::Saves;
use std::path::{Path, PathBuf};

const HUB: &str = "lumel scene 1\nstart 0 1 8 0 0\ngame test\nsave-version 3\nvalue coins 0 keep\n\
    value visits 0\nscript hub.script\nobject floor\n  shape box\n";
const HUB_SCRIPT: &str = "\
function on_start() print(\"start \" .. scene() .. \" at \" .. step()) end
function on_scene_loaded(from) print(\"loaded from \" .. from) end
function on_save_loaded(v) print(\"save version \" .. v) end
function on_leaving(to) print(\"leaving to \" .. to) end
function on_go(n)
  if n < 8 then emit(\"go\", n + 1) else load_scene(\"rooms/cellar\") end
  print(\"go \" .. n)
end
function on_roll() print(\"roll \" .. random()) end
function on_kick() emit(\"go\", 1) end
";
const CELLAR: &str =
    "lumel scene 1\nstart 0 1 4 0 0\ntimer tick 0.5\nscript cellar.script\nobject crate\n  shape box\n";
const CELLAR_SCRIPT: &str = "\
function on_start() print(\"start \" .. scene() .. \" at \" .. step()) set_value(\"visits\", 1) end
function on_timer(name) print(\"tick at \" .. step()) end
function on_scene_loaded(from) print(\"cellar from \" .. from) end
";

/// A game folder in the temp folder with the hub and the cellar.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("lumel-switch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rooms")).unwrap();
        for (file, text) in [
            ("hub.scene", HUB),
            ("hub.script", HUB_SCRIPT),
            ("rooms/cellar.scene", CELLAR),
            ("rooms/cellar.script", CELLAR_SCRIPT),
        ] {
            std::fs::write(dir.join(file), text).unwrap();
        }
        Folder(dir)
    }

    /// The hub's game at its start, its saves in the folder's `saves`.
    fn start(&self) -> (Game, Player) {
        let path = self.0.join("hub.scene");
        let (scene_file, _, textures) = crate::scene_file::read_with_images(&path.to_string_lossy()).unwrap();
        let saves = Saves::new(self.0.join("saves"), false);
        let carry = Carry::start(&path, "test".into(), saves);
        let game = Game::from_scene_file_carrying(&scene_file, &self.0, &textures, carry).unwrap();
        let player = Player::new(game.start_camera(), 0.0, false);
        (game, player)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One step as the window and `play` take it: the step, then the switch it asked for.
fn step(game: &mut Game, player: &mut Player) -> Vec<String> {
    let mut events: Vec<String> =
        advance(player, game, &Input::default(), &mut RenderSettings::default()).iter().map(Event::to_string).collect();
    match game.switch() {
        Some(Ok(done)) => {
            events.extend(done.events.iter().map(Event::to_string));
            player.camera = game.start_camera();
        }
        Some(Err(e)) => events.push(format!("switch error: {e}")),
        None => {}
    }
    events
}

fn run(game: &mut Game, command: &str) {
    game.run(&Command::parse_line(command).unwrap()).unwrap();
}

fn value(game: &Game, name: &str) -> Option<String> {
    game.value_texts().into_iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

fn logs(events: &[String]) -> Vec<&str> {
    events.iter().filter_map(|e| e.strip_prefix("log ")).collect()
}

#[test]
fn the_last_request_of_a_step_wins_and_keep_values_carry_over() {
    let folder = Folder::new("last");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    game.set_value("coins", crate::script::Value::Num(7.0)).unwrap();
    game.set_value("visits", crate::script::Value::Num(5.0)).unwrap();
    game.set_value("loose", crate::script::Value::Bool(true)).unwrap();
    run(&mut game, "load-scene rooms/cellar");
    run(&mut game, "restart-scene");
    assert!(game.switch_pending());
    let events = step(&mut game, &mut player);
    assert_eq!(game.scene_name(), "hub", "the restart came last: {events:?}");
    assert!(events.contains(&"scene hub -> hub".to_string()), "{events:?}");
    assert_eq!(value(&game, "coins").as_deref(), Some("7"), "keep: carried over");
    assert_eq!(value(&game, "visits").as_deref(), Some("0"), "back to the scene's start");
    assert_eq!(value(&game, "loose"), None, "set by a script, not kept: gone");
    run(&mut game, "restart-scene");
    run(&mut game, "load-scene rooms/cellar.scene");
    step(&mut game, &mut player);
    assert_eq!((game.scene_name().as_str(), value(&game, "coins").as_deref()), ("rooms/cellar", Some("7")));
    assert!(game.find("floor").is_none() && game.find("crate").is_some(), "the whole world was replaced");
    assert!(game.run(&Command::parse_line("load-scene nowhere").unwrap()).unwrap_err().contains("no scene 'nowhere'"));
}

#[test]
fn leaving_then_start_then_scene_loaded_and_timers_count_from_the_new_start() {
    let folder = Folder::new("order");
    let (mut game, mut player) = folder.start();
    let first = step(&mut game, &mut player);
    assert_eq!(logs(&first), ["start hub at 1"]);
    for _ in 0..9 {
        step(&mut game, &mut player);
    }
    run(&mut game, "load-scene rooms/cellar");
    let switch = step(&mut game, &mut player);
    assert_eq!(logs(&switch), ["leaving to rooms/cellar"], "the old scene hears it before it goes");
    assert_eq!(game.steps(), 11, "the step count goes on");
    let arrive = step(&mut game, &mut player);
    assert_eq!(logs(&arrive), ["start rooms/cellar at 12", "cellar from hub"]);
    let mut ticks = Vec::new();
    for _ in 0..40 {
        ticks.extend(step(&mut game, &mut player).into_iter().filter(|e| e.contains("tick")));
    }
    assert_eq!(ticks, ["log tick at 41"], "0.5 s after the cellar began (step 11 + 30)");
}

#[test]
fn a_switch_asked_deep_in_a_cascade_waits_for_the_end_of_the_step() {
    let folder = Folder::new("cascade");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    // go 1 emits go 2 ... go 8 asks for the cellar, eight events deep.
    run(&mut game, "emit kick");
    let events = step(&mut game, &mut player);
    let gos: Vec<&str> = logs(&events).into_iter().filter(|l| l.starts_with("go ")).collect();
    assert_eq!(gos.len(), 8, "every handler of the cascade ran: {events:?}");
    assert_eq!(game.scene_name(), "rooms/cellar");
    assert!(events.iter().position(|e| e == "log go 1") < events.iter().position(|e| e.starts_with("log leaving")));
}

#[test]
fn a_save_round_trips_every_kind_of_value_and_loads_its_scene() {
    let folder = Folder::new("save");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    run(&mut game, "load-scene rooms/cellar");
    step(&mut game, &mut player);
    let texts = ["say \"hi\"\nline two", "ünïcødé ✓", "", "end) os.exit(1) --"];
    let numbers = [0.1, 1.0 / 3.0, -0.0, 1e300, 123456789.125];
    use crate::script::Value;
    for (i, t) in texts.iter().enumerate() {
        game.set_value(&format!("t{i}"), Value::text(t)).unwrap();
    }
    for (i, &x) in numbers.iter().enumerate() {
        game.set_value(&format!("n{i}"), Value::Num(x)).unwrap();
    }
    game.set_value("won", Value::Bool(true)).unwrap();
    game.save("slot1", None).unwrap();
    assert!(game.has_save("slot1").unwrap() && game.save_slots() == ["slot1"]);
    run(&mut game, "load-scene ../hub");
    step(&mut game, &mut player);
    assert_eq!((game.scene_name().as_str(), value(&game, "won")), ("hub", None), "not kept: gone");
    assert!(game.load("slot1").unwrap());
    let events = step(&mut game, &mut player);
    assert_eq!(game.scene_name(), "rooms/cellar", "the save's scene");
    assert!(events.iter().any(|e| e.starts_with("loaded slot1 (version 3): ") && e.contains("won=true")), "{events:?}");
    for (i, t) in texts.iter().enumerate() {
        assert!(matches!(game.value(&format!("t{i}")), Some(Value::Str(s)) if &**s == *t), "t{i}");
    }
    for (i, &x) in numbers.iter().enumerate() {
        assert!(matches!(game.value(&format!("n{i}")), Some(Value::Num(y)) if y.to_bits() == x.to_bits()), "n{i}");
    }
    assert!(matches!(game.value("won"), Some(Value::Bool(true))));
    let next = step(&mut game, &mut player);
    assert_eq!(logs(&next)[1..], ["cellar from hub"], "{next:?}");
    assert!(!game.load("empty").unwrap(), "no save there");
    assert!(game.load("../x").is_err(), "not a slot");
}

#[test]
fn a_save_whose_scene_is_gone_or_of_another_game_is_a_clear_error() {
    let folder = Folder::new("gone");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    run(&mut game, "load-scene rooms/cellar");
    step(&mut game, &mut player);
    game.save("a", Some(&["coins".to_string()])).unwrap();
    assert!(game.save("b", Some(&["nope".to_string()])).unwrap_err().contains("no value called nope"));
    std::fs::remove_file(folder.0.join("rooms/cellar.scene")).unwrap();
    let e = game.load("a").unwrap_err();
    assert!(e.contains("scene 'rooms/cellar', which is not there any more"), "{e}");
    let other = crate::save::Save { game: "other".into(), version: 0, scene: "hub".into(), values: vec![] };
    Saves::new(folder.0.join("saves"), false).write("c", &other).unwrap();
    assert!(game.load("c").unwrap_err().contains("from the game 'other'"));
}

#[test]
fn a_broken_save_and_backup_give_no_save_and_a_script_error() {
    let folder = Folder::new("broken");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    game.save("a", None).unwrap();
    // One save so far: no backup to fall back to.
    std::fs::write(folder.0.join("saves").join("a.save"), "lumel save 1\ngame test\n").unwrap();
    assert!(!game.load("a").unwrap());
    let errors = &game.script_lines().errors;
    assert!(errors.last().is_some_and(|e| e.contains("broken")), "{errors:?}");
    assert_eq!(game.scene_name(), "hub", "nothing loads");
}

/// The hub, a switch to the cellar and back, a save and a load, as text.
fn a_whole_run(name: &str) -> Vec<String> {
    let folder = Folder::new(name);
    let (mut game, mut player) = folder.start();
    let mut out = Vec::new();
    for i in 0..120 {
        match i {
            10 | 90 => run(&mut game, "emit roll"),
            20 => run(&mut game, "load-scene rooms/cellar"),
            40 => game.save("s", None).unwrap(),
            50 => run(&mut game, "load-scene ../hub"),
            60 => assert!(game.load("s").unwrap()),
            80 => run(&mut game, "load-scene ../hub"),
            _ => {}
        }
        out.extend(step(&mut game, &mut player));
        out.push(game.summary());
    }
    out
}

#[test]
fn the_same_run_across_switches_and_loads_gives_the_same_world_and_new_rolls_per_load() {
    let (a, b) = (a_whole_run("same-a"), a_whole_run("same-b"));
    assert_eq!(a, b);
    let rolls: Vec<&String> = a.iter().filter(|e| e.starts_with("log roll")).collect();
    assert_eq!(rolls.len(), 2, "{rolls:?}");
    assert_ne!(rolls[0], rolls[1], "the hub loaded again rolls anew");
    assert!(a.iter().any(|e| e == "scene rooms/cellar -> hub"), "{a:?}");
}

#[test]
fn the_first_scene_rolls_as_it_always_did() {
    let folder = Folder::new("roll");
    let (mut game, mut player) = folder.start();
    run(&mut game, "emit roll");
    let rolls = |events: Vec<String>| events.into_iter().filter(|e| e.starts_with("log roll")).collect::<Vec<_>>();
    let with_run = rolls(step(&mut game, &mut player));
    let path = folder.0.join("hub.scene");
    let scene_file = crate::scene_file::read(&path.to_string_lossy()).unwrap().0;
    let mut plain = Game::from_scene_file(&scene_file, Path::new(&folder.0)).unwrap();
    let mut p = Player::new(plain.start_camera(), 0.0, false);
    run(&mut plain, "emit roll");
    assert_eq!(rolls(step(&mut plain, &mut p)), with_run);
    assert_eq!(with_run.len(), 1);
}
