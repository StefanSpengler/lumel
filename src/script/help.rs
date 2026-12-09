//! `lumel help script`: every keyword and built-in, from tables the tests
//! hold against the lexer's keywords and [`super::builtins::BUILTINS`] (both
//! ways), plus the habits from other languages and the events a handler can take.

use super::habits::HABITS;
use super::host::{Schema, SCHEMA};
use crate::help::{line, Section};

pub const NOTES: &str = "\
A script is a .script file of game rules. Lua-like blocks, but its own small language: `lumel check
FILE.script` lists every problem with its line and a fix. Comments start with --. Values: nil, true and
false, numbers, \"text\", vec(x, y, z), lists [1, 2] (positions start at 1), maps {name = 1, [\"a b\"] = 2}
(in the order keys were added), objects and the script's functions. Not equal is !=, text joins with ..,
% takes the floor. Conditions take true, false, nil or an object (compare numbers: if n != 0 then).
A top-level local is the script's own global; functions go at the top level only (no closures).
Names of the language's first built-ins (print, len, get, set...) are taken; a script's own name
wins over a built-in from the game, keys and chance, or drawing sections, where that name is seen.
A handler is function on_EVENT(...): the engine calls it when EVENT happens; self is the object the
script is attached to (nil for a scene's script). A scene runs scripts with `script FILE.script`
lines (relative to the scene): above the first object, the scene's script; inside an object block,
that object's (a template's copies each get their own). All scripts share one instruction budget per
step (`script-budget N` in the scene, default 200000): a loop that never ends stops that call with an
error at its line, and the game goes on. print lines and errors show in play traces as `log ...` and
`script error: ...`. A reload (saving the file while the window runs) runs the file again from the
top: its locals start over, object properties and set_value values stay.";

pub const KEYWORDS: Section = Section {
    title: "Keywords",
    lines: &[
        line("local", "local NAME = VALUE", "a new local (at the top level: the script's global)", "local speed = 2"),
        line(
            "function",
            "function NAME(A, B) ... end",
            "a function, at the top level; on_EVENT names a handler",
            "function double(x) return x * 2 end",
        ),
        line("return", "return [VALUE]", "leaves the function with a value (or nil)", "return 1"),
        line(
            "if",
            "if COND then ... end",
            "runs the block when COND is true",
            "if step() > 60 then print(\"late\") end",
        ),
        line("then", "if COND then", "ends an if or elseif condition", "if true then print(1) end"),
        line(
            "elseif",
            "elseif COND then",
            "another test after an if",
            "if step() < 10 then print(1) elseif step() < 20 then print(2) end",
        ),
        line("else", "else", "runs when no test above was true", "if held(\"space\") then print(1) else print(2) end"),
        line("end", "end", "closes function, if, while and for", "while false do end"),
        line("while", "while COND do ... end", "repeats while COND is true", "while false do print(1) end"),
        line("do", "while COND do | for ... do", "starts a loop's block", "for i = 1, 2 do print(i) end"),
        line(
            "for",
            "for I = FIRST, LAST[, STEP] do",
            "counts from FIRST to LAST, both included (STEP default 1)",
            "for i = 10, 1, -1 do print(i) end",
        ),
        line(
            "in",
            "for ITEM in LIST|MAP do",
            "each item of a list, or each key of a map in order",
            "for k in {a = 1} do print(k) end",
        ),
        line("break", "break", "leaves the innermost loop", "while true do break end"),
        line("and", "A and B", "B if A is true, else A", "print(true and 1)"),
        line("or", "A or B", "A if A is true, else B (x or 5 for a default)", "print(nil or 5)"),
        line("not", "not A", "true when A is false or nil", "print(not alive(nil))"),
        line("true", "true", "yes", "print(true)"),
        line("false", "false", "no", "print(false)"),
        line("nil", "nil", "nothing: missing map keys and empty locals", "print(nil)"),
    ],
};

pub const NAMES: Section = Section {
    title: "Names",
    lines: &[
        line("self", "self", "the object the script is attached to (nil for a scene's script)", "print(self)"),
        line("pi", "pi", "3.14159...", "print(pi / 2)"),
    ],
};

pub const BUILTIN_HELP: Section = Section {
    title: "Built-ins (each value's type in CAPITALS; [..] may be left out)",
    lines: &[
        line("print", "print(VALUE...)", "writes the values to the log, separated by spaces", "print(\"score\", 3)"),
        line("find", "find(NAME) -> OBJECT", "the object called NAME (any case), or nil", "print(find(\"door\"))"),
        line("alive", "alive(OBJECT) -> BOOL", "false once destroyed (and for nil)", "print(alive(self))"),
        line(
            "get",
            "get(OBJECT, PROPERTY) -> VALUE",
            "a property by name (also object.PROPERTY)",
            "print(get(self, \"at\"))",
        ),
        line(
            "set",
            "set(OBJECT, PROPERTY, VALUE[, SECONDS[, EASE]])",
            "sets a property, blended over SECONDS (0 to 3600) with EASE (linear, in, out, in-out)",
            "set(self, \"at\", vec(0, 2, 0), 1.5, \"out\")",
        ),
        line(
            "get_scene",
            "get_scene(PROPERTY) -> VALUE",
            "a property of the scene itself: the sun, ambient light, sky and fog, how the player moves and looks \
             (player_*), the window (window_size, fullscreen, vsync, antialias) and the button of each move \
             (key_jump...: a button's name or \"none\"); listed below",
            "print(get_scene(\"sun_angle\"))",
        ),
        line(
            "set_scene",
            "set_scene(PROPERTY, VALUE[, SECONDS[, EASE]])",
            "sets a scene property, blended over SECONDS (0 to 3600) with EASE, as set scene does",
            "set_scene(\"player_jump_height\", 3)",
        ),
        line(
            "get_camera",
            "get_camera(CAMERA, PROPERTY) -> VALUE",
            "a property of the scene's camera CAMERA now: any camera line's value (lumel help scene), its words \
             with _ for -; one number is a number, three a vec, more a list, on/off a bool, a name a text",
            "print(get_camera(\"follow\", \"fov\"))",
        ),
        line(
            "set_camera",
            "set_camera(CAMERA, PROPERTY, VALUE[, SECONDS[, EASE]])",
            "sets a camera property, as set camera does, blended over SECONDS (0 to 600) with EASE (smooth, the \
             default, linear, in, out, in-out)",
            "set_camera(\"follow\", \"fov\", 40, 0.5, \"out\")",
        ),
        line("camera_names", "camera_names() -> LIST", "every camera's name, in file order", "print(camera_names())"),
        line(
            "live_camera",
            "live_camera() -> TEXT",
            "the name of the camera the player sees through now (nil: the scene has no cameras)",
            "if live_camera() == \"seat\" then print(\"riding\") end",
        ),
        line(
            "get_noise",
            "get_noise(NOISE, PROPERTY) -> VALUE",
            "a property of the scene's noise block NOISE now: amount, frequency and decay are numbers, scale a vec",
            "print(get_noise(\"hit\", \"amount\"))",
        ),
        line(
            "set_noise",
            "set_noise(NOISE, PROPERTY, VALUE[, SECONDS[, EASE]])",
            "sets a noise property, as set noise does, blended over SECONDS (0 to 600) with EASE (linear, in, out, \
             in-out); a camera shake on a hit is set_noise(\"hit\", \"amount\", 1)",
            "set_noise(\"hit\", \"amount\", 1)",
        ),
        line("noise_names", "noise_names() -> LIST", "every noise block's name, in file order", "print(noise_names())"),
        line(
            "spawn",
            "spawn(TEMPLATE|FILE.piece, VEC|OBJECT) -> OBJECT",
            "a copy of the template object, at a point or at an object; a .piece file (relative to the scene, \
             written as text so the scene loads it) is a new placed piece, named STEM@N in spawn order \
             (door@1, its parts door@1.panel...), and spawn gives its root",
            "spawn(\"coin\", vec(0, 1, 0))",
        ),
        line("destroy", "destroy(OBJECT)", "removes the object (at the end of the step)", "destroy(self)"),
        line(
            "attach",
            "attach(CHILD, PARENT[, BONE])",
            "the child moves with the parent (or with the parent's bone BONE, see bones) from now on",
            "attach(self, find(\"cart\"))",
        ),
        line("detach", "detach(CHILD)", "the child moves on its own again", "detach(self)"),
        line(
            "part",
            "part(OBJECT, PATH) -> OBJECT",
            "a part of a placed or spawned piece by its name in the piece (nested: \"lock.bolt\"); an error \
             if it has none",
            "set(part(self, \"hinge\"), \"turn\", vec(0, 90, 0), 1)",
        ),
        line(
            "emit",
            "emit(EVENT, VALUE...)",
            "sends a custom event to every on_EVENT handler",
            "emit(\"door_opened\", self)",
        ),
        line(
            "run",
            "run(COMMAND)",
            "runs a command line, as a scene part, UI button or bind line does (set camera ..., play-track ...)",
            "run(\"set camera follow fov 40 0.2\")",
        ),
        line(
            "impulse",
            "impulse(OBJECT, VEC)",
            "pushes a physics body: its velocity changes by VEC newton seconds / its mass (it wakes)",
            "impulse(self, vec(0, 50, 0))",
        ),
        line(
            "set_value",
            "set_value(NAME, VALUE)",
            "a named game value (number, text, bool, or a list of those and objects, copied as it is now): UI labels \
             show it as {NAME} (a list: its count, items as {NAME.1}..., a UI repeat draws one row each); it \
             outlives a reload",
            "set_value(\"coins\", 3)",
        ),
        line("value", "value(NAME) -> VALUE", "a named game value, or nil if never set", "print(value(\"coins\"))"),
        line(
            "held",
            "held(KEY) -> BOOL",
            "whether a key or mouse button (named as in bind lines, written as a text here) is down",
            "print(held(\"space\"))",
        ),
        line("pressed", "pressed(KEY) -> BOOL", "whether it went down this step", "print(pressed(\"mouse-left\"))"),
        line(
            "step",
            "step() -> NUMBER",
            "fixed steps since the start, 60 a second (the only clock)",
            "print(step() / 60)",
        ),
        line("random", "random() -> NUMBER", "0 up to (not including) 1, from the world's seed", "print(random())"),
        line(
            "random_int",
            "random_int(FROM, TO) -> NUMBER",
            "a whole number from FROM to TO, both included",
            "print(random_int(1, 6))",
        ),
        line("abs", "abs(N)", "N without its sign", "print(abs(-2))"),
        line("floor", "floor(N)", "the whole number at or below N", "print(floor(2.7))"),
        line("ceil", "ceil(N)", "the whole number at or above N", "print(ceil(2.1))"),
        line("round", "round(N)", "the nearest whole number (halves away from 0)", "print(round(2.5))"),
        line("min", "min(A, B)", "the smaller", "print(min(1, 2))"),
        line("max", "max(A, B)", "the bigger", "print(max(1, 2))"),
        line("clamp", "clamp(N, LOW, HIGH)", "N kept within LOW to HIGH", "print(clamp(5, 0, 1))"),
        line("sqrt", "sqrt(N)", "the square root (N at least 0)", "print(sqrt(9))"),
        line("pow", "pow(A, B)", "A to the power B", "print(pow(2, 10))"),
        line("sin", "sin(RADIANS)", "sine, the same bits on every machine", "print(sin(pi / 2))"),
        line("cos", "cos(RADIANS)", "cosine", "print(cos(0))"),
        line("tan", "tan(RADIANS)", "tangent", "print(tan(0.5))"),
        line("atan2", "atan2(Y, X)", "the angle of the point X, Y in radians", "print(atan2(1, 1))"),
        line("exp", "exp(N)", "e to the power N", "print(exp(1))"),
        line("log", "log(N)", "the natural log (N above 0)", "print(log(10))"),
        line("vec", "vec(X, Y, Z) -> VEC", "a vec; + - with vecs, * / by numbers, .x .y .z", "print(vec(1, 2, 3) * 2)"),
        line("length", "length(VEC)", "how long it is", "print(length(vec(3, 4, 0)))"),
        line(
            "normalize",
            "normalize(VEC) -> VEC",
            "the same direction, length 1 (not for vec(0, 0, 0))",
            "print(normalize(vec(0, 5, 0)))",
        ),
        line("dot", "dot(A, B)", "the dot product of two vecs", "print(dot(vec(1, 0, 0), vec(0, 1, 0)))"),
        line(
            "cross",
            "cross(A, B) -> VEC",
            "the cross product of two vecs",
            "print(cross(vec(1, 0, 0), vec(0, 1, 0)))",
        ),
        line("len", "len(TEXT|LIST|MAP)", "letters in a text, items in a list, keys in a map", "print(len([1, 2]))"),
        line("push", "push(LIST, VALUE)", "adds VALUE at the end", "push([], 1)"),
        line("pop", "pop(LIST) -> VALUE", "removes and gives the last item (nil when empty)", "print(pop([1, 2]))"),
        line(
            "insert",
            "insert(LIST, POSITION, VALUE)",
            "puts VALUE at POSITION (1 to len + 1), moving the rest up",
            "insert([2], 1, 1)",
        ),
        line(
            "remove",
            "remove(LIST, POSITION) | remove(MAP, KEY)",
            "takes an item or key out and gives its value",
            "print(remove({a = 1}, \"a\"))",
        ),
        line("keys", "keys(MAP) -> LIST", "the keys in the order they were added", "print(keys({a = 1, b = 2}))"),
        line(
            "has",
            "has(MAP, KEY) | has(LIST, VALUE)",
            "whether the map has the key, or the list the value",
            "print(has([1, 2], 2))",
        ),
        line("str", "str(VALUE) -> TEXT", "the value as text, as print shows it", "print(str(1.5) .. \"!\")"),
        line("num", "num(TEXT) -> NUMBER", "the number a text holds, or nil", "print(num(\"2.5\"))"),
        line(
            "type",
            "type(VALUE) -> TEXT",
            "nil, bool, number, text, vec, list, map, object or function",
            "print(type([]))",
        ),
    ],
};

const EVENT_NOTES: &str = "
Events: write function on_EVENT(VALUES) and the engine calls it. An object's script gets the events
about its own object, and every scene-wide one (start, step, timer, your own); the scene's script gets
them all. Object events hand the object first, then who caused it (nil: the player, or nothing).
Your own events: emit(\"door_open\", 3) calls every on_door_open(n) (and on event door_open lines).
A scene file's on lines wait for these same events by the same names (lumel help scene), ui and
value_changed excepted.
Order: the scene file's on lines first, then the object's script, then the scene's script (scene-wide
events: the scene's script, then every object's in object order). Unused values may be left off.
Every table reads and writes in one shape: get_T(WHICH, PROPERTY), set_T(WHICH, PROPERTY, VALUE[,
SECONDS[, EASE]]), T_names(); seconds 0 to 3600, eases: linear, in, out, in-out.
";

const PROPERTY_NOTES: &str = "
Object properties (obj.NAME reads one, obj.NAME = V sets it now, set(obj, \"NAME\", V, SECONDS, EASE)
blends it; the scene file's words, with _ for - ; a list holds as many numbers as the line takes)
";

const SETTING_NOTES: &str = "
Settings (get_setting(\"NAME\") reads one, set_setting(\"NAME\", V) changes it, as the UI's own actions do)
";

const TABLE_NOTES: &str = "
Tables (get_T(WHICH, PROPERTY) reads, set_T(WHICH, PROPERTY, VALUE[, SECONDS[, EASE]]) changes, T_names()
lists; WHICH is a sound's handle, a bus's or timer's or track's name, or a UI element's path)
";

const UI_LINE_NOTES: &str =
    "    (and any line a .ui state may hold, with _ for - : color, text_color, width, opacity...;
     set at once, an element's transition line blends it; get_ui reads back what a script set, else nil)
";

const SCENE_PROPERTY_NOTES: &str = "
Scene properties (get_scene(\"NAME\") reads one, set_scene(\"NAME\", V, SECONDS, EASE) sets it; the scene
file's words, with _ for - ; sun_angle is a list [TURN, HEIGHT])
";

/// The whole `lumel help script` text, with the habits and the events.
pub fn text() -> String {
    let sections = [
        &KEYWORDS,
        &NAMES,
        &BUILTIN_HELP,
        &super::saving::HELP,
        &super::world_check::HELP,
        &super::clips::HELP,
        &super::routes::HELP,
        &super::game_api::HELP,
        &super::input_api::HELP,
        &super::draw_api::HELP,
    ];
    let mut out = crate::help::text("Scripts (.script)", NOTES, &sections);
    out.push_str(EVENT_NOTES);
    for (i, event) in SCHEMA.events().into_iter().enumerate() {
        let params: Vec<String> =
            SCHEMA.event(event).unwrap_or_default().iter().map(|p| format!("{} {}", p.name, p.ty.name())).collect();
        let head = format!("on_{event}({})", params.join(", "));
        out.push_str(&format!("  {head:52}  {}\n", crate::game::events::EVENTS[i].meaning));
    }
    out.push_str(PROPERTY_NOTES);
    for p in crate::control::command::ObjectValue::ALL {
        let name = crate::game::schema::script_name(p);
        let ty = crate::game::schema::script_type(p).name();
        let ro = if p.settable() { "" } else { " (read-only)" };
        out.push_str(&format!("  {name:12} {ty:7} {}{ro}\n", p.meaning()));
    }
    out.push_str(SCENE_PROPERTY_NOTES);
    for p in crate::control::command::SceneValue::ALL {
        let ty = crate::game::schema::scene_script_type(p).name();
        out.push_str(&format!("  {:18} {ty:7} {}\n", p.script_name(), p.meaning()));
    }
    out.push_str(SETTING_NOTES);
    for (name, ty, meaning) in crate::game::schema::SETTINGS {
        out.push_str(&format!("  {name:18} {:7} {meaning}\n", ty.name()));
    }
    out.push_str(TABLE_NOTES);
    for table in super::host::Table::ALL {
        out.push_str(&format!("  {}:\n", table.noun()));
        for p in table.props() {
            let how = match (p.set, p.blends) {
                (false, _) => " (read-only)",
                (true, true) => " (blends over SECONDS)",
                (true, false) => "",
            };
            out.push_str(&format!("    {:16} {:7} {}{how}\n", p.name, p.ty.name(), p.meaning));
        }
    }
    out.push_str(UI_LINE_NOTES);
    out.push_str("\nHabits from other languages (check names the fix)\n");
    for (written, fix) in HABITS {
        out.push_str(&format!("  {written:14}  {fix}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::help::{arms, same_words};

    fn keys(section: &Section) -> Vec<&'static str> {
        section.lines.iter().map(|l| l.key).collect()
    }

    #[test]
    fn the_help_lists_every_keyword_and_builtin_the_compiler_knows() {
        same_words("keywords", &keys(&KEYWORDS), &arms(include_str!("lexer.rs"), "keyword"));
        let builtins: Vec<String> = super::super::builtins::BUILTINS.iter().map(|b| b.name.to_string()).collect();
        let helped: Vec<&str> = keys(&BUILTIN_HELP).into_iter().chain(keys(&super::super::saving::HELP)).collect();
        same_words("built-ins", &helped, &builtins);
        let world: Vec<String> = super::super::world::WORLD.iter().map(|b| b.name.to_string()).collect();
        same_words("world built-ins", &keys(&super::super::world_check::HELP), &world);
        let clips: Vec<String> = super::super::clips::CLIPS.iter().map(|b| b.name.to_string()).collect();
        same_words("clip built-ins", &keys(&super::super::clips::HELP), &clips);
        let routes: Vec<String> = super::super::routes::ROUTES.iter().map(|b| b.name.to_string()).collect();
        same_words("route built-ins", &keys(&super::super::routes::HELP), &routes);
        let game: Vec<String> = super::super::game_api::GAME.iter().map(|b| b.name.to_string()).collect();
        same_words("game built-ins", &keys(&super::super::game_api::HELP), &game);
        let input: Vec<String> = super::super::input_api::INPUT.iter().map(|b| b.name.to_string()).collect();
        same_words("key and chance built-ins", &keys(&super::super::input_api::HELP), &input);
        let draw: Vec<String> = super::super::draw_api::DRAW.iter().map(|b| b.name.to_string()).collect();
        same_words("drawing built-ins", &keys(&super::super::draw_api::HELP), &draw);
        let names: Vec<String> = super::super::compiler::NAMES.iter().map(|n| n.to_string()).collect();
        same_words("names", &keys(&NAMES), &names);
    }

    #[test]
    fn every_example_checks_without_an_error() {
        for section in [
            &KEYWORDS,
            &NAMES,
            &BUILTIN_HELP,
            &super::super::saving::HELP,
            &super::super::world_check::HELP,
            &super::super::clips::HELP,
            &super::super::routes::HELP,
            &super::super::game_api::HELP,
            &super::super::input_api::HELP,
            &super::super::draw_api::HELP,
        ] {
            for l in section.lines {
                assert!(l.example.contains(l.key), "{}: the example shows {}", l.example, l.key);
                let source = if l.key == "function" {
                    l.example.to_string()
                } else {
                    format!("function example()\n{}\nend\n", l.example)
                };
                let errors: Vec<_> = super::super::check(&source, &SCHEMA).into_iter().filter(|p| p.error).collect();
                assert!(errors.is_empty(), "{:?}: {errors:?}", l.example);
            }
        }
        let text = text();
        assert!(text.contains("on_touched(object object, other object)") && text.contains("pairs"), "{text}");
        assert!(text.contains("light_color") && text.contains("velocity") && text.contains("on_hit("), "{text}");
        for p in crate::control::command::SceneValue::ALL {
            assert!(text.contains(&format!("  {:18} ", p.script_name())), "{}", p.script_name());
        }
        for table in crate::script::host::Table::ALL {
            for p in table.props() {
                assert!(text.contains(&format!("    {:16} ", p.name)), "{}: {}", table.name(), p.name);
            }
        }
    }
}
