//! Compiling statements: the pre-pass over the top level, function bodies,
//! blocks (with the unreachable-code warning), locals, assignment, if,
//! while, both for loops, return and break, and the handler check against
//! the schema's events.

use super::ast::{Block, Expr, ExprKind, Stmt, StmtKind};
use super::builtins;
use super::code::Op;
use super::compiler::{Compiler, Global, Local, Signature, NAMES};
use super::host::Type;
use super::types::{condition_fix, condition_ok, did_you_mean};

impl Compiler<'_> {
    /// Collects the top level's functions and locals before compiling anything.
    pub(super) fn prepass(&mut self, block: &Block) {
        for stmt in block {
            match &stmt.kind {
                StmtKind::Function { name, params, .. } => {
                    if !self.name_free(name, stmt.line) {
                        continue;
                    }
                    if let Some(i) = self.function(name) {
                        let first = self.functions[i].line;
                        self.error(
                            stmt.line,
                            "duplicate_function",
                            format!("function {name} is already declared on line {first}"),
                            "rename one of them",
                        );
                        continue;
                    }
                    self.functions.push(Signature { name: name.clone(), params: params.clone(), line: stmt.line });
                }
                StmtKind::Local { name, .. } if self.global(name).is_none() => {
                    self.globals.push(Global { name: name.clone(), line: stmt.line, ty: Type::Any, declared: false });
                }
                _ => {}
            }
        }
        for g in 1..self.globals.len() {
            if let Some(f) = self.function(&self.globals[g].name) {
                let (name, line, fline) = (self.globals[g].name.clone(), self.globals[g].line, self.functions[f].line);
                self.error(
                    line,
                    "duplicate_name",
                    format!("{name} is also a function (line {fline})"),
                    "rename one of them",
                );
            }
        }
    }

    /// Whether `name` may be declared (not a reserved built-in or a language name).
    pub(super) fn name_free(&mut self, name: &str, line: u32) -> bool {
        if builtins::reserved(name) || NAMES.contains(&name) {
            self.error(line, "builtin_name", format!("{name} is a built-in name"), "pick another name");
            return false;
        }
        true
    }

    pub(super) fn function_body(&mut self, name: &str, params: &[String], body: &Block) {
        let event = name.strip_prefix("on_").and_then(|e| self.schema.event(e));
        for (i, p) in params.iter().enumerate() {
            if self.name_free(p, self.line) && params[..i].contains(p) {
                let line = self.line;
                self.error(line, "duplicate_name", format!("parameter {p} is named twice"), "rename one");
            }
            let ty = event.as_ref().and_then(|e| e.get(i)).map_or(Type::Any, |p| p.ty);
            let reg = self.temp();
            let line = self.line;
            self.f.locals.push(Local { name: p.clone(), reg, depth: 0, ty, line, used: true, loop_var: false });
        }
        self.block(body);
    }

    /// Statements in a new scope.
    pub(super) fn block(&mut self, block: &Block) {
        let saved = self.open_scope();
        let mut ended = false;
        for stmt in block {
            if ended {
                self.warn(
                    stmt.line,
                    "unreachable",
                    "this line never runs",
                    "remove it, or move the return or break below it",
                );
                ended = false;
            }
            self.line = stmt.line;
            let temps = self.f.next_reg;
            self.statement(stmt);
            if !matches!(stmt.kind, StmtKind::Local { .. }) || self.f.is_main && self.f.depth == 1 {
                self.f.next_reg = temps;
            }
            ended |= matches!(stmt.kind, StmtKind::Return(_) | StmtKind::Break);
        }
        self.close_scope(saved);
    }

    fn statement(&mut self, stmt: &Stmt) {
        let line = stmt.line;
        match &stmt.kind {
            StmtKind::Local { name, value } => self.local_statement(name, value.as_ref(), line),
            StmtKind::Assign { target, value } => self.assign(target, value),
            StmtKind::Call(call) => {
                let r = self.temp();
                self.expr(call, r);
            }
            StmtKind::If { arms, otherwise } => {
                let mut ends = Vec::new();
                for (i, (cond, body)) in arms.iter().enumerate() {
                    let skip = self.jump_unless(cond);
                    self.block(body);
                    if i + 1 < arms.len() || otherwise.is_some() {
                        ends.push(self.emit(Op::Jump(0)));
                    }
                    self.patch(skip);
                }
                if let Some(body) = otherwise {
                    self.block(body);
                }
                for at in ends {
                    self.patch(at);
                }
            }
            StmtKind::While { cond, body } => {
                let top = self.here();
                let exit = self.jump_unless(cond);
                self.loop_body(body, |c| {
                    c.emit(Op::Jump(top));
                });
                self.patch(exit);
                self.patch_breaks();
            }
            StmtKind::NumFor { var, start, limit, step, body } => self.num_for(var, start, limit, step.as_ref(), body),
            StmtKind::ForIn { var, iter, body } => {
                let saved = self.open_scope();
                let a = self.temp();
                let (_, b) = (self.temp(), self.temp());
                let ty = self.expr(iter, a);
                if matches!(ty, Type::Number | Type::Text | Type::Vec | Type::Object | Type::Bool | Type::Nil) {
                    self.error(
                        iter.line,
                        "type",
                        format!("for ... in goes through a list or map, not a {}", ty.name()),
                        "for numbers write for i = 1, n do",
                    );
                }
                self.declare(var, b, Type::Any, line, true);
                self.emit(Op::IterPrep(a));
                let top = self.here();
                let exit = self.emit(Op::IterNext(a, 0));
                self.loop_body(body, |c| {
                    c.emit(Op::Jump(top));
                });
                self.patch(exit);
                self.patch_breaks();
                self.close_scope(saved);
            }
            StmtKind::Return(value) => {
                if self.f.is_main {
                    self.error(line, "top_return", "return only goes inside a function", "remove it");
                    return;
                }
                match value {
                    Some(v) => {
                        let (r, _) = self.expr_any(v);
                        self.emit(Op::Return(r));
                    }
                    None => {
                        self.emit(Op::ReturnNil);
                    }
                }
            }
            StmtKind::Break => match self.f.loops.len() {
                0 => self.error(line, "break_outside", "break is outside a loop", "use break only inside while or for"),
                _ => {
                    let at = self.emit(Op::Jump(0));
                    self.f.loops.last_mut().expect("checked above").push(at);
                }
            },
            StmtKind::Function { name, .. } => {
                let fix = "declare every function at the top level of the file, outside other blocks";
                if !(self.f.is_main && self.f.depth == 1) {
                    self.error(line, "nested_function", format!("function {name} is inside another block"), fix);
                }
            }
        }
    }

    fn loop_body(&mut self, body: &Block, close: impl FnOnce(&mut Self)) {
        self.f.loops.push(Vec::new());
        self.block(body);
        close(self);
    }

    fn patch_breaks(&mut self) {
        for at in self.f.loops.pop().unwrap_or_default() {
            self.patch(at);
        }
    }

    /// Adds a local in the current scope.
    fn declare(&mut self, name: &str, reg: u8, ty: Type, line: u32, loop_var: bool) {
        if !self.name_free(name, line) {
            return;
        }
        let depth = self.f.depth;
        if let Some(old) = self.f.locals.iter().rev().find(|l| l.name == name && l.depth == depth) {
            let first = old.line;
            self.warn(
                line,
                "redeclared",
                format!("{name} is already declared on line {first}"),
                "drop the local to change it",
            );
        }
        self.f.locals.push(Local { name: name.to_string(), reg, depth, ty, line, used: false, loop_var });
    }

    fn local_statement(&mut self, name: &str, value: Option<&Expr>, line: u32) {
        if self.f.is_main && self.f.depth == 1 {
            let r = self.temp();
            let ty = match value {
                Some(v) => self.expr(v, r),
                None => {
                    self.emit(Op::Nil(r));
                    Type::Nil
                }
            };
            if let Some(g) = self.global(name) {
                if self.globals[g].declared && self.globals[g].line != line {
                    let first = self.globals[g].line;
                    self.warn(
                        line,
                        "redeclared",
                        format!("{name} is already declared on line {first}"),
                        "drop the local to change it",
                    );
                }
                self.name_free(name, line);
                self.globals[g].declared = true;
                self.globals[g].ty = if self.globals[g].line == line { ty } else { Type::Any };
                self.emit(Op::SetGlobal(g as u16, r));
            }
            return;
        }
        let reg = self.temp();
        let ty = match value {
            Some(v) => self.expr(v, reg),
            None => {
                self.emit(Op::Nil(reg));
                Type::Nil
            }
        };
        self.f.next_reg = reg as usize + 1;
        self.declare(name, reg, ty, line, false);
    }

    fn num_for(&mut self, var: &str, start: &Expr, limit: &Expr, step: Option<&Expr>, body: &Block) {
        let saved = self.open_scope();
        let a = self.temp();
        let (_, _, v) = (self.temp(), self.temp(), self.temp());
        for (e, r) in [(start, a), (limit, a + 1)] {
            let ty = self.expr(e, r);
            self.want_number(ty, e.line, "for's first and last values");
        }
        match step {
            Some(e) => {
                if matches!(e.kind, ExprKind::Num(n) if n == 0.0) {
                    self.error(e.line, "step_zero", "a for step of 0 never ends", "use a step above or below 0");
                }
                let ty = self.expr(e, a + 2);
                self.want_number(ty, e.line, "for's step");
            }
            None => {
                let k = self.constant(super::value::Value::Num(1.0));
                self.emit(Op::Const(a + 2, k));
            }
        }
        self.declare(var, v, Type::Number, start.line, true);
        let prep = self.emit(Op::ForPrep(a, 0));
        let top = self.here();
        self.loop_body(body, |c| {
            c.emit(Op::ForLoop(a, top));
        });
        self.patch(prep);
        self.patch_breaks();
        self.close_scope(saved);
    }

    fn want_number(&mut self, ty: Type, line: u32, what: &str) {
        if !matches!(ty, Type::Number | Type::Any) {
            self.error(line, "type", format!("{what} must be numbers, not a {}", ty.name()), "for i = 1, 10 do");
        }
    }

    /// Compiles a condition and a jump taken when it is false; returns the jump to patch.
    fn jump_unless(&mut self, cond: &Expr) -> usize {
        self.line = cond.line;
        if let ExprKind::Binary(
            op @ (super::ast::BinOp::Lt | super::ast::BinOp::Le | super::ast::BinOp::Gt | super::ast::BinOp::Ge),
            a,
            b,
        ) = &cond.kind
        {
            use super::ast::BinOp::*;
            // Values are worked out left to right; only the registers swap for > and >=.
            let (first, ft) = self.expr_any(a);
            let (second, st) = self.expr_any(b);
            if let Err((what, fix)) = super::types::binary(*op, ft, st) {
                self.error(cond.line, "type", what, fix);
            }
            let (l, r) = if matches!(op, Lt | Le) { (first, second) } else { (second, first) };
            self.line = cond.line;
            return self.emit(if matches!(op, Lt | Gt) { Op::JumpNotLt(l, r, 0) } else { Op::JumpNotLe(l, r, 0) });
        }
        let (r, ty) = self.expr_any(cond);
        if !condition_ok(ty) {
            self.error(cond.line, "condition", format!("a {} is not true or false", ty.name()), condition_fix(ty));
        }
        self.emit(Op::JumpIfNot(r, 0))
    }

    /// Warns about handlers for events no one sends.
    pub(super) fn check_handlers(&mut self) {
        let events: Vec<String> = self.schema.events().iter().map(|s| s.to_string()).collect();
        for i in 0..self.functions.len() {
            let Some(event) = self.functions[i].name.strip_prefix("on_").map(str::to_string) else { continue };
            let (line, count) = (self.functions[i].line, self.functions[i].params.len());
            match self.schema.event(&event) {
                Some(params) if count > params.len() => {
                    let names: Vec<&str> = params.iter().map(|p| p.name).collect();
                    let got = super::calls::values(params.len());
                    let what = format!("on_{event} gets {got} ({}), not {count}", names.join(", "));
                    self.error(line, "handler_args", what, format!("write function on_{event}({})", names.join(", ")));
                }
                Some(params) => {
                    // `on_touched(other)`: the first value is the object, so `other` would hold it.
                    let names: Vec<&str> = params.iter().map(|p| p.name).collect();
                    let mine = self.functions[i].params.clone();
                    let moved = mine
                        .iter()
                        .enumerate()
                        .find(|(j, p)| names.iter().position(|n| n == p).is_some_and(|k| k != *j));
                    if let Some((j, p)) = moved {
                        let what = format!(
                            "on_{event}'s value {} is {}, not {p} (it gets {})",
                            j + 1,
                            names[j],
                            names.join(", ")
                        );
                        self.error(
                            line,
                            "handler_args",
                            what,
                            format!("write function on_{event}({})", names.join(", ")),
                        );
                    }
                }
                None if self.emitted.contains(&event) => {}
                None => {
                    let hint = did_you_mean(&event, events.iter().map(String::as_str));
                    self.warn(
                        line,
                        "unknown_event",
                        format!("no event called {event}{hint}"),
                        format!("engine events: {}; or emit(\"{event}\") somewhere", events.join(", ")),
                    );
                }
            }
        }
    }
}
