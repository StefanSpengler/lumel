//! The script tests: golden programs (`golden.rs`), every check problem
//! (`problems.rs`), every runtime error, the budget, determinism and reload
//! (`runtime.rs`), and the fuzz test (`fuzz.rs`). All run against the fake world.

use super::fake::FakeWorld;
use super::host::SCHEMA;
use super::*;
use std::rc::Rc;

mod fuzz;
mod game_api;
mod golden;
mod problems;
mod runtime;

pub(super) const BUDGET: u64 = 100_000;

/// Compiles (panicking with the problems if any is an error).
pub(super) fn program(source: &str) -> Rc<Program> {
    let (program, problems) = compile("test.script", source, &SCHEMA);
    Rc::new(program.unwrap_or_else(|| panic!("{problems:#?}")))
}

/// A world with a door (the script's self), a coin and the player.
pub(super) fn world() -> FakeWorld {
    FakeWorld::with(&["door", "coin", "player"])
}

/// Runs the top level and then `on_start` in `world`; the first error as text.
pub(super) fn run_in(world: &mut FakeWorld, source: &str) -> Result<String, String> {
    let me = world.find("door");
    let mut script = Script::new(program(source), me);
    script.start(world, BUDGET).map_err(|e| e.to_string())?;
    script.handle("start", &[], world, BUDGET).map_err(|e| e.to_string())?;
    Ok(world.text())
}

/// Runs a script that must not fail; its log.
pub(super) fn run(source: &str) -> String {
    run_in(&mut world(), source).unwrap_or_else(|e| panic!("{e}"))
}

/// Runs a script that must fail at run time; the error.
pub(super) fn fails(source: &str) -> String {
    match run_in(&mut world(), source) {
        Ok(log) => panic!("ran without an error:\n{source}\nlog:\n{log}"),
        Err(e) => e,
    }
}
