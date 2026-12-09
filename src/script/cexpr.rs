//! Compiling expressions and assignments: each expression goes into a
//! given register and returns its static type (`Any` when unknown), which
//! the check uses for operators, conditions, properties of objects and vec
//! parts. Calls check the arity of built-ins and of the script's own
//! functions, and `set`/`get`/`emit` with a literal name check it.

use super::ast::{BinOp, Expr, ExprKind, UnOp};
use super::builtins;
use super::code::{Op, Reg};
use super::compiler::{Compiler, NAMES};
use super::habits;
use super::host::Type;
use super::types::{self, did_you_mean};
use super::value::Value;

impl Compiler<'_> {
    /// A register holding the value: a local's own register, or a new temporary.
    pub(super) fn expr_any(&mut self, e: &Expr) -> (Reg, Type) {
        if let ExprKind::Name(name) = &e.kind {
            if let Some(i) = self.local(name) {
                self.f.locals[i].used = true;
                return (self.f.locals[i].reg, self.f.locals[i].ty);
            }
        }
        let r = self.temp();
        let ty = self.expr(e, r);
        (r, ty)
    }

    /// Compiles `e` into `dst`, freeing every temporary it used.
    pub(super) fn expr(&mut self, e: &Expr, dst: Reg) -> Type {
        let saved = self.f.next_reg;
        let ty = self.expr_inner(e, dst);
        self.f.next_reg = saved;
        ty
    }

    fn expr_inner(&mut self, e: &Expr, dst: Reg) -> Type {
        self.line = e.line;
        match &e.kind {
            ExprKind::Nil => {
                self.emit(Op::Nil(dst));
                Type::Nil
            }
            ExprKind::Bool(b) => {
                self.emit(Op::Bool(dst, *b));
                Type::Bool
            }
            ExprKind::Num(n) => {
                let k = self.constant(Value::Num(*n));
                self.emit(Op::Const(dst, k));
                Type::Number
            }
            ExprKind::Str(s) => {
                let k = self.constant(Value::text(s));
                self.emit(Op::Const(dst, k));
                Type::Text
            }
            ExprKind::Name(name) => self.name(name, dst, e.line),
            ExprKind::List(items) => {
                let base = self.f.next_reg as Reg;
                for item in items {
                    let r = self.temp();
                    self.expr(item, r);
                }
                self.count_fits(items.len(), e.line, "items in one [ ] list", "push the rest with push(list, x)");
                self.line = e.line;
                self.emit(Op::List(dst, base, items.len().min(255) as u8));
                Type::List
            }
            ExprKind::Map(entries) => {
                let base = self.f.next_reg as Reg;
                for (k, v) in entries {
                    let (rk, rv) = (self.temp(), self.temp());
                    let kt = self.expr(k, rk);
                    if matches!(kt, Type::List | Type::Map | Type::Vec | Type::Nil | Type::Function) {
                        self.error(
                            k.line,
                            "type",
                            format!("a {} can't be a map key", kt.name()),
                            "keys are text, numbers, bools or objects",
                        );
                    }
                    self.expr(v, rv);
                }
                self.count_fits(entries.len(), e.line, "entries in one { } map", "set the rest with map[key] = value");
                self.line = e.line;
                self.emit(Op::Map(dst, base, entries.len().min(255) as u8));
                Type::Map
            }
            ExprKind::Unary(op, operand) => {
                let (r, ty) = self.expr_any(operand);
                self.line = e.line;
                match op {
                    UnOp::Neg => {
                        if !matches!(ty, Type::Number | Type::Vec | Type::Any) {
                            self.error(
                                e.line,
                                "type",
                                format!("can't negate a {}", ty.name()),
                                "- goes before numbers and vecs",
                            );
                        }
                        self.emit(Op::Neg(dst, r));
                        if ty == Type::Vec {
                            Type::Vec
                        } else {
                            Type::Number
                        }
                    }
                    UnOp::Not => {
                        if !types::condition_ok(ty) {
                            let fix = types::condition_fix(ty);
                            self.error(
                                e.line,
                                "condition",
                                format!("not needs true or false, not a {}", ty.name()),
                                fix,
                            );
                        }
                        self.emit(Op::Not(dst, r));
                        Type::Bool
                    }
                }
            }
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, dst, e.line),
            ExprKind::And(a, b) | ExprKind::Or(a, b) => {
                let target = if self.is_local(dst) { self.temp() } else { dst };
                let ta = self.expr(a, target);
                self.line = e.line;
                let jump = match e.kind {
                    ExprKind::And(..) => Op::JumpIfNotValue(target, 0),
                    _ => Op::JumpIfValue(target, 0),
                };
                let at = self.emit(jump);
                let tb = self.expr(b, target);
                self.patch(at);
                if target != dst {
                    self.emit(Op::Move(dst, target));
                }
                if ta == tb {
                    ta
                } else {
                    Type::Any
                }
            }
            ExprKind::Call(callee, args) => self.call(callee, args, dst, e.line),
            ExprKind::Field(obj, name) => {
                let (r, ty) = self.expr_any(obj);
                let out = self.field_type(ty, name, e.line, false);
                let k = self.constant(Value::text(name));
                self.line = e.line;
                self.emit(Op::Field(dst, r, k));
                out
            }
            ExprKind::Index(list, index) => {
                let (r, _) = self.expr_any(list);
                self.index_zero(index);
                let (ri, _) = self.expr_any(index);
                self.line = e.line;
                self.emit(Op::Index(dst, r, ri));
                Type::Any
            }
        }
    }

    fn count_fits(&mut self, n: usize, line: u32, what: &str, fix: &str) {
        if n > 200 {
            self.error(line, "too_big", format!("more than 200 {what}"), fix);
        }
    }

    fn index_zero(&mut self, index: &Expr) {
        if matches!(index.kind, ExprKind::Num(n) if n <= 0.0) {
            self.error(
                index.line,
                "index_zero",
                "list positions start at 1",
                "the first item is list[1], the last list[len(list)]",
            );
        }
    }

    fn name(&mut self, name: &str, dst: Reg, line: u32) -> Type {
        if let Some(i) = self.local(name) {
            self.f.locals[i].used = true;
            let (r, ty) = (self.f.locals[i].reg, self.f.locals[i].ty);
            if r != dst {
                self.emit(Op::Move(dst, r));
            }
            return ty;
        }
        if let Some(g) = self.global(name) {
            if self.f.is_main && !self.globals[g].declared {
                let at = self.globals[g].line;
                self.error(
                    line,
                    "before_local",
                    format!("{name} is used before its local on line {at}"),
                    "move the local above this line",
                );
            }
            self.emit(Op::GetGlobal(dst, g as u16));
            return self.globals[g].ty;
        }
        if let Some(f) = self.function(name) {
            self.emit(Op::Func(dst, f as u16));
            return Type::Function;
        }
        if name == "pi" {
            let k = self.constant(Value::Num(std::f64::consts::PI));
            self.emit(Op::Const(dst, k));
            return Type::Number;
        }
        if builtins::find(name).is_some() {
            self.error(
                line,
                "builtin_value",
                format!("{name} is a built-in and can only be called"),
                format!("call it: {name}(...)"),
            );
            return Type::Any;
        }
        self.unknown_name(name, line);
        Type::Any
    }

    /// Every name the script can see here, for "did you mean".
    fn visible_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.f.locals.iter().map(|l| l.name.clone()).collect();
        names.extend(self.globals.iter().map(|g| g.name.clone()));
        names.extend(self.functions.iter().map(|f| f.name.clone()));
        names.extend(builtins::all().map(|b| b.name.to_string()));
        names.extend(NAMES.iter().map(|n| n.to_string()));
        names
    }

    fn unknown_name(&mut self, name: &str, line: u32) {
        if let Some(fix) = habits::fix(name) {
            self.error(line, "habit", format!("'{name}' is from another language"), fix);
            return;
        }
        let names = self.visible_names();
        let hint = did_you_mean(name, names.iter().map(String::as_str));
        self.error(
            line,
            "unknown_name",
            format!("unknown name {name}{hint}"),
            format!("declare it first: local {name} = ..."),
        );
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, dst: Reg, line: u32) -> Type {
        if let (BinOp::Add | BinOp::Sub, ExprKind::Num(k)) = (op, &b.kind) {
            let (l, lt) = self.expr_any(a);
            let k = self.constant(Value::Num(if op == BinOp::Sub { -k } else { *k }));
            self.line = line;
            self.emit(Op::AddK(dst, l, k));
            return self.static_binary(op, lt, Type::Number, line);
        }
        let (mut l, lt) = self.expr_any(a);
        let (mut r, rt) = self.expr_any(b);
        self.line = line;
        if matches!(op, BinOp::Gt | BinOp::Ge) {
            std::mem::swap(&mut l, &mut r);
        }
        self.emit(match op {
            BinOp::Add => Op::Add(dst, l, r),
            BinOp::Sub => Op::Sub(dst, l, r),
            BinOp::Mul => Op::Mul(dst, l, r),
            BinOp::Div => Op::Div(dst, l, r),
            BinOp::Mod => Op::Mod(dst, l, r),
            BinOp::Concat => Op::Concat(dst, l, r),
            BinOp::Eq => Op::Eq(dst, l, r),
            BinOp::Ne => Op::Ne(dst, l, r),
            BinOp::Lt | BinOp::Gt => Op::Lt(dst, l, r),
            BinOp::Le | BinOp::Ge => Op::Le(dst, l, r),
        });
        self.static_binary(op, lt, rt, line)
    }

    fn static_binary(&mut self, op: BinOp, lt: Type, rt: Type, line: u32) -> Type {
        if matches!(op, BinOp::Eq | BinOp::Ne)
            && lt != rt
            && ![lt, rt].contains(&Type::Any)
            && ![lt, rt].contains(&Type::Nil)
        {
            let what = format!("a {} never equals a {}, so this is always {}", lt.name(), rt.name(), op == BinOp::Ne);
            self.warn(line, "never_equal", what, "compare values of the same type (num(text) or str(n) to convert)");
        }
        match types::binary(op, lt, rt) {
            Ok(t) => t,
            Err((what, fix)) => {
                self.error(line, "type", what, fix);
                Type::Any
            }
        }
    }

    /// What `.name` gives on a value of type `ty`; `set` asks for a writable property.
    pub(super) fn field_type(&mut self, ty: Type, name: &str, line: u32, set: bool) -> Type {
        match ty {
            Type::Object => self.property(name, line, set),
            Type::Vec if set => {
                self.error(
                    line,
                    "vec_part",
                    "a vec's parts can't be set one by one",
                    "make a new one: v = vec(1, v.y, v.z)",
                );
                Type::Any
            }
            Type::Vec if matches!(name, "x" | "y" | "z") => Type::Number,
            Type::Vec => {
                self.error(line, "vec_part", format!("a vec has x, y and z, not {name}"), "write v.x, v.y or v.z");
                Type::Any
            }
            Type::Number | Type::Text | Type::Bool | Type::List | Type::Function => {
                self.error(
                    line,
                    "type",
                    format!("a {} has no .{name}", ty.name()),
                    "fields are on objects, maps and vecs",
                );
                Type::Any
            }
            _ => Type::Any,
        }
    }

    /// Checks an object property name against the schema.
    pub(super) fn property(&mut self, name: &str, line: u32, set: bool) -> Type {
        match self.schema.property(name) {
            Some(p) if set && !p.writable => {
                self.error(line, "read_only", format!("{name} can be read but not set"), "only the engine changes it");
                p.ty
            }
            Some(p) => p.ty,
            None => {
                let props = self.schema.properties().iter().map(|s| s.to_string()).collect::<Vec<_>>();
                let hint = did_you_mean(name, props.iter().map(String::as_str));
                // A property that is gone says what replaced it.
                let fix = match name {
                    "see_through" => crate::control::command::ObjectValue::did_you_mean(name),
                    _ => format!("properties: {}", props.join(", ")),
                };
                self.error(line, "unknown_property", format!("objects have no property {name}{hint}"), fix);
                Type::Any
            }
        }
    }
}
