//! Runtime errors (each message once, with its line), the budget stopping
//! at the exact instruction, deep recursion, the script staying usable
//! after an error, determinism and live reload.

use super::{fails, program, run, world, BUDGET};
use crate::script::value::Value;
use crate::script::{Host, Script};

/// (script, words in the error, the line it names). `f` takes its values as
/// parameters, so the check can't know their types and the VM must catch them.
const ERRORS: &[(&str, &str, u32)] = &[
    ("function f() f() end\nf()", "calls nested more than 200 deep", 1),
    ("local z = 0\nprint(1 / z)", "division by zero", 2),
    ("local z = 0\nprint(1 % z)", "% by zero", 2),
    ("local big = 1e308\nprint(big * 10)", "too big to keep", 2),
    ("local z = 0\nprint(vec(1, 1, 1) / z)", "division by zero", 2),
    ("local big = 1e308\nprint(vec(big, 0, 0) * 10)", "vec part became too big", 2),
    ("function f(a, b) return a + b end\nf(\"a\", 1)", "can't add a text and a number (join text with ..)", 1),
    ("function f(a, b) return a + b end\nf([], 1)", "can't add a list and a number", 1),
    ("function f(a, b) return a - b end\nf(vec(0, 0, 0), 1)", "can't subtract a vec and a number", 1),
    ("function f(a, b) return a * b end\nf(vec(0, 0, 0), vec(0, 0, 0))", "dot(a, b)", 1),
    ("function f(a, b) return a / b end\nf(1, vec(0, 0, 0))", "can't divide a number and a vec", 1),
    ("function f(a, b) return a % b end\nf(1, \"x\")", "can't take % of a number and a text", 1),
    ("function f(a, b) return a + 1 end\nf(\"a\", 1)", "can't add a text and a number", 1),
    ("function f(a, b) return a .. b end\nf([], 1)", "can't join a list with ..", 1),
    ("function f(a, b) return a < b end\nf(1, \"x\")", "can't compare a number and a text", 1),
    ("function f(a, b)\nwhile a < b do end\nend\nf(1, \"x\")", "can't compare", 2),
    ("function f(a, b)\nif a then end\nend\nf(0, 1)", "a number is not true or false (compare it: if n != 0 then)", 2),
    ("function f(a, b) return not a end\nf(\"x\", 1)", "a text is not true or false", 1),
    ("function f(a, b) return -a end\nf(\"x\", 1)", "can't negate a text", 1),
    ("function f(a, b)\nfor i = 1, a do end\nend\nf(\"x\", 1)", "for needs numbers, got number, text, number", 2),
    ("function f(a, b)\nfor i = 1, 2, a do end\nend\nf(0, 1)", "a for step of 0 never ends", 2),
    ("function f(a, b)\nfor x in a do end\nend\nf(3, 1)", "for ... in goes through a list or map, not a number", 2),
    ("function f(a, b) a() end\nf(1, 2)", "a number can't be called", 1),
    ("function g(x) end\nfunction f(a, b) a() end\nf(g, 2)", "g takes 1 values, got 0", 2),
    ("function f(a, b) return sin(a) end\nf(\"x\", 1)", "sin needs a number as value 1, got text", 1),
    ("function f(a, b) return a.at end\nf(nil, 1)", "can't read .at of nil (find gives nil", 1),
    ("function f(a, b) a.at = 1 end\nf(nil, 1)", "can't set .at of nil", 1),
    ("function f(a, b) return a.x end\nf(3, 1)", "a number has no .x", 1),
    ("function f(a, b) a.x = 1 end\nf(3, 1)", "a number has no .x", 1),
    ("function f(a, b) return a.w end\nf(vec(1, 2, 3), 1)", "a vec has x, y and z, not w", 1),
    ("function f(a, b) a.x = 1 end\nf(vec(1, 2, 3), 1)", "vec's parts can't be set", 1),
    ("function f(a, b) return a[b] end\nf([1], 0)", "position 0 is outside the list of 1 items (lists start at 1)", 1),
    ("function f(a, b) return a[b] end\nf([1], 1.5)", "whole numbers", 1),
    ("function f(a, b) return a[b] end\nf([1], \"x\")", "list positions are numbers, not a text", 1),
    ("function f(a, b) return a[b] end\nf(nil, 1)", "can't look inside nil", 1),
    ("function f(a, b) return a[b] end\nf(\"text\", 1)", "a text can't be indexed", 1),
    ("function f(a, b) return a[b] end\nf({}, [])", "a list can't be a map key", 1),
    ("function f(a, b) a[b] = 1 end\nf([1], 3)", "position 3 is outside the list of 1 items", 1),
    ("function f(a, b) a[b] = 1 end\nf([1], \"x\")", "list positions are numbers", 1),
    ("function f(a, b) a[b] = 1 end\nf(nil, 1)", "can't set inside nil", 1),
    ("function f(a, b) a[b] = 1 end\nf(3, 1)", "a number can't be indexed", 1),
    ("local m = {a = {}}\nprint({[m.a] = 1})", "a map can't be a map key", 2),
    ("function f(a, b) return get(a, b) end\nf(self, \"nope\")", "objects have no property nope", 1),
    ("self.at = vec(0, 0, 0)\nfunction f(a, b) self.at = a end\nf(1, 2)", "at takes a vec, not a number", 2),
    ("destroy(self)\nprint(self.at)", "door was destroyed", 2),
    ("function f(a, b) return held(a) end\nf(\"dance\", 1)", "no key or button called dance", 1),
    ("function f(a, b) run(a) end\nf(\"fly away\", 1)", "fly", 1),
    ("print(spawn(\"ghost\", vec(0, 0, 0)))", "no template called ghost", 1),
    (
        "function f(a, b) return spawn(\"coin\", a) end\nf(1, 2)",
        "spawn needs a vec or an object as value 2, got number",
        1,
    ),
    ("function f(a, b) return find(a) end\nf(1, 2)", "find needs a text as value 1, got number", 1),
    ("function f(a, b) destroy(a) end\nf(nil, 2)", "destroy got nil, not an object", 1),
    ("function f(a, b) destroy(a) end\nf(1, 2)", "destroy needs an object as value 1, got number", 1),
    ("function f(a, b) return length(a) end\nf(1, 2)", "length needs a vec", 1),
    ("function f(a, b) return push(a, 1) end\nf(1, 2)", "push needs a list", 1),
    ("function f(a, b) return sqrt(a) end\nf(-1, 2)", "sqrt of a negative number", 1),
    ("function f(a, b) return log(a) end\nf(0, 2)", "log needs a number above 0", 1),
    ("function f(a, b) return exp(a) end\nf(1000, 2)", "exp gave a number too big to keep", 1),
    ("function f(a, b) return normalize(a) end\nf(vec(0, 0, 0), 2)", "has no direction", 1),
    ("function f(a, b) set(self, \"at\", vec(0, 0, 0), a) end\nf(-1, 2)", "set takes 0 to 3600 seconds", 1),
    ("function f(a, b) set(self, \"at\", vec(0, 0, 0), 1, a) end\nf(\"bounce\", 2)", "no ease called bounce", 1),
    ("function f(a, b) return random_int(a, b) end\nf(2, 1)", "random_int needs whole numbers FROM <= TO", 1),
    ("function f(a, b) return clamp(1, a, b) end\nf(2, 1)", "clamp needs LOW <= HIGH", 1),
    ("function f(a, b) return len(a) end\nf(1, 2)", "len needs a text, list or map as value 1, got number", 1),
    ("function f(a, b) return remove(a, b) end\nf(1, 2)", "remove needs a list or map", 1),
    ("function f(a, b) return keys(a) end\nf(1, 2)", "keys needs a map", 1),
    ("function f(a, b) return has(a, b) end\nf(1, 2)", "has needs a map or list", 1),
    ("function f(a, b) return num(a) end\nf([], 2)", "num needs a text or number", 1),
    ("function f(a, b) insert(a, b, 1) end\nf([], 3)", "position 3 is outside the list of 0 items", 1),
    ("local s = \"ab\"\nfor i = 1, 30 do s = s .. s end", "a text can be at most 1048576 bytes", 2),
];

