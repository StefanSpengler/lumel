//! Random scripts from a fixed seed: pieces of real syntax glued in random
//! order, and random bytes. None may panic or hang the check, the compiler
//! or the VM (each run has a small budget). Some of them compile and run,
//! which the test counts so it can't pass by never reaching the VM.

use crate::script::fake::FakeWorld;
use crate::script::host::SCHEMA;
use crate::script::math::next_random;
use crate::script::value::Value;
use crate::script::{compile, Host, Script};
use std::rc::Rc;

const PIECES: &[&str] = &[
    "function f(a)",
    "function on_start()",
    "function on_touched(o)",
    "end",
    "if a then",
    "if x < 3 then",
    "else",
    "elseif a then",
    "while a do",
    "for i = 1, 3 do",
    "for i = 3, 1, -1 do",
    "for v in xs do",
    "local x =",
    "local a =",
    "local xs =",
    "x =",
    "a =",
    "xs[1] =",
    "return",
    "return a",
    "break",
    "print(",
    ")",
    "(",
    "[",
    "]",
    "{",
    "}",
    ",",
    "=",
    "x",
    "a",
    "xs",
    "f(x)",
    "f(a)",
    "1",
    "0",
    "-1",
    "2.5",
    "1e308",
    "\"s\"",
    "'t'",
    "+",
    "-",
    "*",
    "/",
    "%",
    "..",
    "==",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "and",
    "or",
    "not",
    "nil",
    "true",
    "false",
    "self",
    "self.at",
    "self.at = vec(1, 2, 3)",
    "vec(1, 2, 3)",
    "[1, 2]",
    "{k = 1}",
    "xs[0]",
    "xs[a]",
    "len(xs)",
    "push(xs, x)",
    "pop(xs)",
    "keys({a = 1})",
    "str(a)",
    "sin(x)",
    "f(f(a))",
    "find(\"door\")",
    "destroy(self)",
    "spawn(\"coin\", self)",
    "emit(\"e\", a)",
    "set(self, \"at\", a, 1)",
    "#",
    "~=",
    ":",
    "+=",
    ";",
    "elif",
    "pairs",
    "math.floor",
    "--",
    "\n",
    "\n",
    "\n",
    ".",
    "x.y",
    "a.b = 1",
    "[[",
    "]]",
    "random()",
    "step()",
    "o.name",
];

fn script(state: &mut u64) -> String {
    let n = (next_random(state) % 60) as usize;
    let mut out = String::new();
    for _ in 0..n {
        out.push_str(PIECES[(next_random(state) % PIECES.len() as u64) as usize]);
        out.push(if next_random(state) % 3 == 0 { '\n' } else { ' ' });
    }
    out
}

fn pick<'a>(state: &mut u64, from: &[&'a str]) -> &'a str {
    from[(next_random(state) % from.len() as u64) as usize]
}

/// A number expression, at most `depth` deep (the parameters and globals
/// may hold anything at run time, so the VM still meets every type).
fn num(state: &mut u64, depth: u32) -> String {
    const LEAVES: &[&str] = &["1", "0", "2.5", "-3", "x", "a", "len(xs)", "xs[1]", "step()", "random()", "self.at.x"];
    if depth == 0 || next_random(state) % 3 == 0 {
        return pick(state, LEAVES).to_string();
    }
    let (p, q) = (num(state, depth - 1), num(state, depth - 1));
    match next_random(state) % 6 {
        0 => format!("-{p}"),
        1 => format!("f({p})"),
        2 => format!("length(vec({p}, 1, {q}))"),
        _ => format!("({p} {} {q})", pick(state, &["+", "-", "*", "/", "%"])),
    }
}

/// A condition.
fn cond(state: &mut u64, depth: u32) -> String {
    let (p, q) = (num(state, depth), num(state, depth));
    match next_random(state) % 5 {
        0 => format!("not ({p} == {q})"),
        1 if depth > 0 => format!("{} and {}", cond(state, depth - 1), cond(state, depth - 1)),
        2 => format!("alive(self) or {p} != {q}"),
        _ => format!("{p} {} {q}", pick(state, &["<", "<=", ">", ">=", "==", "!="])),
    }
}

