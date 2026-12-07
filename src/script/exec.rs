//! The VM's loop: one `match` per op on the current frame's registers,
//! the budget counted down before each. Numbers take the fast paths here;
//! everything else (vecs, texts, lists, maps, objects) goes through the
//! helpers in `ops.rs`. An error saves the pc in the top frame (so the run
//! can name its line) and returns the message.

use super::builtins::{Ctx, BUILTINS};
use super::code::{Op, Program};
use super::host::Host;
use super::ops;
use super::value::Value;
use super::vm::{Frame, Script, MAX_CALLS};

impl Script {
    pub(super) fn exec(&mut self, program: &Program, host: &mut dyn Host, left: &mut u64) -> Result<Value, String> {
        let entry = self.frames.len();
        let frame = *self.frames.last().expect("run pushes a frame");
        let mut code = &program.protos[frame.proto as usize].code[..];
        let mut pc = frame.pc as usize;
        let mut fb = frame.base as usize;
        macro_rules! fail {
            ($msg:expr) => {{
                let msg = $msg;
                if let Some(top) = self.frames.last_mut() {
                    top.pc = pc as u32;
                }
                return Err(msg);
            }};
        }
        macro_rules! r {
            ($x:expr) => {
                self.stack[fb + $x as usize]
            };
        }
        macro_rules! num_op {
            ($a:expr, $b:expr, $c:expr, $f:expr, $slow:expr) => {{
                let v = match (&r!($b), &r!($c)) {
                    (Value::Num(x), Value::Num(y)) => {
                        let n: f64 = $f(*x, *y);
                        if !n.is_finite() {
                            fail!(ops::not_finite(*x, *y));
                        }
                        Value::Num(n)
                    }
                    (x, y) => match $slow(x, y) {
                        Ok(v) => v,
                        Err(e) => fail!(e),
                    },
                };
                r!($a) = v;
            }};
        }
        loop {
            let Some(&op) = code.get(pc) else { fail!("ran past the end of a function".to_string()) };
            pc += 1;
            if *left == 0 {
                fail!(format!("ran over its budget of {} instructions (a loop that never ends?)", self.budget));
            }
            *left -= 1;
            match op {
                Op::Nil(a) => r!(a) = Value::Nil,
                Op::Bool(a, b) => r!(a) = Value::Bool(b),
                Op::Const(a, k) => r!(a) = program.consts[k as usize].clone(),
                Op::Move(a, b) => r!(a) = r!(b).clone(),
                Op::GetGlobal(a, g) => r!(a) = self.globals[g as usize].clone(),
                Op::SetGlobal(g, a) => self.globals[g as usize] = r!(a).clone(),
                Op::Func(a, f) => r!(a) = Value::Func(f),
                Op::Add(a, b, c) => num_op!(a, b, c, |x, y| x + y, ops::add),
                Op::Sub(a, b, c) => num_op!(a, b, c, |x, y| x - y, ops::sub),
                Op::Mul(a, b, c) => num_op!(a, b, c, |x, y| x * y, ops::mul),
                Op::Div(a, b, c) => {
                    if matches!(r!(c), Value::Num(y) if y == 0.0) {
                        fail!("division by zero".to_string());
                    }
                    num_op!(a, b, c, |x, y| x / y, ops::div)
                }
                Op::Mod(a, b, c) => {
                    if matches!(r!(c), Value::Num(y) if y == 0.0) {
                        fail!("% by zero".to_string());
                    }
                    num_op!(a, b, c, |x: f64, y: f64| x - (x / y).floor() * y, ops::modulo)
                }
                Op::AddK(a, b, k) => {
                    let kv = &program.consts[k as usize];
                    let v = match (&r!(b), kv) {
                        (Value::Num(x), Value::Num(y)) => {
                            let n = x + y;
                            if !n.is_finite() {
                                fail!(ops::not_finite(*x, *y));
                            }
                            Value::Num(n)
                        }
                        (x, y) => match ops::add(x, y) {
                            Ok(v) => v,
                            Err(e) => fail!(e),
                        },
                    };
                    r!(a) = v;
                }
                Op::Concat(a, b, c) => {
                    let s = match ops::concat(&r!(b), &r!(c), &self.names) {
                        Ok(s) => s,
                        Err(e) => fail!(e),
                    };
                    *left = left.saturating_sub(s.len() as u64 / 64);
                    r!(a) = Value::Str(s);
                }
                Op::Eq(a, b, c) => {
                    *left = left.saturating_sub(ops::cost(&r!(b)));
                    r!(a) = Value::Bool(r!(b).equals(&r!(c)))
                }
                Op::Ne(a, b, c) => {
                    *left = left.saturating_sub(ops::cost(&r!(b)));
                    r!(a) = Value::Bool(!r!(b).equals(&r!(c)))
                }
                Op::Lt(a, b, c) => match ops::less(&r!(b), &r!(c), false) {
                    Ok(t) => {
                        *left = left.saturating_sub(ops::cost(&r!(b)));
                        r!(a) = Value::Bool(t)
                    }
                    Err(e) => fail!(e),
                },
                Op::Le(a, b, c) => match ops::less(&r!(b), &r!(c), true) {
                    Ok(t) => {
                        *left = left.saturating_sub(ops::cost(&r!(b)));
                        r!(a) = Value::Bool(t)
                    }
                    Err(e) => fail!(e),
                },
                Op::Neg(a, b) => {
                    r!(a) = match &r!(b) {
                        Value::Num(x) => Value::Num(-x),
                        Value::Vec(v) => Value::Vec([-v[0], -v[1], -v[2]]),
                        other => fail!(format!("can't negate a {}", other.ty().name())),
                    }
                }
                Op::Not(a, b) => match ops::truth(&r!(b)) {
                    Ok(t) => r!(a) = Value::Bool(!t),
                    Err(e) => fail!(e),
                },
                Op::Jump(to) => pc = to as usize,
                Op::JumpIfNot(a, to) => match ops::truth(&r!(a)) {
                    Ok(true) => {}
                    Ok(false) => pc = to as usize,
                    Err(e) => fail!(e),
                },
                Op::JumpIf(a, to) => match ops::truth(&r!(a)) {
                    Ok(true) => pc = to as usize,
                    Ok(false) => {}
                    Err(e) => fail!(e),
                },
                Op::JumpIfValue(a, to) => {
                    if !matches!(r!(a), Value::Nil | Value::Bool(false)) {
                        pc = to as usize;
                    }
                }
                Op::JumpIfNotValue(a, to) => {
                    if matches!(r!(a), Value::Nil | Value::Bool(false)) {
                        pc = to as usize;
                    }
                }
                Op::JumpNotLt(a, b, to) | Op::JumpNotLe(a, b, to) => {
                    let or_equal = matches!(op, Op::JumpNotLe(..));
                    let t = match (&r!(a), &r!(b)) {
                        (Value::Num(x), Value::Num(y)) => *x < *y || or_equal && *x == *y,
                        (x, y) => match ops::less(x, y, or_equal) {
                            Ok(t) => {
                                *left = left.saturating_sub(ops::cost(x));
                                t
                            }
                            Err(e) => fail!(e),
                        },
                    };
                    if !t {
                        pc = to as usize;
                    }
                }
                Op::ForPrep(a, to) => {
                    let (i, limit, step) = match (&r!(a), &r!(a + 1), &r!(a + 2)) {
                        (Value::Num(i), Value::Num(l), Value::Num(s)) => (*i, *l, *s),
                        (i, l, s) => fail!(ops::for_numbers(i, l, s)),
                    };
                    if step == 0.0 {
                        fail!("a for step of 0 never ends".to_string());
                    }
                    if step > 0.0 && i <= limit || step < 0.0 && i >= limit {
                        r!(a + 3) = Value::Num(i);
                    } else {
                        pc = to as usize;
                    }
                }
                Op::ForLoop(a, to) => {
                    if let (Value::Num(i), Value::Num(limit), Value::Num(step)) = (&r!(a), &r!(a + 1), &r!(a + 2)) {
                        let next = i + step;
                        if step > &0.0 && next <= *limit || step < &0.0 && next >= *limit {
                            r!(a) = Value::Num(next);
                            r!(a + 3) = Value::Num(next);
                            pc = to as usize;
                        }
                    }
                }
                Op::IterPrep(a) => {
                    if !matches!(r!(a), Value::List(_) | Value::Map(_)) {
                        fail!(format!("for ... in goes through a list or map, not a {}", r!(a).ty().name()));
                    }
                    r!(a + 1) = Value::Num(0.0);
                }
                Op::IterNext(a, to) => {
                    let at = match r!(a + 1) {
                        Value::Num(n) => n as usize,
                        _ => 0,
                    };
                    let item = match &r!(a) {
                        Value::List(l) => l.0.borrow().get(at).cloned(),
                        Value::Map(m) => m.0.borrow().entries.get(at).map(|(k, _)| Value::from(k.clone())),
                        _ => None,
                    };
                    match item {
                        Some(v) => {
                            r!(a + 1) = Value::Num((at + 1) as f64);
                            r!(a + 2) = v;
                        }
                        None => pc = to as usize,
                    }
                }
                Op::Call(_, base, argc) | Op::CallValue(base, argc) => {
                    let (f, args_at) = match (op, &r!(base)) {
                        (Op::Call(f, ..), _) => (f, fb + base as usize),
                        (_, Value::Func(f)) => (*f, fb + base as usize + 1),
                        (_, other) => fail!(format!("a {} can't be called", other.ty().name())),
                    };
                    let callee = &program.protos[f as usize];
                    if argc != callee.params {
                        fail!(format!("{} takes {} values, got {argc}", callee.name, callee.params));
                    }
                    if self.frames.len() >= MAX_CALLS + entry {
                        fail!(format!(
                            "calls nested more than {MAX_CALLS} deep (a function that calls itself forever?)"
                        ));
                    }
                    if let Some(top) = self.frames.last_mut() {
                        top.pc = pc as u32;
                    }
                    let need = args_at + callee.regs as usize;
                    if self.stack.len() < need {
                        self.stack.resize(need, Value::Nil);
                    }
                    self.frames.push(Frame { proto: f, pc: 0, base: args_at as u32, ret: (fb + base as usize) as u32 });
                    code = &callee.code[..];
                    pc = 0;
                    fb = args_at;
                }
                Op::Builtin(id, base, argc) => {
                    let b = &BUILTINS[id as usize];
                    let (fewest, most) = b.arity();
                    if (argc as usize) < fewest || argc as usize > most {
                        fail!(format!("{} takes {fewest} to {most} values, got {argc}", b.name));
                    }
                    let start = fb + base as usize;
                    let texts: u64 = self.stack[start..start + argc as usize].iter().map(ops::cost).sum();
                    let mut ctx = Ctx { host: &mut *host, rng: &mut self.rng, extra: texts, functions: &self.names };
                    let result = (b.run)(&mut ctx, &self.stack[start..start + argc as usize]);
                    *left = left.saturating_sub(ctx.extra);
                    match result {
                        Ok(Value::Num(n)) if !n.is_finite() => {
                            fail!(format!("{} gave a number too big to keep (or not a number)", b.name))
                        }
                        Ok(v) => self.stack[start] = v,
                        Err(e) => fail!(e),
                    }
                }
                Op::Return(_) | Op::ReturnNil => {
                    let value = match op {
                        Op::Return(a) => std::mem::take(&mut r!(a)),
                        _ => Value::Nil,
                    };
                    let done = self.frames.pop().expect("a frame is running");
                    if self.frames.len() < entry {
                        return Ok(value);
                    }
                    self.stack[done.ret as usize] = value;
                    let frame = *self.frames.last().expect("checked above");
                    code = &program.protos[frame.proto as usize].code[..];
                    pc = frame.pc as usize;
                    fb = frame.base as usize;
                }
                Op::List(a, b, n) => {
                    let start = fb + b as usize;
                    r!(a) = Value::list(self.stack[start..start + n as usize].to_vec());
                }
                Op::Map(a, b, n) => {
                    let pairs = &self.stack[fb + b as usize..fb + b as usize + 2 * n as usize];
                    *left = left.saturating_sub(pairs.iter().map(ops::cost).sum());
                    match ops::map_literal(pairs) {
                        Ok(m) => r!(a) = m,
                        Err(e) => fail!(e),
                    }
                }
                Op::Index(a, b, c) => match ops::index(&r!(b), &r!(c)) {
                    Ok(v) => {
                        *left = left.saturating_sub(ops::cost(&r!(c)));
                        r!(a) = v
                    }
                    Err(e) => fail!(e),
                },
                Op::SetIndex(a, b, c) => {
                    *left = left.saturating_sub(ops::cost(&r!(b)) + ops::removal_cost(&r!(a), &r!(c)));
                    if let Err(e) = ops::set_index(&r!(a), &r!(b), r!(c).clone()) {
                        fail!(e);
                    }
                }
                Op::Field(a, b, k) => match ops::field(&r!(b), &program.consts[k as usize], host) {
                    Ok(v) => r!(a) = v,
                    Err(e) => fail!(e),
                },
                Op::SetField(a, k, c) => {
                    *left = left.saturating_sub(ops::removal_cost(&r!(a), &r!(c)));
                    if let Err(e) = ops::set_field(&r!(a), &program.consts[k as usize], &r!(c), host) {
                        fail!(e);
                    }
                }
            }
        }
    }
}