#[test]
fn every_runtime_error_names_its_line() {
    for (src, words, line) in ERRORS {
        let e = fails(src);
        assert!(e.contains(words), "{src:?}\ngave: {e}\nwanted: {words}");
        assert!(e.starts_with(&format!("test.script:{line}: ")), "{src:?}: {e}");
    }
}

#[test]
fn a_list_stops_growing_at_its_limit() {
    let mut w = world();
    let mut s = Script::new(program("local xs = []\nwhile true do push(xs, 1) end"), None);
    let e = s.start(&mut w, 10_000_000).unwrap_err();
    assert!(e.message.contains("at most 1048576 items"), "{e}");
}

#[test]
fn the_budget_stops_at_the_exact_instruction() {
    // The loop runs forever; the budget stops it, at its line, and says so.
    let mut w = world();
    let mut s = Script::new(program("local n = 0\nwhile true do\nn = n + 1\nend"), None);
    let e = s.start(&mut w, 1000).unwrap_err();
    assert_eq!(s.used(), 1000);
    assert!(e.message.contains("ran over its budget of 1000 instructions"), "{e}");
    assert!(e.line == 2 || e.line == 3, "{e}");
    // A run that needs exactly N instructions passes with N and fails with N - 1.
    let p = program("local n = 0\nfor i = 1, 10 do n = n + i end\nprint(n)");
    let mut s = Script::new(p.clone(), None);
    s.start(&mut w, BUDGET).unwrap();
    let needed = s.used();
    assert!(needed > 20, "{needed}");
    assert!(Script::new(p.clone(), None).start(&mut w, needed).is_ok());
    let mut short = Script::new(p, None);
    assert!(short.start(&mut w, needed - 1).unwrap_err().message.contains("budget"));
    assert_eq!(short.used(), needed - 1);
}

