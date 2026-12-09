//! The script API for the game around the world in the real game: timers
//! and their command, tracks and `track_finished`, `scene_finished`, the
//! score and the UI's own values, kept values, keys (names worked out while
//! running, `released`, `watch`, bindings made while running), and what
//! scripts see of and ask of the stepper (`outside.rs`).

use super::outside::{Ask, Outside};
use super::*;
use crate::control::bind::{BindInput, Button};
use crate::control::command::Command;
use crate::control::{Input, Player};
use crate::render::RenderSettings;

fn world(test: &str, lines: &str, script: &str) -> Game {
    let dir = std::env::temp_dir().join(format!("lumel-script-api-tests-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.script"), script).unwrap();
    let text = format!("lumel scene 1\nstart 0 1 50 0 0\nscript s.script\n{lines}");
    let (scene_file, problems) = crate::scene_file::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

fn player() -> Player {
    Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false)
}

/// `n` steps with `input`; the printed lines and errors of them.
fn run(game: &mut Game, p: &mut Player, input: &Input, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..n {
        for e in advance(p, game, input, &mut RenderSettings::default()) {
            match e {
                Event::Log(line) => out.push(line),
                Event::ScriptError(e) | Event::Error(e) => out.push(format!("error: {e}")),
                _ => {}
            }
        }
    }
    out
}

#[test]
fn timers_start_stop_and_say_how_long_is_left_from_scripts_and_commands() {
    let s = "function on_start()\n  start_timer(\"once\", 0.05)\n  start_timer(\"every\", 0.05, true)\n\
             print(timer_left(\"once\"), timer_left(\"never\"))\nend\n\
             function on_timer(name)\n  print(name .. \" at \" .. str(step()))\n\
               if name == \"every\" and step() > 10 then stop_timer(\"every\") print(timer_left(\"every\")) end\nend\n";
    let mut game = world("timers", "", s);
    let mut p = player();
    let lines = run(&mut game, &mut p, &Input::default(), 20);
    assert_eq!(lines, ["0.05 nil", "once at 4", "every at 4", "every at 7", "every at 10", "every at 13", "nil"]);
    // The command does the same, and one so called (the scene's too) starts again.
    game.run(&Command::parse_line("start-timer once 0.1").unwrap()).unwrap();
    assert_eq!(game.timer_left("once"), Some(0.1));
    let lines = run(&mut game, &mut p, &Input::default(), 6);
    assert_eq!(lines, ["once at 26"]);
}

#[test]
fn stopped_and_fired_timers_free_their_place_for_new_names() {
    let mut game = world("timer-places", "", "");
    let start = |game: &mut Game, name: String| game.run(&Command::StartTimer { name, seconds: 1.0, repeat: false });
    for i in 0..crate::game::rules::MAX_TIMERS {
        start(&mut game, format!("t{i}")).unwrap();
    }
    let full = start(&mut game, "one more".into()).unwrap_err();
    assert!(full.contains("at most 1000 running timers"), "{full}");
    game.run(&Command::StopTimer("t7".into())).unwrap();
    start(&mut game, "one more".into()).unwrap();
    assert_eq!((game.timer_left("one more"), game.timer_left("t7")), (Some(1.0), None));
    assert!(game.timer_left("t8").is_some(), "running timers keep their place");
}

#[test]
fn tracks_play_stop_say_when_they_play_and_when_they_end() {
    let lines = "track up\n  moves lift\n  key 0 at 0 1 0\n  key 0.1 at 0 3 0\nobject lift\n  shape box\n";
    let s = "function on_start() play_track(\"up\") print(track_playing(\"up\")) end\n\
             function on_track_finished(track) print(\"done \" .. track .. \" \" .. str(track_playing(track))) end\n";
    let mut game = world("tracks", lines, s);
    let mut p = player();
    let out = run(&mut game, &mut p, &Input::default(), 10);
    assert_eq!(out, ["true", "done up false"]);
    let mut game = world("tracks-missing", lines, "function on_start() play_track(\"down\") end\n");
    let out = run(&mut game, &mut p, &Input::default(), 2);
    assert!(out.iter().any(|l| l.contains("there is no track called 'down'")), "{out:?}");
}