/// Any expression.
fn expr(state: &mut u64, depth: u32) -> String {
    let p = num(state, depth);
    match next_random(state) % 8 {
        0 => format!("[{p}, {}]", num(state, depth)),
        1 => format!("{{k = {p}}}"),
        2 => cond(state, depth),
        3 => format!("vec({p}, 1, 2)"),
        4 => format!("\"s\" .. {p}"),
        5 => pick(state, &["nil", "xs", "self", "self.at", "find(\"coin\")"]).to_string(),
        _ => p,
    }
}

/// A statement from the grammar.
fn stmt(state: &mut u64, depth: u32) -> String {
    let e = expr(state, 3);
    let (n, c) = (num(state, 2), cond(state, 2));
    let body = |state: &mut u64| if depth == 0 { "print(1)".to_string() } else { stmt(state, depth - 1) };
    match next_random(state) % 12 {
        0 => format!("x = {e}"),
        1 => format!("a = {n}"),
        2 => format!("xs[1] = {e}"),
        3 => format!("if {c} then {} else {} end", body(state), body(state)),
        4 => format!("while {c} do {} break end", body(state)),
        5 => format!("for i = 1, {n} do {} end", body(state)),
        6 => format!("for v in {} do {} end", pick(state, &["xs", "[1, 2]", "{k = 1}", "x"]), body(state)),
        7 => format!("push(xs, {e})"),
        8 => format!("set(self, \"at\", vec({n}, 0, 0), 1)"),
        9 => format!("emit(\"e\", {e})"),
        10 => format!("local y = {e}\nprint(y)"),
        _ => format!("print({e})"),
    }
}

/// A whole program from the grammar, sometimes with a random piece cut in.
fn grammar(state: &mut u64) -> String {
    let mut s = vec!["local x = 1".to_string(), "local a = 2".to_string(), "local xs = [1, 2]".to_string()];
    s.push(format!("function f(a)\n{}\nreturn {}\nend", stmt(state, 2), num(state, 2)));
    s.push(format!("function on_start()\n{}\n{}\nend", stmt(state, 2), stmt(state, 2)));
    s.push(format!("function on_touched(o)\n{}\nend", stmt(state, 2)));
    s.push(stmt(state, 2));
    let mut out = s.join("\n");
    if next_random(state) % 4 == 0 {
        let at = (next_random(state) % out.len() as u64) as usize;
        if out.is_char_boundary(at) {
            out.insert_str(at, pick(state, PIECES));
        }
    }
    out
}

fn bytes(state: &mut u64) -> String {
    let n = (next_random(state) % 80) as usize;
    (0..n).map(|_| (next_random(state) % 128) as u8 as char).collect()
}

/// Runs everything the program has: the top level, then every handler with mixed values.
fn run_all(program: Rc<crate::script::Program>) {
    let mut world = FakeWorld::with(&["door", "coin"]);
    let me = world.find("door");
    let mut s = Script::new(program.clone(), me);
    let _ = s.start(&mut world, 2000);
    let args = [Value::Num(1.0), Value::Nil, Value::list(vec![Value::Num(1.0)]), Value::Obj(me.unwrap())];
    for (event, _) in &program.handlers {
        for a in &args {
            let _ = s.handle(event, std::slice::from_ref(a), &mut world, 2000);
        }
    }
    for f in 0..program.protos.len() as u16 {
        let _ = s.call(f, &args[..1], &mut world, 2000);
    }
}

#[test]
fn random_scripts_never_panic() {
    let mut state = 0x5eed;
    let mut ran = 0;
    for i in 0..20_000 {
        let src = match i % 4 {
            0 | 1 => grammar(&mut state),
            2 => script(&mut state),
            _ => bytes(&mut state),
        };
        let (program, problems) = compile("fuzz.script", &src, &SCHEMA);
        for p in &problems {
            assert!(!p.what.is_empty() && !p.fix.is_empty() && p.line >= 1, "{src:?}: {p:?}");
        }
        if let Some(program) = program {
            ran += 1;
            run_all(Rc::new(program));
        }
    }
    assert!(ran > 5000, "only {ran} random scripts compiled");
}
