//! The bytecode: a compiled [`Program`] is a list of functions ([`Proto`]),
//! each a list of [`Op`]s on its own registers, plus the constants and the
//! names of the script's globals. Registers are numbered from the
//! function's frame base: the parameters first, then locals, then
//! temporaries. A call puts its arguments in consecutive registers from
//! `base`; the result lands in `base`. An `Op` is 8 bytes.

use super::value::Value;

pub type Reg = u8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Nil(Reg),
    Bool(Reg, bool),
    Const(Reg, u16),
    Move(Reg, Reg),
    GetGlobal(Reg, u16),
    SetGlobal(u16, Reg),
    /// The script's function `u16` as a value.
    Func(Reg, u16),
    Add(Reg, Reg, Reg),
    Sub(Reg, Reg, Reg),
    Mul(Reg, Reg, Reg),
    Div(Reg, Reg, Reg),
    Mod(Reg, Reg, Reg),
    Concat(Reg, Reg, Reg),
    Eq(Reg, Reg, Reg),
    Ne(Reg, Reg, Reg),
    Lt(Reg, Reg, Reg),
    Le(Reg, Reg, Reg),
    Neg(Reg, Reg),
    Not(Reg, Reg),
    /// `a = b + constant` (a number), the common `i = i + 1`.
    AddK(Reg, Reg, u16),
    Jump(u32),
    /// Jump when the register is false or nil (other values: see `vm::truth`).
    JumpIfNot(Reg, u32),
    JumpIf(Reg, u32),
    /// Jump unless `a < b` (`a <= b` for `JumpNotLe`): a whole `while i < n do` test.
    JumpNotLt(Reg, Reg, u32),
    JumpNotLe(Reg, Reg, u32),
    /// Like `JumpIf` but for `and`/`or`: any value but false and nil counts as true.
    JumpIfValue(Reg, u32),
    JumpIfNotValue(Reg, u32),
    /// Numeric for: registers a, a+1, a+2 hold counter, limit, step; a+3 is
    /// the loop's name. Checks them and jumps past the loop if it runs no times.
    ForPrep(Reg, u32),
    /// Adds the step and jumps back to the body while within the limit.
    ForLoop(Reg, u32),
    /// For-in: a holds the list or map, a+1 the position, a+2 the loop's name.
    IterPrep(Reg),
    /// The next item into a+2, or jump past the loop when there is none.
    IterNext(Reg, u32),
    /// Calls the script's function `u16` with `argc` arguments from `base`.
    Call(u16, Reg, u8),
    /// Calls the function value in `base` with the arguments after it.
    CallValue(Reg, u8),
    /// Calls the built-in `u16` with `argc` arguments from `base`.
    Builtin(u16, Reg, u8),
    Return(Reg),
    ReturnNil,
    /// `a = [the n registers from b]`.
    List(Reg, Reg, u8),
    /// `a = {pairs of registers from b, n pairs}`.
    Map(Reg, Reg, u8),
    /// `a = b[c]`.
    Index(Reg, Reg, Reg),
    /// `a[b] = c`.
    SetIndex(Reg, Reg, Reg),
    /// `a = b.name` (the name is constant `u16`).
    Field(Reg, Reg, u16),
    /// `a.name = c`.
    SetField(Reg, u16, Reg),
}

/// One compiled function.
#[derive(Clone, Debug)]
pub struct Proto {
    pub name: String,
    pub params: u8,
    /// Registers it needs (parameters, locals and temporaries).
    pub regs: u8,
    pub code: Vec<Op>,
    /// The source line of each op.
    pub lines: Vec<u32>,
    pub line: u32,
}

/// A compiled script: run it with [`super::vm::Script`].
#[derive(Clone, Debug)]
pub struct Program {
    /// The file name used in error messages.
    pub file: String,
    /// The script's functions; the last one is the top level.
    pub protos: Vec<Proto>,
    pub consts: Vec<Value>,
    /// The top level's `local` names (index 0 is `self`).
    pub globals: Vec<String>,
    /// Handlers: (event name, function index), sorted by event name.
    pub handlers: Vec<(String, u16)>,
    /// The keys and buttons `held` and `pressed` name as written texts,
    /// lowercase, sorted (the game listens to them as a `bind` line would).
    pub inputs: Vec<String>,
}

impl Program {
    pub(crate) fn asks_world(&self) -> bool {
        self.protos.iter().flat_map(|p| &p.code).any(|op| match op {
            Op::Builtin(id, ..) => matches!(
                super::builtins::get(*id).name,
                "raycast" | "raycast_all" | "spherecast" | "boxcast" | "overlap_sphere" | "overlap_box" | "nearest"
            ),
            _ => false,
        })
    }

    /// The function that handles `event` (`on_EVENT`), if the script has one.
    pub fn handler(&self, event: &str) -> Option<u16> {
        self.handlers.binary_search_by(|(e, _)| e.as_str().cmp(event)).ok().map(|i| self.handlers[i].1)
    }

    /// The top level's function index.
    pub fn main(&self) -> u16 {
        (self.protos.len() - 1) as u16
    }

    /// The names of the functions, by index (for printing function values).
    pub fn function_names(&self) -> Vec<String> {
        self.protos.iter().map(|p| p.name.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_op_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<super::Op>(), 8);
    }
}