#[test]
fn new_engine_events_go_out_only_while_a_script_hears_them() {
    let lines = "track up\n  moves lift\n  playing\n  key 0 at 0 1 0\n  key 0.05 at 0 3 0\nobject lift\n  shape box\n";
    let mut game = world("quiet", lines, "function on_start() set_scene(\"fog_density\", 0.01, 0.05) end\n");
    let mut p = player();
    let mut kinds = Vec::new();
    for _ in 0..8 {
        advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        kinds.extend(game.events().iter().map(|e| e.kind.name().to_string()));
    }
    assert!(!kinds.iter().any(|k| k == "track_finished" || k == "scene_finished"), "{kinds:?}");
    let s = "function on_start() set_scene(\"fog_density\", 0.01, 0.05) end\n\
             function on_scene_finished(property) print(\"blended \" .. property .. \" at \" .. str(step())) end\n";
    let mut game = world("scene-finished", "", s);
    assert_eq!(run(&mut game, &mut p, &Input::default(), 8), ["blended fog_density at 4"]);
}

#[test]
fn the_score_and_the_uis_own_values_read_and_kept_values_carry() {
    let s =
        "function on_start()\n  set_score(5)\n  print(score(), value(\"score\"), value(\"time\"), value(\"nope\"))\n\
             keep(\"coins\")\nend\n";
    let mut game = world("score", "", s);
    let mut p = player();
    assert_eq!(run(&mut game, &mut p, &Input::default(), 1), ["5 5 0.016666666666666666 nil"]);
    assert_eq!(game.score(), 5);
    assert!(game.run.kept.contains("coins"));
}

#[test]
fn keys_named_while_running_released_watched_and_bound_while_running() {
    let s = "local name = \"q\"\nwatch(\"w\")\n\
             function on_step()\n\
               if pressed(name) then print(\"q down\") end\n\
               if released(\"e\") then print(\"e up\") end\n\
               if held(\"w\") then print(\"w held\") end\nend\n\
             function on_opened() print(\"opened\") end\n\
             function on_start() bind(\"o\", \"emit opened\") end\n";
    let mut game = world("keys", "", s);
    let [q, e, w, o] = ["q", "e", "w", "o"].map(|k| Button::from_name(k).unwrap());
    assert!(!game.binds(BindInput::Button(q)), "a name worked out while running isn't known yet");
    assert!(game.binds(BindInput::Button(e)), "a key written as a text is listened to (and its job is off)");
    assert!(!game.binds(BindInput::Button(w)) && game.hears(w), "a watched key keeps its job and is heard");
    let mut p = player();
    let press = |bits: u64| {
        let mut i = Input::default();
        i.bound_down = bits;
        i
    };
    let lift = |bits: u64| {
        let mut i = Input::default();
        i.bound_up = bits;
        i
    };
    let mut out = run(&mut game, &mut p, &Input::default(), 1);
    assert!(game.binds(BindInput::Button(q)), "heard from the first time a script named it");
    assert!(game.binds(BindInput::Button(o)), "the binding made while running listens");
    out.extend(run(&mut game, &mut p, &press(q.bit() | e.bit() | w.bit()), 1));
    out.extend(run(&mut game, &mut p, &lift(e.bit()), 1));
    out.extend(run(&mut game, &mut p, &press(o.bit()), 1));
    assert_eq!(out, ["q down", "w held", "e up", "w held", "opened", "w held"]);
    // A reloaded script's top level binds again: still one binding.
    let s = "bind(\"o\", \"emit opened\")\nfunction on_opened() print(\"opened\") end\n";
    let mut game = world("rebind", "", s);
    let full = game.script_files()[0].1.to_path_buf();
    game.reload_script(&full, s).unwrap();
    run(&mut game, &mut p, &Input::default(), 1);
    assert_eq!(run(&mut game, &mut p, &press(o.bit()), 1), ["opened"]);
    let mut game = world("unbind", "bind o emit opened\n", "function on_start() unbind(\"o\") end\n");
    run(&mut game, &mut p, &Input::default(), 1);
    assert!(!game.binds(BindInput::Button(o)), "unbind takes a bind line's binding away too");
}

