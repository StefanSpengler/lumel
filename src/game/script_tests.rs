//! Scripts in the running world: handlers in the event order with their
//! values, `self`, copies with their own instance, the shared budget,
//! errors that stop one handler, `hit` events and the physics properties,
//! named values, keys, reload, and same input, same run.

use super::*;
use crate::control::bind::Button;
use crate::control::command::{ObjectValue, Value as GameValue};
use crate::control::{Input, Player};
use crate::render::RenderSettings;

const FLOOR: &str = "object floor\n  shape box\n  at 0 -0.5 0\n  size 40 1 40\n";

/// A world from scene lines (after the header and a start far from
/// everything) and script files, written to a folder of their own.
fn world(test: &str, lines: &str, scripts: &[(&str, &str)]) -> Game {
    let dir = std::env::temp_dir().join(format!("lumel-script-tests-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in scripts {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (scene_file, problems) = crate::scene_file::parse(&format!("lumel scene 1\nstart 0 1 50 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, &dir).unwrap()
}

fn player() -> Player {
    Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false)
}

/// `n` steps with `input`; every event of them as text.
fn run(game: &mut Game, player: &mut Player, input: &Input, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.extend(advance(player, game, input, &mut RenderSettings::default()).iter().map(|e| e.to_string()));
    }
    out
}

fn logs(events: &[String]) -> Vec<&str> {
    events.iter().filter_map(|e| e.strip_prefix("log ")).collect()
}