/// Runs `setup` with a big budget, then `f` with `budget`: the error of `f`, if any.
fn after_setup(setup: &str, budget: u64) -> Option<String> {
    let mut w = world();
    let mut s = Script::new(program(setup), None);
    s.start(&mut w, 10_000_000).unwrap();
    let f = s.program().protos.iter().position(|p| p.name == "f").unwrap() as u16;
    s.call(f, &[], &mut w, budget).err().map(|e| e.message)
}

#[test]
fn removing_map_keys_with_nil_costs_budget() {
    // Each removal moves the keys after it; it once cost one instruction, so
    // 2000 removals from a 50000-key map ran for seconds inside a small budget.
    let setup = "local m = {}\nfor i = 1, 50000 do m[i] = i end\nfunction f()\nfor i = 1, 2000 do m[i] = nil end\nend";
    let e = after_setup(setup, 30_000).expect("the budget stops it");
    assert!(e.contains("budget"), "{e}");
    let fields = "local m = {}\nfor i = 1, 50000 do m[str(i)] = i end\nm.a = 1\nfunction f()\nfor i = 1, 2000 do m.a = nil m.a = 1 end\nend";
    assert!(after_setup(fields, 30_000).expect("the budget stops it").contains("budget"));
}

#[test]
fn work_on_long_texts_costs_budget() {
    // len, == and < look at every byte of a text; once one instruction each.
    let text = "local s = \"x\"\nfor i = 1, 16 do s = s .. s end\n";
    for body in ["local n = len(s)", "local same = s == s", "local less = s < s", "local m = {[s] = 1}"] {
        let setup = format!("{text}function f()\nfor i = 1, 1000 do {body} end\nend");
        let e = after_setup(&setup, 20_000).unwrap_or_else(|| panic!("{body}: ran within the budget"));
        assert!(e.contains("budget"), "{body}: {e}");
    }
}

#[test]
fn printing_a_list_inside_itself_stays_small() {
    // 20 copies of itself, 6 deep, once built a text of hundreds of MB however small the budget.
    let setup = "local l = []\nfor i = 1, 20 do push(l, l) end\nfunction f()\nprint(len(str(l)))\nend";
    let mut w = world();
    let mut s = Script::new(program(setup), None);
    s.start(&mut w, BUDGET).unwrap();
    let f = s.program().protos.iter().position(|p| p.name == "f").unwrap() as u16;
    let started = std::time::Instant::now();
    let result = s.call(f, &[], &mut w, 1000);
    assert!(started.elapsed().as_millis() < 200, "{:?}", started.elapsed());
    if result.is_ok() {
        let n: f64 = w.log.last().unwrap().parse().unwrap();
        assert!(n < 2.5e6, "{n}");
    }
    if let Value::List(l) = &s.globals[1] {
        l.0.borrow_mut().clear(); // break the cycle so the test doesn't leak
    }
}

#[test]
fn a_big_builtin_costs_budget_by_its_size() {
    let src = "local m = {}\nfor i = 1, 2000 do m[i] = i end\nfunction f() local n = 0 for k in m do n = n + 1 end return keys(m) end";
    let mut w = world();
    let mut s = Script::new(program(src), None);
    s.start(&mut w, BUDGET).unwrap();
    let f = s.program().protos.iter().position(|p| p.name == "f").unwrap() as u16;
    s.call(f, &[], &mut w, BUDGET).unwrap();
    assert!(s.used() > 2000 * 3 + 2000 / 8, "keys charged for 2000 keys: {}", s.used());
}

