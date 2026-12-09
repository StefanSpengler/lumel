//! Game rules in `.script` files: a small language of its own, compiled to
//! bytecode and run on a VM written here. Built for AI agents to write:
//! familiar Lua-like blocks, a static check that names every problem with
//! its line and a fix (including habits from Lua, Luau and Python it
//! doesn't have), and a VM that can't freeze or crash the game: every run
//! has an instruction budget, runtime errors stop only that run, and
//! nothing reads a clock or iterates a hash map, so the same input gives
//! the same run. Scripts reach the world only through the [`host::Host`]
//! and [`host::Schema`] traits. Imports only `help`, and `game::schema`
//! for the game's own names (`host::SCHEMA`); the running game implements
//! [`host::Host`] in `game::script_host`.
//!
//! # The language in brief
//!
//! ```text
//! -- comments start with two dashes
//! local speed = 2                     -- a top-level local is the script's global
//! function on_touched(object, other)  -- a handler: on_ + an event name, its values in order
//!   if not held("space") then          -- other is nil here: the player touched it
//!     set(self, "at", self.at + vec(0, speed, 0), 0.5, "out")
//!   end
//! end
//! function on_hit(object, other, strength)   -- other: the object it hit
//!   if other.name != "wall" then
//!     print("hit " .. other.name)
//!   end
//!   for i = 1, 3 do emit("ding", i) end
//!   for item in [1, 2] do print(item) end
//! end
//! ```
//!
//! - Values: nil, bool, number (f64), text, vec (`vec(x, y, z)`; + - with
//!   vecs, * / by numbers; `.x .y .z`), list `[1, 2]`, map `{a = 1, ["b c"]
//!   = 2}` (keys keep the order they were added), objects (opaque
//!   handles; `.prop` reads and sets a property at once, `set` blends), and
//!   the script's functions as values. No closures, no functions inside
//!   functions: every function is declared at the top level.
//! - **Lists start at 1**, because the numeric `for` includes its last
//!   value: `for i = 1, len(xs) do` visits every item with no `- 1`, and
//!   `xs[len(xs)]` is the last. Position 0 is an error with a fix, so a
//!   Python habit fails loudly instead of reading the wrong item.
//! - Conditions take true, false, nil and objects; a number, text, list or
//!   map is an error ("if count then" would silently mean "not zero" in one
//!   language and "always" in another). `and`/`or` give a value, Lua style,
//!   so `x or 5` works.
//! - Not equal is `!=`; text joins with `..`; `%` takes the floor. Reading
//!   a missing map key gives nil, setting a key to nil removes it.
//! - `self` is the object the script is attached to (nil for a scene's
//!   script); `pi` is a constant. Built-ins are listed by `lumel help script`.
//! - Live reload: [`Script::reload`] runs the new file's top level again.
//!   Its globals start again; state that must survive a reload belongs in
//!   object properties, which live in the world.
//!
//! # How the VM works
//!
//! `lexer` (tokens) → `parser` and `expr` (the tree in `ast`) → `compiler`
//! with `stmt`, `cexpr` and `calls` (checks and compiles in one walk, type
//! rules in `types`, habits in `habits`) → a [`Program`] (`code`: ops on
//! registers) → [`Script`] (`vm`: loading, handlers, reload; `exec`: the
//! loop; `ops`: the slow paths; `builtins`; `math`: deterministic sin, cos,
//! tan, atan2, exp, log, pow and the seeded random; `world`: the tag and
//! question built-ins, `world_check`: what the check learns from them;
//! `routes`: route, reachable and closest_walkable on the walk map).
//! It is a register VM:
//! each function has up to 250 registers on one shared stack, an op is 8
//! bytes, and numbers never allocate. Calls are frames on a list, not Rust
//! recursion, so deep recursion is an error, not a stack overflow; the
//! parser stops at 60 nested blocks, brackets or chained operators, fields
//! and calls (each is a level the compiler recurses into) for the same reason, and
//! nested lists drop without recursion (`value`). `fake` is a test world.
//! `saving` holds the scene and save built-ins and their help lines;
//! `clips` the animation built-ins (clips, bones) and theirs; `game_api`
//! the game around the world's (sound, UI, timers, tracks, score, settings;
//! one [`host::Ask`] or [`host::Query`] each), `input_api` keys and chance,
//! and `draw_api` lines and labels drawn for one step.
//!
//! # How to add a built-in
//!
//! 1. Add a [`builtins::Builtin`] to `BUILTINS` in `builtins.rs`: its name,
//!    argument letters (the check counts and types them from these), return
//!    type and a `run` that checks its own argument types. Charge `ctx.extra`
//!    for work that grows with a value's size.
//! 2. Add its line to `BUILTIN_HELP` in `help.rs` (the help test fails until
//!    the two tables have the same names, and runs the example).
//! 3. If it touches the world, add a method to [`host::Host`] and to
//!    `fake::FakeWorld`, and test it in `tests.rs`.

