//! The game-around-the-world built-ins (`game_api.rs`) and the key and
//! chance ones (`input_api.rs`) and the drawing ones (`draw_api.rs`)
//! against the fake world: what each asks,
//! every argument mistake at run time, what the check catches, and chance
//! that repeats from a seed.

use super::{fails, program, run, run_in, world};
use crate::script::{check, Script};

#[test]
fn each_builtin_asks_the_world_once_with_its_values() {
    let log = run("play_sound(\"coin\")
play_sound(\"boom\", vec(1, 2, 3))
play_sound(\"hum\", self)
stop_sound(\"hum\")
set_music(\"boss\")
print(music())
set_volume(\"music\", 40, 2, \"out\")
set_volume(\"ui\", 0)
print(get_volume(\"master\"))
ui(\"text-size +25\")
show(\"pause\")
print(shown(\"pause\"))
hide(\"pause\")
toggle(\"map\")
print(shown(\"pause\"), shown(\"map\"))
focus(\"map/close\")
print(focus())
start_timer(\"wave\", 30, true)
start_timer(\"fuse\", 0.5)
print(timer_left(\"fuse\"), timer_left(\"none\"))
stop_timer(\"wave\")
play_track(\"intro\")
stop_track(\"intro\")
print(track_playing(\"intro\"))
set_score(7)
print(score())
keep(\"coins\")
set_setting(\"invert_y\", true)
print(get_setting(\"text_size\"), len(setting_names()))
bind(\"m\", \"toggle map\")
unbind(\"m\")
watch(\"w\")
quit()");
    let want = "> sound coin
> sound boom at vec(1, 2, 3)
> sound hum at vec(0, 0, 0)
> stop-sound hum
> music boss
boss
> volume music 40 2 out
> volume ui 0 0 linear
100
> ui text-size +25
> ui show pause
true
> ui hide pause
> ui toggle map
false true
> focus map/close
nil
> start-timer wave 30 repeat
> start-timer fuse 0.5
0.5 nil
> stop-timer wave
> play-track intro
> stop-track intro
false
> score 7
7
> keep coins
> setting invert_y true
100 6
> bind m toggle map
> bind m
> watch w
> quit";
    assert_eq!(log, want);
}

#[test]
fn a_scripts_own_names_win_over_the_newer_builtins() {
    // Written before these built-ins came: a local, a function and a parameter of their names.
    let log = run("local score = 2
function show(n) return n * 10 end
function bump(focus) return focus + score end
print(show(bump(1)))
set_score(4)");
    assert_eq!(log, "30\n> score 4", "the script's own show, and set_score still the built-in");
    // Elsewhere the built-in is as before; the first built-ins stay reserved.
    assert_eq!(run("function f() return 1 end\nshow(\"map\")"), "> ui show map");
    let problems = check("local print = 1\n", &crate::script::host::SCHEMA);
    assert!(problems.iter().any(|p| p.error && p.what == "print is a built-in name"), "{problems:?}");
}

#[test]
fn drawing_asks_for_lines_and_labels() {
    let log = run("draw_line(vec(0, 0, 0), vec(1, 2, 3))
draw_line(vec(0, 0, 0), vec(1, 0, 0), vec(1, 0, 0))
draw_text(vec(0, 1, 0), \"spawn\")
draw_box(vec(0, 0, 0), vec(2, 4, 6), vec(0, 1, 0))");
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], "> line [0.0, 0.0, 0.0] [1.0, 2.0, 3.0] [1.0, 1.0, 1.0]", "white when left out");
    assert_eq!(lines[1], "> line [0.0, 0.0, 0.0] [1.0, 0.0, 0.0] [1.0, 0.0, 0.0]");
    assert_eq!(lines[2], "> label [0.0, 1.0, 0.0] spawn");
    let edges = &lines[3..];
    assert_eq!(edges.len(), 12, "a box is its 12 edges");
    assert_eq!(edges[0], "> line [-1.0, -2.0, -3.0] [1.0, -2.0, -3.0] [0.0, 1.0, 0.0]");
    let unique: std::collections::HashSet<&&str> = edges.iter().collect();
    assert_eq!(unique.len(), 12, "no edge twice: {edges:?}");
    assert_eq!(
        edges[11], "> line [-1.0, 2.0, 3.0] [1.0, 2.0, 3.0] [0.0, 1.0, 0.0]",
        "the last edge ends at the far corner"
    );
}

#[test]
fn keys_read_released_and_as_an_axis() {
    let mut w = world();
    w.held = vec!["right".into()];
    w.released = vec!["e".into()];
    let source = "print(axis(\"left\", \"right\"), released(\"e\"), released(\"q\"))
local names = [\"left\", \"right\"]
print(axis(names[2], names[1]))";
    assert_eq!(run_in(&mut w, source).unwrap(), "1 true false\n-1");
}

#[test]
fn every_wrong_value_names_the_builtin_and_what_it_takes() {
    for (source, words) in [
        ("function f(a) play_sound(a) end\nf(1)", "play_sound needs a text as value 1, got number"),
        ("function f(a) play_sound(\"x\", a) end\nf(1)", "play_sound needs a vec or an object as value 2"),
        ("function f(a) set_volume(\"music\", a) end\nf(101)", "set_volume takes 0 to 100 percent, got 101"),
        ("function f(a) set_volume(\"music\", 50, a) end\nf(-1)", "set_volume takes 0 to 3600 seconds, got -1"),
        ("function f(a) set_volume(\"music\", 50, 1, a) end\nf(1)", "set_volume needs a text as value 4"),
        ("function f(a) show(a) end\nf(\"two words\")", "show needs a screen's name (one word)"),
        ("function f(a) hide(a) end\nf(\"\")", "hide needs a screen's name"),
        ("function f(a) start_timer(\"t\", a) end\nf(0)", "start_timer takes more than 0 and at most 3600 seconds"),
        ("function f(a) start_timer(\"t\", a) end\nf(4000)", "at most 3600 seconds, got 4000"),
        ("function f(a) start_timer(\"t\", 1, a) end\nf(1)", "start_timer needs a bool (repeat) as value 3"),
        ("function f(a) set_score(a) end\nf(1.5)", "set_score needs a whole number from 0, got 1.5"),
        ("function f(a) set_score(a) end\nf(-2)", "set_score needs a whole number from 0, got -2"),
        ("function f(a) set_setting(a, 1) end\nf(\"brightness\")", "there is no setting called brightness"),
        ("function f(a) print(get_setting(a)) end\nf(\"brightness\")", "there is no setting called brightness"),
        ("function f(a) bind(\"e\", a) end\nf(\" \")", "bind needs an action"),
        ("function f(a) print(released(a)) end\nf(\"dance\")", "no key or button called dance"),
        ("function f(a) print(axis(\"a\", a)) end\nf(7)", "axis needs a text as value 2, got number"),
        ("function f(a) seed(a) end\nf(0.5)", "seed needs a whole number, got 0.5"),
        ("function f(a) print(random_range(a, 1)) end\nf(2)", "random_range needs FROM <= TO, got 2 and 1"),
        ("function f(a) print(pick(a)) end\nf([])", "pick got an empty list"),
        ("function f(a) shuffle(a) end\nf(\"abc\")", "shuffle needs a list as value 1, got text"),
        ("function f(a) print(timer_left(a)) end\nf(nil)", "timer_left needs a text as value 1, got nil"),
        ("function f(a) draw_line(a, vec(0, 0, 0)) end\nf(1)", "draw_line needs a vec as value 1, got number"),
        (
            "function f(a) draw_line(vec(0, 0, 0), vec(1, 0, 0), a) end\nf(vec(2, 0, 0))",
            "COLOR needs each part from 0 to 1",
        ),
        ("function f(a) draw_box(vec(0, 0, 0), a) end\nf(vec(1, -1, 1))", "draw_box needs a SIZE of 0 or more"),
        ("function f(a) draw_text(vec(0, 0, 0), a) end\nf(5)", "draw_text needs a text as value 2, got number"),
        ("function f(a) draw_text(a, \"x\") end\nf(nil)", "draw_text needs a vec as value 1, got nil"),
    ] {
        let error = fails(source);
        assert!(error.contains(words), "{source}: {error}");
    }
}

#[test]
fn the_check_names_unknown_settings_buses_keys_eases_and_ui_actions() {
    for (source, kind, words) in [
        ("print(get_setting(\"brightnes\"))", "unknown_property", "no setting called brightnes"),
        ("set_setting(\"text_size\", true)", "type", "text_size takes a number, not a bool"),
        ("set_volume(\"musik\", 50)", "unknown_property", "no sound bus called musik (did you mean music?)"),
        ("set_volume(\"music\", 50, 1, \"bounce\")", "unknown_ease", "no ease called bounce"),
        ("print(released(\"dance\"))", "unknown_input", "no key or button called dance"),
        ("print(axis(\"a\", \"rite\"))", "unknown_input", "no key or button called rite"),
        ("watch(\"spacebar\")", "unknown_input", "no key or button called spacebar"),
        ("ui(\"jump high\")", "command", "ui(\"jump high\")"),
        ("ui(\"text-size\")", "command", "text-size"),
    ] {
        let problems = check(&format!("function on_start()\n{source}\nend\n"), &crate::script::host::SCHEMA);
        let p = problems.iter().find(|p| p.error).unwrap_or_else(|| panic!("{source}: no error"));
        assert_eq!(p.kind, kind, "{source}: {p}");
        assert!(p.what.contains(words), "{source}: {p}");
    }
    let (program, _) = crate::script::compile(
        "t",
        "print(released(\"E\"), axis(\"a\", \"d\"))\nwatch(\"w\")",
        &crate::script::host::SCHEMA,
    );
    assert_eq!(program.unwrap().inputs, ["a", "d", "e"], "read keys are listened to; a watched one keeps its job");
}

#[test]
fn chance_repeats_from_a_seed_and_stays_in_range() {
    let source = "seed(42)
local a = [random_range(-1, 1), pick([1, 2, 3, 4]), random_int(1, 6)]
local xs = [1, 2, 3, 4, 5, 6, 7, 8]
shuffle(xs)
seed(42)
local b = [random_range(-1, 1), pick([1, 2, 3, 4]), random_int(1, 6)]
local ys = [1, 2, 3, 4, 5, 6, 7, 8]
shuffle(ys)
print(str(a) == str(b), str(xs) == str(ys), str(xs) != str([1, 2, 3, 4, 5, 6, 7, 8]))
local lo = 1
for i = 1, 1000 do
  local r = random_range(-2, 3)
  if r < -2 or r >= 3 then print(\"out\", r) end
end
local seen = {}
for i = 1, 200 do seen[pick([\"a\", \"b\", \"c\"])] = true end
print(len(keys(seen)))
seed(43)
print(str(random_range(0, 1)) != str(b[1]))";
    assert_eq!(run(source), "true true true\n3\ntrue");
    // The same script on its own seed draws the same numbers each run.
    let once = |seed| {
        let mut w = world();
        w.seed = seed;
        let mut s = Script::new(program("local xs = [1, 2, 3, 4, 5]\nshuffle(xs)\nprint(xs)"), None);
        s.start(&mut w, super::BUDGET).unwrap();
        w.text()
    };
    assert_eq!(once(7), once(7));
}
