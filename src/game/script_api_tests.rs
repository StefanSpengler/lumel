//! The script API for the game around the world in the real game: timers
//! and tracks as tables (`get_timer`, `set_track`) and their commands,
//! `track_finished`, `scene_finished`, the score and the UI's own values,
//! kept values, keys (names worked out while
//! running, `released`, `watch`, bindings made while running), and what
//! scripts see of and ask of the stepper (`outside.rs`).

use super::outside::{Ask, Outside, UiInfo};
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
             print(get_timer(\"once\", \"left\"), get_timer(\"once\", \"running\"), get_timer(\"every\", \"repeat\"))\n\
             print(timer_names())\nend\n\
             function on_timer(name)\n  print(name .. \" at \" .. str(step()))\n\
               if name == \"every\" and step() > 10 then stop_timer(\"every\") print(get_timer(\"every\", \"left\")) end\nend\n";
    let mut game = world("timers", "", s);
    let mut p = player();
    let lines = run(&mut game, &mut p, &Input::default(), 20);
    let fired = ["once at 4", "every at 4", "every at 7", "every at 10", "every at 13", "nil"];
    assert_eq!(lines[..2], ["0.05 true true", "[\"once\", \"every\"]"]);
    assert_eq!(lines[2..], fired);
    // The command does the same, and one so called (the scene's too) starts again.
    game.run(&Command::parse_line("start-timer once 0.1").unwrap()).unwrap();
    assert_eq!(game.timer_left("once"), Some(0.1));
    let lines = run(&mut game, &mut p, &Input::default(), 6);
    assert_eq!(lines, ["once at 26"]);
}

#[test]
fn set_timer_moves_when_it_fires_how_often_and_whether_again() {
    let s = "function on_start()\n  start_timer(\"t\", 10)\n  set_timer(\"t\", \"left\", 0.05)\n\
             set_timer(\"t\", \"every\", 0.1)\n  set_timer(\"t\", \"repeat\", true)\nend\n\
             function on_timer(name) print(name .. \" at \" .. str(step()))\n\
               if step() > 6 then set_timer(name, \"left\", nil) print(get_timer(name, \"running\")) end\nend\n";
    let mut game = world("set-timer", "", s);
    let mut p = player();
    assert_eq!(run(&mut game, &mut p, &Input::default(), 20), ["t at 4", "t at 10", "false"]);
    // Wrong names say which exist; a property not a timer's says the timer's.
    // (Through a variable: the check stops a written-out wrong property before the script runs.)
    let s = "local p = \"lfet\"\nfunction on_start() start_timer(\"t\", 1) print(get_timer(\"t\", p)) end\n\
             function on_step() set_timer(\"nope\", \"left\", 1) end\n";
    let mut game = world("set-timer-wrong", "", s);
    let out = run(&mut game, &mut p, &Input::default(), 1);
    assert!(out[0].contains("a timer has no property lfet (did you mean left?)"), "{out:?}");
    assert!(out[1].contains("there is no timer called nope (start_timer makes one)"), "{out:?}");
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
    let s = "function on_start() play_track(\"up\") print(get_track(\"up\", \"playing\"), track_names()) end\n\
             function on_track_finished(track)\n\
               print(\"done \" .. track .. \" \" .. str(get_track(track, \"playing\")) .. \" \" .. str(get_track(track, \"time\")))\nend\n";
    let mut game = world("tracks", lines, s);
    let mut p = player();
    let out = run(&mut game, &mut p, &Input::default(), 10);
    assert_eq!(out, ["true [\"up\"]", "done up false 0.1"]);
    // Time and speed: half speed, then moved to its middle; stopped, it stays there.
    let s = "function on_start() play_track(\"up\") set_track(\"up\", \"speed\", 0.5) end\n\
             function on_step()\n  if step() == 3 then print(get_track(\"up\", \"time\")) set_track(\"up\", \"time\", 0.05) end\n\
               if step() == 4 then stop_track(\"up\") print(get_track(\"up\", \"time\"), get_track(\"up\", \"length\")) end\nend\n";
    let mut game = world("tracks-time", lines, s);
    let out = run(&mut game, &mut p, &Input::default(), 6);
    // Two steps in at half speed: 1/60 of a second; one step after the move, 0.05 + 0.5/60.
    assert_eq!(out, ["0.016667", "0.058333 0.1"]);
    let lift = game.find("lift").unwrap();
    assert!((game.get(lift).unwrap().at.y - 2.1666667).abs() < 1e-4, "{:?}", game.get(lift).unwrap().at);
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
        "function on_start()\n  set_value(\"score\", 5)\n  print(value(\"score\"), value(\"time\"), value(\"nope\"))\n\
             keep(\"coins\")\n  set_value(\"score\", 1.5)\nend\n";
    let mut game = world("score", "", s);
    let mut p = player();
    let out = run(&mut game, &mut p, &Input::default(), 1);
    assert_eq!(out[0], "5 0.016666666666666666 nil");
    assert!(out[1].contains("the score is a whole number from 0"), "{out:?}");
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

/// What the game keeps for what scripts make: sounds in its view, timers, kept names, bindings, asks.
fn held(game: &Game) -> [usize; 5] {
    let o = &game.around;
    [o.outside.sounds.len(), game.rules.timer_names().len(), game.run.kept.len(), game.binds.list.len(), o.asks.len()]
}

#[test]
fn ten_thousand_sounds_timers_and_kept_names_and_a_hundred_reloads_hold_nothing_more() {
    // 400 a step (800 asks: under the 1000 a step may make), 25 steps: 10,000 of each, every name new.
    let s = "local n = 0\nfunction on_step()\n  for i = 1, 400 do\n    n = n + 1\n\
               local h = play_sound(\"coin\")\n    stop_sound(h)\n\
               start_timer(\"t\" .. str(n), 1)\n    stop_timer(\"t\" .. str(n))\n  end\nend\n";
    let mut game = world("churn", "", s);
    let mut p = player();
    let outside = Outside { known: true, cues: vec!["coin".into()], ..Outside::default() };
    let mut after_warm_up = [0; 5];
    for i in 0..25 {
        game.set_outside(outside.clone());
        let out = run(&mut game, &mut p, &Input::default(), 1);
        assert!(out.is_empty(), "{out:?}");
        if i == 4 {
            after_warm_up = held(&game);
        }
    }
    assert_eq!(game.new_sound_handle(), 10_001, "10,000 sounds made");
    assert_eq!(held(&game), after_warm_up, "flat after the warm-up");
    assert!(held(&game)[1] <= crate::game::rules::MAX_TIMERS, "{:?}", held(&game));
    // Kept names made up while running stop at the cap, with an error, not a pile.
    let s = "local n = 0\nfunction on_step() for i = 1, 500 do n = n + 1 keep(\"k\" .. str(n)) end end\n";
    let mut game = world("churn-keep", "", s);
    let out = run(&mut game, &mut p, &Input::default(), 20);
    assert_eq!(game.run.kept.len(), 1000);
    assert!(out.iter().all(|l| l.contains("at most 1000 values")) && out.len() == 18, "{out:?}");
    // A script reloaded 100 times binds, times, keeps and plays again each time: still one of each.
    let s = "bind(\"o\", \"emit opened\")\nwatch(\"q\")\nstart_timer(\"beat\", 1, true)\nkeep(\"coins\")\n\
             function on_start() play_sound(\"coin\") end\n";
    let mut game = world("churn-reload", "", s);
    let full = game.script_files()[0].1.to_path_buf();
    // (As a stepper does each step: its view of what plays replaces the game's.)
    game.set_outside(outside.clone());
    run(&mut game, &mut p, &Input::default(), 1);
    let mut first = [0; 5];
    for i in 0..100 {
        game.reload_script(&full, s).unwrap();
        game.set_outside(outside.clone());
        run(&mut game, &mut p, &Input::default(), 1);
        if i == 0 {
            first = held(&game);
        }
    }
    assert_eq!(first[1..4], [1, 1, 1], "one timer, kept name and binding");
    assert_eq!(held(&game), first, "[sounds, timers, kept, bindings, asks]");
}

#[test]
fn a_new_sound_reads_its_cues_own_bus_and_loop_and_the_view_keeps_the_newest() {
    let s = "function on_start()\n  local h = play_sound(\"theme\")\n  print(get_sound(h, \"bus\"), get_sound(h, \"loop\"), get_bus(\"music\", \"sounds\"))\n\
             local c = play_sound(\"theme\", {bus = \"effects\", loop = false})\n  print(get_sound(c, \"bus\"), get_sound(c, \"loop\"))\nend\n\
             function on_step() for i = 1, 300 do play_sound(\"coin\") end end\n";
    let mut game = world("sound-kinds", "", s);
    let kinds = vec![(crate::audio::Bus::Effects, false), (crate::audio::Bus::Music, true)];
    let outside =
        Outside { known: true, cues: vec!["coin".into(), "theme".into()], cue_kinds: kinds, ..Outside::default() };
    game.set_outside(outside);
    let mut p = player();
    assert_eq!(run(&mut game, &mut p, &Input::default(), 1), ["music true [1]", "effects false"]);
    // Headless, no stepper replaces the view: it holds the newest 256 (2 + 3 steps of 300 handed out).
    run(&mut game, &mut p, &Input::default(), 2);
    let sounds = &game.outside().sounds;
    assert_eq!((sounds.len(), sounds.last().map(|s| s.handle)), (256, Some(902)));
}

#[test]
fn scripts_see_the_outside_ask_it_and_read_back_what_they_set() {
    let s = "function on_start()\n  set_ui(\"map\", \"shown\", true)\n  print(get_ui(\"map\", \"shown\"), get_ui(\"hud\", \"shown\"))\n\
             set_setting(\"text_size\", 150)\n  ui(\"text-size +25\")\n  print(get_setting(\"text_size\"))\n\
             set_setting(\"cursor\", \"locked\")\n  print(get_setting(\"cursor\"))\n\
             set_bus(\"music\", \"volume\", 0.3, 1)\n  set_bus(\"ui\", \"muted\", true)\n\
             print(get_bus(\"music\", \"volume\"), get_bus(\"ui\", \"muted\"), get_bus(\"music\", \"sounds\"))\n\
             local h = play_sound(\"coin\", {at = vec(1, 2, 3), volume = 0.5, bus = \"music\", loop = true, fade = 1})\n\
             print(h, get_sound(h, \"volume\"), get_sound(h, \"cue\"), get_sound(h, \"bus\"), get_sound(h, \"loop\"), playing(h))\n\
             set_sound(h, \"volume\", 1, 0.5, \"out\")\n  set_sound(h, \"at\", vec(0, 0, 0))\n\
             print(get_sound(h, \"volume\"), get_sound(h, \"at\"), get_bus(\"music\", \"sounds\"))\n\
             stop_sound(h)\n  print(playing(h), get_bus(\"music\", \"sounds\"))\n\
             set_ui(\"hud/score\", \"text\", \"hi there\")\n  set_ui(\"hud/score\", \"color\", vec(1, 0, 0))\n\
             print(get_ui(\"hud/score\", \"text\"), get_ui(\"hud/score\", \"color\"), get_ui(\"hud/coins\", \"text\"))\n\
             set_ui(\"hud/name\", \"value\", \"ada\")\n  print(value(\"player_name\"), get_ui(\"hud/name\", \"value\"))\n\
             print(ui_names(), sound_names(), bus_names())\n  quit()\nend\n";
    let mut game = world("outside", "", s);
    let ui = UiInfo {
        paths: ["hud", "map", "hud/score", "hud/coins", "hud/name"].map(String::from).to_vec(),
        screens: vec!["hud".into(), "map".into()],
        labels: vec![("hud/coins".into(), "coins".into())],
        fields: vec![("hud/name".into(), "player_name".into())],
    };
    let outside = Outside {
        known: true,
        ui: std::rc::Rc::new(ui),
        shown: vec!["hud".into()],
        cues: vec!["coin".into(), "theme".into()],
        ..Outside::default()
    };
    game.set_outside(outside);
    let mut p = player();
    let mut settings = RenderSettings::default();
    let out: Vec<String> = advance(&mut p, &mut game, &Input::default(), &mut settings)
        .into_iter()
        .filter_map(|e| match e {
            Event::Log(l) => Some(l),
            Event::ScriptError(e) => Some(format!("error: {e}")),
            _ => None,
        })
        .collect();
    let names = "[\"hud\", \"map\", \"hud/score\", \"hud/coins\", \"hud/name\"] [\"coin\", \"theme\"] \
                 [\"master\", \"music\", \"effects\", \"ui\"]";
    let want = [
        "true true",
        "175",
        "locked",
        "0.3 true []",
        "1 0.5 coin music true true",
        "1 vec(0, 0, 0) [1]",
        "false []",
        "hi there [1, 0, 0] coins",
        "ada ada",
        names,
    ];
    assert_eq!(out, want);
    assert_eq!(game.cursor(), crate::control::bind::Cursor::Locked, "the cursor is the game's own");
    let asks: Vec<String> = game.take_asks().iter().map(|a| format!("{a:?}")).collect();
    assert_eq!(asks.len(), 12, "{asks:?}");
    assert!(asks[0].starts_with("Ui(Show(\"map\"))") && asks[11] == "Quit", "{asks:?}");
    assert!(asks.iter().any(|a| a.starts_with("UiLine { path: \"hud/score\", keyword: \"color\"")), "{asks:?}");
    // Checked against what the stepper said exists, naming what does.
    // (Names through variables: the check stops written-out wrong ones before the script runs.)
    let s = "local w = [\"musik\", \"volme\", \"colour\", \"bounce\"]\n\
             function on_start() set_ui(\"mpa\", \"shown\", true) end\nlocal n = 0\n\
             function on_step()\n  n = n + 1\n  if n == 1 then play_sound(\"coni\") end\n\
               if n == 2 then set_bus(w[1], \"volume\", 1) end\n  if n == 3 then get_sound(1, w[2]) end\n\
               if n == 4 then set_sound(1, \"cue\", \"x\") end\n  if n == 5 then set_bus(\"music\", \"muted\", true, 1) end\n\
               if n == 6 then set_ui(\"map\", w[3], vec(1, 1, 1)) end\n\
               if n == 7 then set_ui(\"map\", \"color\", vec(1, 1, 1), 0, w[4]) end\nend\n";
    let mut game = world("outside-wrong", "", s);
    let ui = UiInfo { paths: vec!["map".into()], screens: vec!["map".into()], ..UiInfo::default() };
    let cues = vec!["coin".into()];
    let outside = Outside { known: true, ui: std::rc::Rc::new(ui), cues, ..Outside::default() };
    let mut out = Vec::new();
    for _ in 0..7 {
        game.set_outside(outside.clone());
        out.extend(run(&mut game, &mut p, &Input::default(), 1));
    }
    let want = [
        "the UI has no screen 'mpa' (did you mean map?) (screens: map)",
        "there is no sound cue called coni (did you mean coin?) (cues: coin)",
        "there is no sound bus called musik (did you mean music?) (buses: master, music, effects, ui)",
        "a sound has no property volme (did you mean volume?) (its properties: volume, at, cue, bus, loop, pitch)",
        "a sound's cue is read-only",
        "muted changes at once, it doesn't blend over seconds (only volume does)",
        "colour",
        "bounce",
    ];
    assert_eq!(out.len(), want.len(), "{out:?}");
    for (line, want) in out.iter().zip(want) {
        assert!(line.contains(want), "{line} lacks {want}");
    }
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

#[test]
fn a_scenes_cycles_are_freed_when_it_unloads_however_few_it_made() {
    use crate::script::value::{collect_cycles, live_lists_and_maps};
    collect_cycles();
    let base = live_lists_and_maps();
    // 1,000 parent-linked nodes: fewer than a collection waits for (4,096).
    let s = "local root = {children = []}\nfor i = 1, 1000 do\n  local node = {parent = root}\n  push(root.children, node)\nend\n";
    let mut game = world("cycles-unload", "", s);
    let mut p = player();
    run(&mut game, &mut p, &Input::default(), 1);
    assert_eq!(live_lists_and_maps(), base + 1002);
    // The scene goes (a switch, a restart or the end), and no script runs after it.
    drop(game);
    assert_eq!(live_lists_and_maps(), base, "freed as the scene unloaded");
}