#[test]
fn handlers_run_in_the_event_order_with_their_values_and_self() {
    let scene = "timer tick 0.05\non timer tick emit rang\nscript scene.script\n\
                 object door\n  shape box\n  at 0 1 0\n  script door.script\n  on event rang set object self color 1 0 0\n";
    let scene_script = "print(\"scene top\")\n\
        function on_start() print(\"scene start\") end\n\
        function on_timer(name) print(\"scene timer \" .. name) end\n\
        function on_rang() print(\"scene rang\") end\n";
    let door = "print(\"door top \" .. self.name)\n\
        function on_start() print(\"door start\") end\n\
        function on_rang() print(\"door rang \" .. str(self.color)) set(self, \"at\", vec(0, 2, 0)) end\n";
    let mut game = world("order", scene, &[("scene.script", scene_script), ("door.script", door)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 3);
    // Top levels at load (scene first), then start (scene first, it is scene-wide),
    // then the timer's emit: the on line first (it turns the door red), then the scripts.
    assert_eq!(
        logs(&events),
        [
            "scene top",
            "door top door",
            "scene start",
            "door start",
            "scene timer tick",
            "scene rang",
            "door rang vec(1, 0, 0)"
        ]
    );
    let id = game.find("door").unwrap();
    assert_eq!(game.property(id, ObjectValue::At).unwrap(), GameValue::numbers(&[0.0, 2.0, 0.0]));
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
}

#[test]
fn copies_get_their_own_instance_and_objects_events_carry_object_and_other() {
    let scene = "script scene.script\n\
                 object coin\n  shape ball\n  size 0.3\n  template\n  script coin.script\n";
    let scene_script = "local made = 0\n\
        function on_start() for i = 1, 3 do spawn(\"coin\", vec(i * 3, 1, 0)) end end\n\
        function on_spawned(object, other) made = made + 1 print(\"made \" .. object.name .. \" by \" .. str(other)) end\n\
        function on_destroyed(object) print(\"gone \" .. object.name) end\n";
    let coin = "local n = 0\n\
        function on_spawned() n = n + 1 print(self.name .. \" born \" .. str(n)) end\n\
        function on_timer() end\n\
        function on_step() if step() == 3 and self.name == \"coin #2\" then destroy(self) end end\n";
    let mut game = world("copies", scene, &[("scene.script", scene_script), ("coin.script", coin)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 4);
    assert_eq!(
        logs(&events),
        [
            "coin #1 born 1",
            "made coin #1 by nil",
            "coin #2 born 1",
            "made coin #2 by nil",
            "coin #3 born 1",
            "made coin #3 by nil",
            "gone coin #2"
        ],
        "{events:?}"
    );
    assert!(game.find("coin #2").is_none() && game.find("coin #3").is_some());
}

#[test]
fn an_on_touched_handler_alone_makes_objects_and_copies_touchable() {
    // Nothing but a script listens: the pad's own, the gem template's (its
    // copy), and the scene's for the bare post.
    let scene = "script scene.script\n\
                 object pad\n  shape box\n  at 0 1 40\n  size 2\n  solid off\n  script pad.script\n\
                 object post\n  shape box\n  at 0 1 40.5\n  solid off\n\
                 object gem\n  shape ball\n  size 0.5\n  template\n  script gem.script\n";
    let scene_script = "function on_start() spawn(\"gem\", vec(0, 1, 40)) end\n\
        function on_touched(object, other) print(\"scene saw \" .. object.name) end\n";
    let pad = "function on_touched(object, other) print(\"pad touched\") end\n";
    let gem = "function on_touched(object, other) print(\"took \" .. self.name) destroy(self) end\n";
    let mut game = world("felt", scene, &[("scene.script", scene_script), ("pad.script", pad), ("gem.script", gem)]);
    let mut p = player();
    let mut events = run(&mut game, &mut p, &Input::default(), 1);
    assert!(logs(&events).is_empty(), "nothing touched from afar: {events:?}");
    p.camera.position = Vec3::new(0.0, 1.0, 40.0);
    events.extend(run(&mut game, &mut p, &Input::default(), 2));
    let mut seen = logs(&events);
    seen.sort();
    assert_eq!(
        seen,
        ["pad touched", "scene saw gem #1", "scene saw pad", "scene saw post", "took gem #1"],
        "{events:?}"
    );
}

#[test]
fn an_emit_named_like_an_engine_event_never_runs_that_events_handlers() {
    // A rule's `emit start` runs `on event start` lines, not scripts' on_start;
    // a script can't emit an engine event's name at all.
    let scene = "on start emit start\nscript scene.script\nobject a\n  shape box\n  script a.script\n";
    let scene_script = "function on_start()\n  print(\"start\")\n  local name = \"touched\"\n  emit(name, self)\nend\n";
    let a = "function on_touched(object, other)\n  print(\"touched\")\nend\n";
    let mut game = world("engine-emit", scene, &[("scene.script", scene_script), ("a.script", a)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 2);
    assert_eq!(logs(&events), ["start"], "{events:?}");
    let errors = &game.script_lines().errors;
    assert!(errors.len() == 1 && errors[0].contains("touched is the engine's own event"), "{errors:?}");
}

#[test]
fn a_copy_whose_spawned_event_was_dropped_still_gets_its_script() {
    // Each copy's on_spawned spawns the next: past the depth limit the
    // spawned event is dropped, and that copy is adopted at the next step.
    let scene = "script scene.script\nobject seed\n  shape box\n  template\n  script seed.script\n";
    let scene_script = "function on_start() spawn(\"seed\", vec(0, 0, 0)) end\n";
    let seed = "print(\"alive \" .. self.name)\nfunction on_spawned() spawn(\"seed\", vec(0, 0, 0)) end\n";
    let mut game = world("dropped-spawn", scene, &[("scene.script", scene_script), ("seed.script", seed)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 3);
    let copies = game.things().filter(|(_, t)| t.name.starts_with("seed #")).count();
    let alive = logs(&events).iter().filter(|l| l.starts_with("alive seed #")).count();
    assert!(copies > 1 && alive == copies, "{copies} copies, {alive} with a script: {events:?}");
    assert!(events.iter().any(|e| e.contains("deep")), "the depth limit was reached: {events:?}");
}

#[test]
fn running_over_the_budget_stops_that_handler_with_its_line_and_the_game_goes_on() {
    let scene = "script-budget 5000\nscript scene.script\nobject a\n  shape box\n  script a.script\n";
    let scene_script = "function on_step()\n  if step() == 2 then\n    while true do end\n  end\nend\n";
    let a = "function on_step() print(\"a \" .. str(step())) end\n";
    let mut game = world("budget", scene, &[("scene.script", scene_script), ("a.script", a)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 3);
    let errors: Vec<&String> = events.iter().filter(|e| e.starts_with("script error")).collect();
    assert_eq!(errors.len(), 2, "{events:?}");
    assert!(errors[0].contains("scene.script:3:") && errors[0].contains("budget"), "{}", errors[0]);
    assert!(errors[1].contains("skipped"), "{}", errors[1]);
    // Step 2's handler of a was skipped; steps 1 and 3 ran: the budget is per step.
    assert_eq!(logs(&events), ["a 1", "a 3"]);
    assert_eq!(game.script_lines().errors.len(), 2);
}

#[test]
fn a_runtime_error_stops_one_handler_and_the_next_runs() {
    let scene = "script scene.script\nobject a\n  shape box\n  script a.script\n";
    let scene_script = "function on_start() local x = find(\"nobody\") print(x.name) end\n";
    let a = "function on_start() print(\"a ran\") end\n";
    let mut game = world("error", scene, &[("scene.script", scene_script), ("a.script", a)]);
    let events = run(&mut game, &mut player(), &Input::default(), 1);
    let error = events.iter().find(|e| e.starts_with("script error")).expect("an error");
    assert!(error.contains("scene.script:1:") && error.contains("on_start"), "{error}");
    assert_eq!(logs(&events), ["a ran"]);
}

#[test]
fn hits_reach_both_objects_scripts_and_on_hit_lines() {
    let scene = format!(
        "{FLOOR}  on hit set object self color 0 1 0\n\
         object crate\n  shape box\n  at 0 2 0\n  body\n  script crate.script\n"
    );
    let crate_script = "function on_hit(object, other, strength)\n\
        print(object.name .. \" hit \" .. other.name .. \" \" .. str(strength > 0))\nend\n";
    let mut game = world("hits", &scene, &[("crate.script", crate_script)]);
    let mut p = player();
    let events = run(&mut game, &mut p, &Input::default(), 90);
    assert_eq!(logs(&events), ["crate hit floor true"], "{events:?}");
    let floor = game.find("floor").unwrap();
    assert_eq!(game.property(floor, ObjectValue::Color).unwrap(), GameValue::numbers(&[0.0, 1.0, 0.0]));
}

#[test]
fn a_scene_without_hit_or_step_handlers_sends_neither() {
    let scene =
        format!("{FLOOR}  on touched set object self color 0 1 0\nobject crate\n  shape box\n  at 0 2 0\n  body\n");
    let mut game = world("quiet", &scene, &[]);
    let mut p = player();
    for _ in 0..90 {
        advance(&mut p, &mut game, &Input::default(), &mut RenderSettings::default());
        assert!(game.events().iter().all(|e| !matches!(e.kind, EventKind::Hit(_) | EventKind::Step)));
    }
}

#[test]
fn body_properties_read_and_set_through_the_table() {
    let scene = format!("gravity 0 0 0\n{FLOOR}object crate\n  shape box\n  at 0 3 0\n  body\n  mass 4\n");
    let mut game = world("body-props", &scene, &[]);
    let mut p = player();
    let id = game.find("crate").unwrap();
    assert_eq!(game.property(id, ObjectValue::Mass).unwrap(), GameValue::numbers(&[4.0]));
    assert_eq!(game.property(id, ObjectValue::Bounce).unwrap(), GameValue::numbers(&[0.0]));
    run(&mut game, &mut p, &Input::default(), 60);
    assert_eq!(game.property(id, ObjectValue::Asleep).unwrap(), GameValue::Switch(true), "still without gravity");
    game.set_property(id, ObjectValue::Velocity, GameValue::numbers(&[2.0, 0.0, 0.0]), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.property(id, ObjectValue::Asleep).unwrap(), GameValue::Switch(false), "setting velocity wakes it");
    run(&mut game, &mut p, &Input::default(), 30);
    let x = match game.property(id, ObjectValue::At).unwrap() {
        GameValue::Numbers(n) => n[0],
        v => panic!("{v:?}"),
    };
    assert!((x - 1.0).abs() < 0.05, "half a second at 2 m/s: {x}");
    game.impulse(id, Vec3::new(-8.0, 0.0, 0.0)).unwrap(); // 4 kg: -2 m/s
    let v = game.property(id, ObjectValue::Velocity).unwrap();
    assert!(matches!(v, GameValue::Numbers([x, ..]) if x.abs() < 0.05), "{v:?}");
    game.set_property(id, ObjectValue::Mass, GameValue::numbers(&[8.0]), 0.0, Ease::Linear).unwrap();
    game.set_property(id, ObjectValue::Friction, GameValue::numbers(&[0.1]), 0.0, Ease::Linear).unwrap();
    assert_eq!(game.property(id, ObjectValue::Mass).unwrap(), GameValue::numbers(&[8.0]));
    assert_eq!(game.property(id, ObjectValue::Friction).unwrap(), GameValue::numbers(&[0.1]));
    let floor = game.find("floor").unwrap();
    let e = game.property(floor, ObjectValue::Velocity).unwrap_err();
    assert!(e.contains("not a physics body"), "{e}");
    assert!(game.set_property(id, ObjectValue::Asleep, GameValue::Switch(true), 0.0, Ease::Linear).is_err());
    assert!(game.impulse(floor, Vec3::new(1.0, 0.0, 0.0)).is_err());
}

#[test]
fn scripts_set_values_the_ui_shows_and_read_keys_they_name() {
    let scene = "script scene.script\n";
    let s = "function on_step()\n\
        if pressed(\"e\") then set_value(\"presses\", (value(\"presses\") or 0) + 1) end\n\
        set_value(\"held\", held(\"e\"))\nend\n";
    let mut game = world("values", scene, &[("scene.script", s)]);
    let e = Button::from_name("e").unwrap();
    assert!(game.binds(crate::control::bind::BindInput::Button(e)), "a key a script names is listened to");
    let mut p = player();
    let mut down = Input::default();
    down.bound_down = e.bit();
    let mut up = Input::default();
    up.bound_up = e.bit();
    run(&mut game, &mut p, &down, 1);
    run(&mut game, &mut p, &Input::default(), 2);
    let texts = game.value_texts();
    assert_eq!(texts, [("held".to_string(), "true".to_string()), ("presses".to_string(), "1".to_string())]);
    run(&mut game, &mut p, &up, 1);
    assert_eq!(game.value_texts()[0].1, "false");
    let values = crate::ui::Values::of(&game);
    assert_eq!(values.named[1], ("presses".to_string(), "1".to_string()), "what UI labels fill {{presses}} with");
}

#[test]
fn a_list_value_is_a_copy_shown_as_its_count_and_items_and_objects_lists_the_scene() {
    let scene = "script scene.script\nobject crate\n  shape box\n  tag loot\nobject lamp\n  shape box\n";
    let s = "local l = objects()\nset_value(\"all\", l)\npush(l, 7)\n\
        set_value(\"loot\", tagged(\"loot\"))\nset_value(\"mixed\", [1.5, \"x\", true])\n";
    let game = world("lists", scene, &[("scene.script", s)]);
    let texts = game.value_texts();
    let want = [
        ("all", "2"),
        ("all.1", "crate"),
        ("all.2", "lamp"),
        ("loot", "1"),
        ("loot.1", "crate"),
        ("mixed", "3"),
        ("mixed.1", "1.5"),
        ("mixed.2", "x"),
        ("mixed.3", "true"),
    ];
    let want: Vec<(String, String)> = want.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    assert_eq!(texts, want, "the push after set_value changed the script's list, not the value");
    let mut game = game;
    let nested = crate::script::Value::list(vec![crate::script::Value::list(vec![])]);
    assert!(game.set_value("bad", nested).unwrap_err().contains("not a list"));
}

#[test]
fn a_reload_starts_the_scripts_over_and_keeps_the_world() {
    let scene = "script scene.script\nobject a\n  shape box\n";
    let first = "local n = 0\nfunction on_step() n = n + 1 set_value(\"n\", n) end\n";
    let mut game = world("reload", scene, &[("scene.script", first)]);
    let mut p = player();
    run(&mut game, &mut p, &Input::default(), 5);
    let a = game.find("a").unwrap();
    game.set_property(a, ObjectValue::At, GameValue::numbers(&[3.0, 0.0, 0.0]), 0.0, Ease::Linear).unwrap();
    let full = game.script_files()[0].1.to_path_buf();
    let broken = game.reload_script(&full, "function on_step( end");
    assert!(broken.unwrap_err().contains("scene.script:line 1"), "a broken file keeps the old script");
    run(&mut game, &mut p, &Input::default(), 1);
    assert_eq!(game.value("n").unwrap().ty(), crate::script::host::Type::Number);
    assert_eq!(game.value_texts()[0].1, "6");
    let second = "local n = 100\nfunction on_step() n = n + 1 set_value(\"n\", n) end\n";
    assert_eq!(game.reload_script(&full, second), Ok(1));
    run(&mut game, &mut p, &Input::default(), 1);
    assert_eq!(game.value_texts()[0].1, "101", "globals start again");
    assert_eq!(game.property(a, ObjectValue::At).unwrap(), GameValue::numbers(&[3.0, 0.0, 0.0]), "the world stays");
}

#[test]
fn the_same_inputs_give_the_same_run() {
    let scene = format!("{FLOOR}script scene.script\nobject crate\n  shape box\n  at 0 4 0\n  body\n  template\n");
    let s = "function on_step()\n\
        if step() % 20 == 1 then local c = spawn(\"crate\", vec(random() * 4, 4, 0)) c.velocity = vec(random(), 0, 0) end\nend\n\
        function on_hit(o, other, j) print(o.name .. \" \" .. other.name) end\n";
    let go = || {
        let mut game = world("same", &scene, &[("scene.script", s)]);
        let mut p = player();
        let events = run(&mut game, &mut p, &Input::default(), 200);
        (events, game.summary(), game.physics_hash())
    };
    let (a, b) = (go(), go());
    assert!(logs(&a.0).len() > 5, "{:?}", a.0);
    assert_eq!(a, b);
}

#[test]
fn live_name_order_survives_reuse_and_duplicate_destroy() {
    let mut game = world("indexed-names", "object BoxA\n  shape box\n", &[]);
    let first = game.find("BOXA").unwrap();
    let copy = game.get(first).unwrap().clone();
    let second = game.spawn(copy.clone());
    assert_eq!(game.find("boxa"), Some(first));
    assert!(game.remove(first));
    assert_eq!(game.find("boxa"), Some(second));
    let next = game.spawn(copy);
    assert_ne!(next, first);
    assert_eq!(game.find("boxa"), Some(next));
    assert!(game.destroy(next));
    assert!(game.destroy(next));
    assert_eq!(game.rules.doomed.len(), 1);
}

#[test]
fn global_listeners_follow_live_slots() {
    let scene = "object a\n  shape box\n  script step.script\nobject b\n  shape box\n  script step.script\n";
    let mut game = world("indexed-events", scene, &[("step.script", "function on_step() print(self.name) end\n")]);
    let mut p = player();
    assert_eq!(logs(&run(&mut game, &mut p, &Input::default(), 1)), ["a", "b"]);
    assert!(game.remove(game.find("a").unwrap()));
    assert_eq!(logs(&run(&mut game, &mut p, &Input::default(), 1)), ["b"]);
}
