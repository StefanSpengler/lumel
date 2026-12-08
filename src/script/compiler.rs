//! The parsed script into a [`Program`], checking it in the same walk
//! (statements in `stmt.rs`, expressions in `cexpr.rs`, type rules and
//! "did you mean" in `types.rs`). A pre-pass collects the top level's
//! functions and `local`s first, so functions may call ones declared
//! later and use any top-level local; top-level code may only use a local
//! below its line. Every problem gets its line; any error means no program.

use super::ast::{Block, StmtKind};
use super::code::{Op, Program, Proto, Reg};
use super::host::{Schema, Type};
use super::value::Value;
use super::Problem;
use std::collections::HashMap;

/// Registers a function may use (the VM addresses them with a byte).
pub const MAX_REGS: usize = 250;
/// Names the language defines that are not functions.
pub const NAMES: [&str; 2] = ["self", "pi"];

pub struct Local {
    pub name: String,
    pub reg: Reg,
    pub depth: usize,
    pub ty: Type,
    pub line: u32,
    pub used: bool,
    /// A for loop's name: setting it would not change the loop.
    pub loop_var: bool,
}

pub struct Global {
    pub name: String,
    pub line: u32,
    pub ty: Type,
    /// Its `local` line has run (top-level code may use it below that line).
    pub declared: bool,
}

pub struct Signature {
    pub name: String,
    pub params: Vec<String>,
    pub line: u32,
}

/// The function being compiled.
#[derive(Default)]
pub struct FnState {
    pub code: Vec<Op>,
    pub lines: Vec<u32>,
    pub locals: Vec<Local>,
    pub depth: usize,
    pub next_reg: usize,
    pub max_reg: usize,
    /// Per enclosing loop, the jumps a `break` left to patch.
    pub loops: Vec<Vec<usize>>,
    pub is_main: bool,
}

pub struct Compiler<'s> {
    pub schema: &'s dyn Schema,
    pub problems: Vec<Problem>,
    pub consts: Vec<Value>,
    const_index: HashMap<(u8, String), u16>,
    pub globals: Vec<Global>,
    pub functions: Vec<Signature>,
    pub f: FnState,
    pub line: u32,
    /// Event names the script emits (a handler for one is no typo).
    pub emitted: Vec<String>,
    /// Names `set_value` sets, written as texts (what a UI's `{NAME}` shows).
    pub values_set: Vec<String>,
    /// Keys `held` and `pressed` name as texts (lowercase).
    pub inputs: Vec<String>,
    /// Tag names written as texts (`world_check.rs`).
    pub tags: super::world_check::TagUse,
    too_big: bool,
}

impl<'s> Compiler<'s> {
    pub fn error(&mut self, line: u32, kind: &'static str, what: impl Into<String>, fix: impl Into<String>) {
        self.problems.push(Problem::error(line, kind, what, fix));
    }

    pub fn warn(&mut self, line: u32, kind: &'static str, what: impl Into<String>, fix: impl Into<String>) {
        self.problems.push(Problem::warning(line, kind, what, fix));
    }

    pub fn emit(&mut self, op: Op) -> usize {
        self.f.code.push(op);
        self.f.lines.push(self.line);
        self.f.code.len() - 1
    }

    pub fn here(&self) -> u32 {
        self.f.code.len() as u32
    }

    /// Points the jump at `at` to the next op.
    pub fn patch(&mut self, at: usize) {
        let to = self.here();
        self.f.code[at] = match self.f.code[at] {
            Op::Jump(_) => Op::Jump(to),
            Op::JumpIfNot(r, _) => Op::JumpIfNot(r, to),
            Op::JumpIf(r, _) => Op::JumpIf(r, to),
            Op::JumpIfValue(r, _) => Op::JumpIfValue(r, to),
            Op::JumpIfNotValue(r, _) => Op::JumpIfNotValue(r, to),
            Op::JumpNotLt(a, b, _) => Op::JumpNotLt(a, b, to),
            Op::JumpNotLe(a, b, _) => Op::JumpNotLe(a, b, to),
            Op::ForPrep(r, _) => Op::ForPrep(r, to),
            Op::IterNext(r, _) => Op::IterNext(r, to),
            other => other,
        };
    }

    /// A fresh register above every live one.
    pub fn temp(&mut self) -> Reg {
        if self.f.next_reg >= MAX_REGS {
            if !self.too_big {
                self.too_big = true;
                let line = self.line;
                self.error(
                    line,
                    "too_big",
                    "this function needs more than 250 values at once",
                    "split it into smaller functions",
                );
            }
            return (MAX_REGS - 1) as Reg;
        }
        let r = self.f.next_reg;
        self.f.next_reg += 1;
        self.f.max_reg = self.f.max_reg.max(self.f.next_reg);
        r as Reg
    }

    /// Whether `r` holds a local (so a multi-step write must go through a temporary).
    pub fn is_local(&self, r: Reg) -> bool {
        self.f.locals.iter().any(|l| l.reg == r)
    }

