//! A loaded script: its program, its globals, its random state and the
//! VM's register stack. [`Script::start`] runs the top level,
//! [`Script::handle`] runs one handler, [`Script::reload`] swaps in a new
//! program (globals start again; the world, and so every object property,
//! stays). Each run gets an instruction budget; going over it, a runtime
//! error or calls nested deeper than [`MAX_CALLS`] stop that run with a
//! [`RunError`] naming file:line and the function, and the script stays
//! usable for the next run. Nothing here panics on any program the
//! compiler produced.

use super::code::Program;
use super::host::{Host, ObjectId};
use super::value::Value;
use std::rc::Rc;

/// Calls nested inside each other at most.
pub const MAX_CALLS: usize = 200;

/// Why a run stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct RunError {
    pub file: String,
    pub line: u32,
    /// The function it was in ("the top level" for the file's own lines).
    pub function: String,
    pub message: String,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}:{}: {} (in {})", self.file, self.line, self.message, self.function)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub proto: u16,
    pub pc: u32,
    /// The stack index of the frame's register 0.
    pub base: u32,
    /// Where the return value goes.
    pub ret: u32,
}

pub struct Script {
    pub(super) program: Rc<Program>,
    pub(super) globals: Vec<Value>,
    pub(super) rng: u64,
    pub(super) stack: Vec<Value>,
    pub(super) frames: Vec<Frame>,
    pub(super) names: Vec<String>,
    pub(super) budget: u64,
    me: Option<ObjectId>,
    used: u64,
}

impl Script {
    /// A script attached to `me` (an object) or to the scene (`None`). Call
    /// [`Script::start`] to run its top level.
    pub fn new(program: Rc<Program>, me: Option<ObjectId>) -> Script {
        let mut script = Script {
            program: program.clone(),
            globals: Vec::new(),
            rng: 0,
            stack: Vec::new(),
            frames: Vec::new(),
            names: Vec::new(),
            budget: 0,
            me,
            used: 0,
        };
        script.reset(program);
        script
    }

    fn reset(&mut self, program: Rc<Program>) {
        self.names = program.function_names();
        self.globals = vec![Value::Nil; program.globals.len()];
        self.globals[0] = self.me.map_or(Value::Nil, Value::Obj);
        self.program = program;
        self.stack.clear();
        self.frames.clear();
    }

    pub fn program(&self) -> &Rc<Program> {
        &self.program
    }

    /// Instructions the last run used (its budget, when it ran over).
    pub fn used(&self) -> u64 {
        self.used
    }

    /// Runs the top level: seeds `random` from the host and sets the globals.
    pub fn start(&mut self, host: &mut dyn Host, budget: u64) -> Result<(), RunError> {
        self.rng = host.seed();
        let main = self.program.main();
        self.run(main, &[], host, budget).map(|_| ())
    }

    /// Replaces the program, keeping the object it is attached to: globals
    /// and `random` start again and the new top level runs. State that must
    /// survive a reload lives in object properties (the world keeps them).
    pub fn reload(&mut self, program: Rc<Program>, host: &mut dyn Host, budget: u64) -> Result<(), RunError> {
        self.reset(program);
        // The old globals are gone: the new top level's run ends with a collection.
        super::value::collect_soon();
        self.start(host, budget)
    }

    /// Whether the script has `on_EVENT`.
    pub fn handles(&self, event: &str) -> bool {
        self.program.handler(event).is_some()
    }

    /// Runs `on_EVENT` with `args` (extra ones are dropped, missing ones are
    /// nil); `Ok(false)` when the script has no such handler.
    pub fn handle(&mut self, event: &str, args: &[Value], host: &mut dyn Host, budget: u64) -> Result<bool, RunError> {
        match self.program.handler(event) {
            Some(f) => self.run(f, args, host, budget).map(|_| true),
            None => Ok(false),
        }
    }

    /// Calls the script's function `f` (an index from [`Program::handler`]).
    pub fn call(&mut self, f: u16, args: &[Value], host: &mut dyn Host, budget: u64) -> Result<Value, RunError> {
        self.run(f, args, host, budget)
    }

    fn run(&mut self, f: u16, args: &[Value], host: &mut dyn Host, budget: u64) -> Result<Value, RunError> {
        let program = self.program.clone();
        let Some(proto) = program.protos.get(f as usize) else {
            return Err(RunError {
                file: program.file.clone(),
                line: 0,
                function: "?".into(),
                message: format!("no function {f}"),
            });
        };
        self.stack.clear();
        self.stack.resize(proto.regs as usize, Value::Nil);
        for (i, a) in args.iter().take(proto.params as usize).enumerate() {
            self.stack[i] = a.clone();
        }
        self.frames.clear();
        self.frames.push(Frame { proto: f, pc: 0, base: 0, ret: 0 });
        self.budget = budget;
        let mut left = budget;
        let result = self.exec(&program, host, &mut left);
        self.used = budget - left;
        let out = result.map_err(|message| {
            let frame = self.frames.last().copied().unwrap_or(Frame { proto: f, pc: 0, base: 0, ret: 0 });
            let p = &program.protos[frame.proto as usize];
            let line = p.lines.get((frame.pc as usize).saturating_sub(1)).copied().unwrap_or(p.line);
            RunError { file: program.file.clone(), line, function: p.name.clone(), message }
        });
        self.frames.clear();
        self.stack.clear();
        // Between calls: lists and maps only a cycle holds are freed (`value::collect_cycles`).
        super::value::collect_cycles_if_due();
        out
    }
}

impl Drop for Script {
    /// Its globals may have held cycles: the next call anywhere collects
    /// (a scene's scripts dropping together collect at once: `game::scripts`).
    fn drop(&mut self) {
        super::value::collect_soon();
    }
}
