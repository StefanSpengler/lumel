//! Every problem the check gives, once: its kind, its line and words from
//! its message and fix. A test proves every kind in `KINDS` is covered.

use crate::script::host::SCHEMA;
use crate::script::{check, KINDS};

/// (script, kind, line, words in what, words in fix).
const CASES: &[(&str, &str, usize, &str, &str)] = &[
    ("if x = 1 then end", "syntax", 1, "compare with ==", "=="),
    ("function f()\nif true then\nprint(1)\n", "syntax", 4, "the if on line 2 has no end", "end"),
    ("local x = 1\nx", "syntax", 2, "does nothing", "calls a function"),
    ("print \"hi\"", "syntax", 1, "calls need brackets", "f(\"text\")"),
    ("local a, b = 1, 2", "syntax", 1, "one name per local", "own line"),
    ("function f() return 1, 2 end", "syntax", 1, "one value", "[a, b]"),
    ("for k, v in pairs(m) do end", "syntax", 1, "one name", "map[key]"),
    ("local xs = {1, 2}", "syntax", 1, "needs a key", "[1, 2, 3]"),
    ("local f = function() end", "syntax", 1, "inside expressions", "top level"),
    ("end", "syntax", 1, "closes nothing", "remove"),
    ("local x = )", "syntax", 1, "expected a value", "a value is"),
    ("local x = 'open", "syntax", 1, "no closing quote", "same quote"),
    ("if a ~= b then end", "habit", 1, "'~='", "!="),
    ("print(#xs)", "habit", 1, "'#'", "len(x)"),
    ("local x = 1\nx += 1", "habit", 2, "'+='", "x = x + 1"),
    ("for x in pairs({}) do end", "habit", 1, "pairs", "for key in map"),
    ("print(math.floor(1.5))", "habit", 1, "math", "floor(x)"),
    ("local m = {}\nm:go()", "habit", 2, "':'", "f(obj, x)"),
    ("if true then\nprint(1)\nelif false then end", "habit", 3, "elif", "elseif"),
    ("while true do\ncontinue\nend", "habit", 2, "continue", "inside an if"),
    ("print(None)", "habit", 1, "None", "nil"),
    ("local x: number = 1", "habit", 1, "type annotations", "local x = 1"),
    ("--[[ block\n]]", "habit", 1, "--[[", "each line"),
    ("x = 1 && 2", "habit", 1, "'&&'", "and"),
    ("if x:\n", "habit", 1, "':'", "then"),
    ("print(setmetatable({}, {}))", "habit", 1, "setmetatable", "no metatables"),
    ("local x = ((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((1))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))))", "too_deep", 1, "nest more than 60", "own function"),
    ("print([TOO_MANY])", "too_big", 1, "more than 200 items", "push"),
    ("local score = 1\nprint(scroe)", "unknown_name", 2, "unknown name scroe (did you mean score?)", "local scroe"),
    ("local score = 1\nscroe = 2", "not_declared", 2, "scroe is not declared (did you mean score?)", "local scroe"),
    ("print(x)\nlocal x = 1", "before_local", 1, "used before its local on line 2", "above"),
    ("local len = 1", "builtin_name", 1, "len is a built-in name", "another name"),
    ("print(raycast(vec(0, 0, 0), vec(0, 0, 1), 5,\n{tag = [\"x\"]}))", "unknown_filter", 2, "no key tag (did you mean tags?)", "without"),
    ("local f = sin", "builtin_value", 1, "can only be called", "sin(...)"),
    ("function f() end\nfunction f() end", "duplicate_function", 2, "already declared on line 1", "rename"),
    ("local f = 1\nfunction f() end", "duplicate_name", 1, "also a function (line 2)", "rename"),
    ("print(sin(1, 2))", "arity", 1, "sin takes 1 value, got 2", "help"),
    ("function f(a, b) end\nf(1)", "arity", 2, "f takes 2 values, got 1", "f(a, b)"),
    ("print(random(1, 6))", "arity", 1, "random takes 0 values, got 2", "random_int(1, 6)"),
    ("print(\"score \" + 1)", "type", 1, "can't add a text and a number", ".."),
    ("print(sin(\"x\"))", "type", 1, "sin needs a number as value 1, not a text", "help"),
    ("for i in 10 do end", "type", 1, "list or map, not a number", "for i = 1, n"),
    ("self.at = 1", "type", 1, "at takes a vec, not a number", "give at a vec"),
    ("set(self, \"color\", true)", "type", 1, "color takes a vec, not a bool", "give color a vec"),
    ("if 1 then end", "condition", 1, "a number is not true or false", "if n != 0"),
    ("print(not [])", "condition", 1, "not needs true or false, not a list", "len(x) > 0"),
    ("self.colr = vec(1, 0, 0)", "unknown_property", 1, "no property colr (did you mean color?)", "properties: name, at"),
    ("print(get(self, \"siz\"))", "unknown_property", 1, "no property siz (did you mean size?)", "properties"),
    ("self.name = \"x\"", "read_only", 1, "name can be read but not set", "engine"),
    ("local v = vec(1, 2, 3)\nv.x = 2", "vec_part", 2, "can't be set one by one", "vec(1, v.y, v.z)"),
    ("print(self.at.w)", "vec_part", 1, "x, y and z, not w", "v.x"),
    ("local xs = [1]\nprint(xs[0])", "index_zero", 2, "start at 1", "list[1]"),
    ("set(self, \"at\", vec(0, 0, 0), 1, \"bounce\")", "unknown_ease", 1, "no ease called bounce", "eases: linear"),
    ("set(self, \"visible\", false, 0.5)", "type", 1, "changes at once", "drop the seconds"),
    ("function on_touched(other) end", "handler_args", 1, "value 1 is object, not other", "on_touched(object, other)"),
    (
        "function on_touched(a, b, c) end",
        "handler_args",
        1,
        "on_touched gets 2 values (object, other), not 3",
        "on_touched(object, other)",
    ),
    ("for i = 1, 3 do\ni = 5\nend", "loop_var", 2, "doesn't change the loop", "while"),
    ("for i = 1, 3, 0 do end", "step_zero", 1, "never ends", "above or below 0"),
    ("if true then\nfunction f() end\nend", "nested_function", 2, "inside another block", "top level"),
    ("return 1", "top_return", 1, "inside a function", "remove"),
    ("break", "break_outside", 1, "outside a loop", "while or for"),
    ("function on_tuched(o) end", "unknown_event", 1, "no event called tuched (did you mean touched?)", "emit(\"tuched\")"),
    ("function f()\nreturn 1\nprint(2)\nend", "unreachable", 3, "never runs", "remove"),
    ("function f()\nlocal x = 1\nend", "unused_local", 2, "never used", "_"),
    ("function f()\nlocal x = 1\nlocal x = 2\nprint(x)\nend", "redeclared", 3, "already declared on line 2", "drop the local"),
    ("print(held(\"spcae\"))", "unknown_input", 1, "no key or button called spcae (did you mean space?)", "bind lines"),
    ("run(\"set camera\")", "command", 1, "run(\"set camera\")", ""),
    ("set_value(\"time\", 3)", "taken_value", 1, "{time} is already the UI's own value", "time_left"),
    ("emit(\"start\")", "engine_event", 1, "start is the engine's own event", "my_start"),
    ("print(1 == \"1\")", "never_equal", 1, "always false", "same type"),
];