    pub fn constant(&mut self, value: Value) -> u16 {
        let key = match &value {
            Value::Num(n) => (0, n.to_bits().to_string()),
            Value::Str(s) => (1, s.to_string()),
            _ => unreachable!("only numbers and texts are constants"),
        };
        if let Some(&i) = self.const_index.get(&key) {
            return i;
        }
        if self.consts.len() >= u16::MAX as usize {
            let line = self.line;
            self.error(line, "too_big", "more than 65535 different numbers and texts", "split the script");
            return 0;
        }
        self.consts.push(value);
        let i = (self.consts.len() - 1) as u16;
        self.const_index.insert(key, i);
        i
    }

    pub fn global(&self, name: &str) -> Option<usize> {
        self.globals.iter().position(|g| g.name == name)
    }

    pub fn function(&self, name: &str) -> Option<usize> {
        self.functions.iter().position(|f| f.name == name)
    }

    /// The innermost local called `name`, by its index in `f.locals`.
    pub fn local(&self, name: &str) -> Option<usize> {
        self.f.locals.iter().rposition(|l| l.name == name)
    }

    /// Opens a scope; `close_scope` drops its locals and frees their registers.
    pub fn open_scope(&mut self) -> usize {
        self.f.depth += 1;
        self.f.next_reg
    }

    pub fn close_scope(&mut self, saved_reg: usize) {
        while self.f.locals.last().is_some_and(|l| l.depth == self.f.depth) {
            let local = self.f.locals.pop().expect("checked above");
            if !local.used && !local.loop_var && !local.name.starts_with('_') {
                self.warn(
                    local.line,
                    "unused_local",
                    format!("local {} is never used", local.name),
                    "remove it, or start its name with _ to keep it",
                );
            }
        }
        self.f.depth -= 1;
        self.f.next_reg = saved_reg;
    }

    fn finish_function(&mut self, name: &str, params: usize, line: u32) -> Proto {
        self.emit(Op::ReturnNil);
        let f = std::mem::take(&mut self.f);
        Proto {
            name: name.to_string(),
            params: params as u8,
            regs: f.max_reg.max(1) as u8,
            code: f.code,
            lines: f.lines,
            line,
        }
    }
}

/// What compiling a script gives.
pub struct Compiled {
    /// `None` when any problem is an error.
    pub program: Option<Program>,
    /// Sorted by line.
    pub problems: Vec<Problem>,
    /// Every event name it emits as a text (plus the `known` it was given).
    pub emitted: Vec<String>,
    /// Every name it gives `set_value` as a text.
    pub values_set: Vec<String>,
    /// Tag names it sets and uses as texts.
    pub tags: super::world_check::TagUse,
}

/// Compiles a parsed script. `known` are events something else emits (the
/// scene's other scripts), so handlers for them aren't unknown.
pub fn compile(file: &str, block: &Block, schema: &dyn Schema, known: &[String]) -> Compiled {
    let mut c = Compiler {
        schema,
        problems: Vec::new(),
        consts: Vec::new(),
        const_index: HashMap::new(),
        globals: vec![Global { name: "self".into(), line: 0, ty: Type::Object, declared: true }],
        functions: Vec::new(),
        f: FnState::default(),
        line: 1,
        emitted: known.to_vec(),
        values_set: Vec::new(),
        inputs: Vec::new(),
        tags: Default::default(),
        too_big: false,
    };
    c.prepass(block);
    let mut protos = Vec::new();
    for stmt in block {
        if let StmtKind::Function { name, params, body } = &stmt.kind {
            if c.function(name).is_some_and(|i| c.functions[i].line == stmt.line) {
                c.line = stmt.line;
                c.function_body(name, params, body);
                protos.push(c.finish_function(name, params.len(), stmt.line));
            }
        }
    }
    c.f = FnState { is_main: true, ..FnState::default() };
    c.line = 1;
    c.block(block);
    let main = c.finish_function("the top level", 0, 1);
    protos.push(main);
    c.check_handlers();
    let mut problems = std::mem::take(&mut c.problems);
    problems.sort_by_key(|p| p.line);
    let (emitted, values_set) = (std::mem::take(&mut c.emitted), std::mem::take(&mut c.values_set));
    let tags = std::mem::take(&mut c.tags);
    if problems.iter().any(|p| p.error) {
        return Compiled { program: None, problems, emitted, values_set, tags };
    }
    let mut handlers: Vec<(String, u16)> = c
        .functions
        .iter()
        .enumerate()
        .filter_map(|(i, f)| f.name.strip_prefix("on_").map(|e| (e.to_string(), i as u16)))
        .collect();
    handlers.sort();
    let mut inputs = std::mem::take(&mut c.inputs);
    inputs.sort();
    inputs.dedup();
    let program = Program {
        inputs,
        file: file.to_string(),
        protos,
        consts: c.consts,
        globals: c.globals.into_iter().map(|g| g.name).collect(),
        handlers,
    };
    Compiled { program: Some(program), problems, emitted, values_set, tags }
}
