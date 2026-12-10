//! Saving and loading in the running world: every kind of value round
//! trips, a load brings its scene, clear errors for a missing scene, another
//! game's save, a save naming a scene outside the game's folder and a broken
//! save, and a recording's fresh start seeing no saves (the game folder and
//! helpers are `switch_tests.rs`'s).

use super::switch_tests::{logs, run, step, value, Folder};
use super::Game;
use crate::save::Saves;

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
fn a_save_cant_name_a_scene_outside_the_games_folder() {
    let folder = Folder::new("outside");
    let name = format!("lumel-outside-{}", std::process::id());
    let outside = folder.0.parent().unwrap().join(format!("{name}.scene"));
    std::fs::write(&outside, "lumel scene 1\n").unwrap();
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    let saves = Saves::new(folder.0.join("saves"), false);
    let absolute = outside.with_extension("").to_string_lossy().into_owned();
    for (slot, scene) in [("up", format!("../{name}")), ("deep", format!("rooms/../../{name}")), ("abs", absolute)] {
        let save = crate::save::Save { game: "test".into(), version: 3, scene: scene.clone(), values: vec![] };
        saves.write(slot, &save).unwrap();
        saves.flush(); // another folder object: its thread must have written it
        let e = game.load(slot).unwrap_err();
        assert!(e.contains("inside the game's folder"), "{scene}: {e}");
        assert!(!game.switch_pending());
    }
    std::fs::remove_file(outside).unwrap();
}

#[test]
fn a_broken_save_and_backup_give_no_save_and_a_script_error() {
    let folder = Folder::new("broken");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    game.save("a", None).unwrap();
    game.flush_saves(); // on the disk before it is broken
    assert!(folder.0.join("saves").join("a.save").exists(), "flushed: the file is there");
    // One save so far: no backup to fall back to.
    std::fs::write(folder.0.join("saves").join("a.save"), "lumel save 1\ngame test\n").unwrap();
    assert!(!game.load("a").unwrap());
    let errors = &game.script_lines().errors;
    assert!(errors.last().is_some_and(|e| e.contains("broken")), "{errors:?}");
    assert_eq!(game.scene_name(), "hub", "nothing loads");
}

#[test]
fn a_save_failed_on_the_disk_is_a_script_error_a_fixed_number_of_steps_later() {
    let folder = Folder::new("told");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    game.save("a", None).unwrap();
    let steps = crate::save::TOLD_AFTER as usize;
    let told: Vec<String> = (0..steps).flat_map(|_| step(&mut game, &mut player)).collect();
    assert!(told.iter().all(|e| !e.contains("failed")), "{told:?}");
    assert!(game.script_lines().errors.is_empty());
    assert!(game.load("a").unwrap(), "read back while or after the disk takes it");
    step(&mut game, &mut player);

    // The save folder can't be made: the step that tells it says why.
    std::fs::remove_dir_all(folder.0.join("saves")).unwrap();
    std::fs::write(folder.0.join("saves"), "a file where the folder goes").unwrap();
    game.save("b", None).unwrap();
    let told: Vec<String> = (0..steps).flat_map(|_| step(&mut game, &mut player)).collect();
    assert!(told.iter().any(|e| e == "save b failed"), "{told:?}");
    let errors = &game.script_lines().errors;
    assert!(errors.last().is_some_and(|e| e.contains("can't make the folder for save 'b'")), "{errors:?}");
}

#[test]
fn a_fresh_start_for_a_recording_sees_no_saves_as_play_does() {
    let folder = Folder::new("fresh");
    let (mut game, mut player) = folder.start();
    step(&mut game, &mut player);
    game.save("slot1", None).unwrap();
    let path = folder.0.join("hub.scene");
    let (scene_file, _, textures) = crate::scene_file::read_with_images(&path.to_string_lossy()).unwrap();
    let mut fresh = Game::from_scene_file_carrying(&scene_file, &folder.0, &textures, game.carry_fresh()).unwrap();
    assert!(!fresh.has_save("slot1").unwrap(), "play replays from no saves, so a recording starts from none");
    assert_ne!(fresh.save_folder(), folder.0.join("saves"));
    assert!(game.has_save("slot1").unwrap(), "the player's saves are untouched");
}