fn source(case: &str) -> String {
    let items: Vec<String> = (0..201).map(|i| i.to_string()).collect();
    case.replace("TOO_MANY", &items.join(", "))
}

#[test]
fn every_problem_reads_with_its_line_and_fix() {
    for (src, kind, line, what, fix) in CASES {
        let problems = check(&source(src), &SCHEMA);
        let found = problems.iter().find(|p| p.kind == *kind);
        let p = found.unwrap_or_else(|| panic!("{src:?}: no {kind} in {problems:#?}"));
        assert_eq!(p.line, *line, "{src:?}: {p:?}");
        assert!(p.what.contains(what), "{src:?}: what {:?} lacks {what:?}", p.what);
        assert!(p.fix.contains(fix), "{src:?}: fix {:?} lacks {fix:?}", p.fix);
        let warning = matches!(*kind, "unknown_event" | "unreachable" | "unused_local" | "redeclared" | "never_equal");
        assert_eq!(p.error, !warning, "{src:?}: error or warning");
    }
    for kind in KINDS {
        assert!(CASES.iter().any(|c| c.1 == kind), "no case gives {kind}");
    }
    assert!(CASES.iter().all(|c| KINDS.contains(&c.1)), "every case's kind is in KINDS");
}

#[test]
fn long_chains_are_too_deep_not_a_crash() {
    // Each link is a level of the tree the compiler recurses into; 5000 of
    // them overflowed the stack before chains counted towards the depth.
    let sums = format!("local x = 1{}", "+1".repeat(5000));
    let fields = format!("local m = {{}}\nlocal x = m{}", ".a".repeat(5000));
    let calls = format!("function f(x) return f end\nlocal x = f{}", "(1)".repeat(5000));
    for src in [sums, fields, calls] {
        let problems = check(&src, &SCHEMA);
        assert!(problems.iter().any(|p| p.kind == "too_deep"), "{problems:?}");
    }
    let fine = format!("print(1{})", "+1".repeat(50));
    assert!(check(&fine, &SCHEMA).is_empty(), "a chain of 50 is fine");
}

#[test]
fn a_function_with_too_many_values_is_too_big() {
    let locals: String = (0..251).map(|i| format!("local v{i} = {i}\nprint(v{i})\n")).collect();
    let problems = check(&format!("function f()\n{locals}end"), &SCHEMA);
    assert!(problems.iter().any(|p| p.kind == "too_big" && p.what.contains("250")), "{problems:?}");
}

#[test]
fn warnings_still_compile_and_custom_events_are_no_typo() {
    let src = "function on_door_opened(by) print(by) end\nfunction on_start() emit(\"door_opened\", 1) end";
    assert!(check(src, &SCHEMA).is_empty(), "{:?}", check(src, &SCHEMA));
    let (program, problems) = crate::script::compile("w", "function f()\nlocal unused = 1\nend", &SCHEMA);
    assert!(program.is_some() && problems.len() == 1 && !problems[0].error);
}

#[test]
fn functions_see_every_top_level_local_and_function() {
    let src = "function a() return b() + later end\nfunction b() return 1 end\nlocal later = 2\nprint(a())";
    assert!(check(src, &SCHEMA).is_empty(), "{:?}", check(src, &SCHEMA));
}