#[test]
fn the_script_keeps_working_after_an_error() {
    let src = "local count = 0\nfunction on_touched(who)\ncount = count + 1\nprint(count, who.name)\nend";
    let mut w = world();
    let me = w.find("door");
    let coin = w.find("coin").unwrap();
    let mut s = Script::new(program(src), me);
    s.start(&mut w, BUDGET).unwrap();
    let e = s.handle("touched", &[Value::Num(1.0)], &mut w, BUDGET).unwrap_err();
    assert_eq!((e.line, e.function.as_str()), (4, "on_touched"), "{e}");
    s.handle("touched", &[Value::Obj(coin)], &mut w, BUDGET).unwrap();
    let e = s.handle("touched", &[], &mut w, 3).unwrap_err();
    assert!(e.message.contains("budget"), "{e}");
    s.handle("touched", &[Value::Obj(coin)], &mut w, BUDGET).unwrap();
    assert_eq!(w.text(), "2 coin\n4 coin", "the global kept counting through the errors");
}

#[test]
fn the_same_run_twice_gives_the_same_log() {
    let src = r#"
local xs = []
function on_start()
  for i = 1, 50 do push(xs, sin(i) * random() + atan2(i, 3) + exp(i / 50) + log(i) + tan(i / 7)) end
  local m = {}
  for i = 1, 30 do m[str(random_int(1, 100))] = i end
  print(xs, keys(m))
end
"#;
    let first = run(src);
    for _ in 0..3 {
        assert_eq!(run(src), first);
    }
    assert!(first.len() > 500);
}

#[test]
fn reload_keeps_the_world_and_resets_globals() {
    let mut w = world();
    let me = w.find("door");
    let mut s = Script::new(
        program("local hits = 0\nfunction on_touched(o) hits = hits + 1 self.at = vec(hits, 0, 0) end"),
        me,
    );
    s.start(&mut w, BUDGET).unwrap();
    s.handle("touched", &[Value::Nil], &mut w, BUDGET).unwrap();
    s.handle("touched", &[Value::Nil], &mut w, BUDGET).unwrap();
    let new =
        program("local hits = 0\nprint(\"loaded\", self.at)\nfunction on_touched(o) hits = hits + 10 print(hits) end");
    s.reload(new, &mut w, BUDGET).unwrap();
    s.handle("touched", &[Value::Nil], &mut w, BUDGET).unwrap();
    let log = w.text();
    assert!(log.ends_with("loaded vec(2, 0, 0)\n10"), "the object kept its property, hits started again: {log}");
    // A reload whose top level fails leaves a script that still runs handlers.
    let broken = program("local x = 1\nfunction on_touched(o) print(\"new\") end\nprint(1 / (x - 1))");
    assert!(s.reload(broken, &mut w, BUDGET).is_err());
    s.handle("touched", &[Value::Nil], &mut w, BUDGET).unwrap();
    assert!(w.text().ends_with("new"));
}

/// 1,000 nodes each holding their parent, the parent holding them: cycles,
/// fewer than a collection waits for (4,096 noted lists and maps).
const TREE: &str = "local root = {children = []}\nfor i = 1, 1000 do\n  local node = {parent = root}\n  push(root.children, node)\nend\n";

#[test]
fn a_dropped_or_reloaded_scripts_cycles_go_at_the_next_call_however_few() {
    use crate::script::value::{collect_cycles, live_lists_and_maps};
    collect_cycles();
    let base = live_lists_and_maps();
    let mut w = world();
    let mut tree = Script::new(program(TREE), None);
    tree.start(&mut w, BUDGET).unwrap();
    assert_eq!(live_lists_and_maps(), base + 1002, "the root, its children list and 1,000 nodes");
    // Dropped (its object went): the next call of any script collects, though it makes no lists.
    drop(tree);
    let mut flat = Script::new(program("function f() return 1 end"), None);
    flat.start(&mut w, BUDGET).unwrap();
    assert_eq!(live_lists_and_maps(), base, "freed at the next call");
    // Reloaded: the new top level's run ends with the old globals' cycles freed.
    let mut s = Script::new(program(TREE), None);
    s.start(&mut w, BUDGET).unwrap();
    assert_eq!(live_lists_and_maps(), base + 1002);
    s.reload(program("local flat = [1, 2, 3]"), &mut w, BUDGET).unwrap();
    assert_eq!(live_lists_and_maps(), base, "freed as the reload ends");
}