#[test]
fn marks_last_the_step_they_were_drawn_in_and_have_a_cap() {
    let s = "function on_step()\n  if step() == 1 then\n    draw_line(vec(0, 0, 0), vec(0, 2, 0), vec(1, 0.5, 0))\n\
             draw_box(vec(0, 1, 0), vec(1, 1, 1))\n    draw_text(vec(0, 2, 0), \"top\")\n  end\nend\n";
    let mut game = world("marks", "", s);
    let mut p = player();
    run(&mut game, &mut p, &Input::default(), 1);
    let marks = &game.scene().marks;
    assert_eq!((marks.lines.len(), marks.labels.len()), (13, 1));
    assert_eq!(marks.lines[0], (Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0), 0xff8000), "0.5 is 128 of 255");
    assert_eq!(marks.lines[1].2, 0xffffff, "white when left out");
    assert_eq!(marks.labels[0], (Vec3::new(0.0, 2.0, 0.0), "top".to_string()));
    run(&mut game, &mut p, &Input::default(), 1);
    assert!(game.scene().marks.is_empty(), "a step that draws nothing shows nothing");
    let s = "function on_step()\n  local i = 0\n  while i <= 10000 do draw_line(vec(0, 0, 0), vec(i, 0, 0)) i = i + 1 end\nend\n";
    let mut game = world("marks-cap", "", s);
    let out = run(&mut game, &mut p, &Input::default(), 1);
    assert!(out.iter().any(|l| l.contains("a step draws at most 10000 lines and labels")), "{out:?}");
    assert_eq!(game.scene().marks.lines.len(), crate::scene::MAX_MARKS);
}

#[test]
fn scripts_see_the_outside_ask_it_and_read_back_what_they_set() {
    let s = "function on_start()\n  show(\"map\")\n  print(shown(\"map\"), shown(\"hud\"))\n\
             set_setting(\"text_size\", 150)\n  ui(\"text-size +25\")\n  print(get_setting(\"text_size\"))\n\
             set_setting(\"cursor\", \"locked\")\n  print(get_setting(\"cursor\"))\n\
             set_volume(\"music\", 30, 1)\n  print(get_volume(\"music\"))\n  play_sound(\"coin\", vec(1, 2, 3))\n\
             set_music(\"theme\")\n  print(music())\n  quit()\nend\n";
    let mut game = world("outside", "", s);
    let outside = Outside {
        known: true,
        screens: vec!["hud".into(), "map".into()],
        shown: vec!["hud".into()],
        cues: vec!["coin".into(), "theme".into()],
        ..Outside::default()
    };
    game.set_outside(outside);
    let mut p = player();
    let mut settings = RenderSettings::default();
    let out: Vec<String> = advance(&mut p, &mut game, &Input::default(), &mut settings)
        .into_iter()
        .filter_map(|e| if let Event::Log(l) = e { Some(l) } else { None })
        .collect();
    assert_eq!(out, ["true true", "175", "locked", "30", "theme"]);
    assert_eq!(game.cursor(), crate::control::bind::Cursor::Locked, "the cursor is the game's own");
    let asks: Vec<String> = game.take_asks().iter().map(|a| format!("{a:?}")).collect();
    assert_eq!(asks.len(), 7, "{asks:?}");
    assert!(asks[0].starts_with("Ui(Show(\"map\"))") && asks[6] == "Quit", "{asks:?}");
    // Checked against what the stepper said exists.
    let s = "function on_start() show(\"mpa\") end\nfunction on_step() play_sound(\"nope\") end\n";
    let mut game = world("outside-wrong", "", s);
    game.set_outside(Outside { known: true, screens: vec!["map".into()], ..Outside::default() });
    let out = run(&mut game, &mut p, &Input::default(), 1);
    assert!(out[0].contains("the UI has no screen 'mpa' (screens: map)"), "{out:?}");
    assert!(out[1].contains("there is no sound cue called nope (the scene and its UI declare none)"), "{out:?}");
    // The mouse: nil until the stepper says where it is; asking makes the window send it.
    let s = "function on_step() local r = mouse_ray() print(mouse(), r and r.dir) end\n";
    let mut game = world("mouse", "", s);
    assert!(!game.wants_pointer());
    assert_eq!(run(&mut game, &mut p, &Input::default(), 1), ["nil nil"]);
    assert!(game.wants_pointer(), "asked once: the window sends the pointer from now on");
    let ray = Some((Vec3::new(0.0, 1.0, 5.0), Vec3::new(0.0, 0.0, -1.0)));
    game.set_outside(Outside { known: true, pointer: Some([10.0, 20.0]), ray, ..Outside::default() });
    assert_eq!(run(&mut game, &mut p, &Input::default(), 1), ["vec(10, 20, 0) vec(0, 0, -1)"]);
    // A step drops what the last one left untaken (no stepper took it).
    run(&mut game, &mut p, &Input::default(), 2);
    assert!(game.take_asks().is_empty());
    let _ = Ask::Quit;
}