pub mod builtins;
pub mod clips;
pub mod code;
pub mod draw_api;
pub mod fake;
pub mod game_api;
pub mod help;
pub mod host;
pub mod input_api;
pub mod math;
pub mod routes;
pub mod value;
pub mod vm;
pub mod world;
pub mod world_check;

mod ast;
mod calls;
mod cexpr;
mod compiler;
mod exec;
mod expr;
mod habits;
mod lexer;
mod ops;
mod parser;
mod saving;
mod stmt;
mod types;

#[cfg(test)]
mod tests;

pub use code::Program;
pub use compiler::Compiled;
pub use host::{Host, ObjectId, Schema};
pub use saving::{pieces_spawned, scenes_loaded, SceneLoad};
pub use types::did_you_mean;
pub use value::Value;
pub use vm::{RunError, Script};

/// A problem in a script, like a scene file's: its line, a short stable
/// kind, what is wrong and how to fix it. Errors stop the script from
/// loading; warnings don't.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub line: usize,
    pub kind: &'static str,
    pub what: String,
    pub fix: String,
    pub error: bool,
}

impl Problem {
    pub fn error(line: u32, kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Problem {
        Problem { line: line as usize, kind, what: what.into(), fix: fix.into(), error: true }
    }

    pub fn warning(line: u32, kind: &'static str, what: impl Into<String>, fix: impl Into<String>) -> Problem {
        Problem { error: false, ..Problem::error(line, kind, what, fix) }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "line {}: {} (fix: {})", self.line, self.what, self.fix)
    }
}

/// Every problem kind the check gives (errors and warnings), for the docs
/// and the test that each one is produced.
pub const KINDS: [&str; 35] = [
    "never_equal",
    "unknown_filter",
    "unknown_input",
    "command",
    "taken_value",
    "engine_event",
    "syntax",
    "habit",
    "too_deep",
    "too_big",
    "unknown_name",
    "not_declared",
    "before_local",
    "builtin_name",
    "builtin_value",
    "duplicate_function",
    "duplicate_name",
    "arity",
    "type",
    "condition",
    "unknown_property",
    "read_only",
    "vec_part",
    "index_zero",
    "unknown_ease",
    "handler_args",
    "loop_var",
    "step_zero",
    "nested_function",
    "top_return",
    "break_outside",
    "unknown_event",
    "unreachable",
    "unused_local",
    "redeclared",
];

/// Compiles a script. The program is `None` when any problem is an error;
/// warnings come back either way, sorted by line. `file` names it in runtime errors.
pub fn compile(file: &str, source: &str, schema: &dyn Schema) -> (Option<Program>, Vec<Problem>) {
    let compiled = compile_knowing(file, source, schema, &[]);
    (compiled.program, compiled.problems)
}

/// [`compile`], where `known` are events something else emits (so their
/// handlers aren't unknown); also gives back every event this script emits
/// and every name it sets with `set_value`.
pub fn compile_knowing(file: &str, source: &str, schema: &dyn Schema, known: &[String]) -> Compiled {
    let failed = |p| Compiled {
        program: None,
        problems: vec![p],
        emitted: Vec::new(),
        values_set: Vec::new(),
        tags: Default::default(),
    };
    let tokens = match lexer::lex(source) {
        Ok(t) => t,
        Err(p) => return failed(p),
    };
    let block = match parser::parse(tokens) {
        Ok(b) => b,
        Err(p) => return failed(p),
    };
    compiler::compile(file, &block, schema, known)
}

/// Every problem in a script (`lumel check FILE.script`).
pub fn check(source: &str, schema: &dyn Schema) -> Vec<Problem> {
    compile("check", source, schema).1
}
