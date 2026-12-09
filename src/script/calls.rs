//! Compiling calls and assignments. A call puts its arguments in fresh
//! registers above every live one (the callee's frame starts there) and
//! the result lands in the first. Built-ins and the script's functions are
//! called directly and their argument counts are checked here; a function
//! held in a variable is checked when it runs.

use super::ast::{Expr, ExprKind};
use super::builtins;
use super::code::{Op, Reg};
use super::compiler::Compiler;
use super::host::Type;
use super::types::did_you_mean;
use crate::control::noise_command::NoiseValue;

pub(super) fn values(n: usize) -> String {
    format!("{n} value{}", if n == 1 { "" } else { "s" })
}

impl Compiler<'_> {
    pub(super) fn call(&mut self, callee: &Expr, args: &[Expr], dst: Reg, line: u32) -> Type {
        if args.len() > 32 {
            self.error(line, "too_big", "a call takes at most 32 values", "pass a list instead");
        }
        let argc = args.len().min(32) as u8;
        if let ExprKind::Name(name) = &callee.kind {
            let shadowed = self.local(name).is_some() || self.global(name).is_some();
            // A script's own function wins over a built-in that gives way (`builtins::reserved`).
            let own = self.function(name).is_some();
            if let (false, false, Some(id)) = (shadowed, own, builtins::find(name)) {
                return self.builtin_call(id, args, dst, line);
            }
            if let (false, Some(f)) = (shadowed, self.function(name)) {
                let params = self.functions[f].params.len();
                if params != args.len() {
                    let what = format!("{name} takes {}, got {}", values(params), args.len());
                    let fix = format!("call it as {name}({})", self.functions[f].params.join(", "));
                    self.error(line, "arity", what, fix);
                }
                let base = self.args(args);
                self.line = line;
                self.emit(Op::Call(f as u16, base, argc));
                self.result(dst, base);
                return Type::Any;
            }
        }
        let base = self.temp();
        let ty = self.expr(callee, base);
        if !matches!(ty, Type::Function | Type::Any) {
            self.error(line, "type", format!("a {} can't be called", ty.name()), "call a function: name(...)");
        }
        self.args(args);
        self.line = line;
        self.emit(Op::CallValue(base, argc));
        self.result(dst, base);
        Type::Any
    }

    /// The arguments in consecutive fresh registers; returns the first.
    fn args(&mut self, args: &[Expr]) -> Reg {
        let base = self.f.next_reg as Reg;
        for a in args {
            let r = self.temp();
            self.expr(a, r);
        }
        if args.is_empty() {
            self.temp();
        }
        base
    }

    fn result(&mut self, dst: Reg, base: Reg) {
        if dst != base {
            self.emit(Op::Move(dst, base));
        }
    }

    fn builtin_call(&mut self, id: u16, args: &[Expr], dst: Reg, line: u32) -> Type {
        let b = builtins::get(id);
        let (fewest, most) = b.arity();
        if args.len() < fewest || args.len() > most {
            let count = if fewest == most {
                values(fewest)
            } else if most == usize::MAX {
                format!("at least {}", values(fewest))
            } else {
                format!("{fewest} to {most} values")
            };
            let fix = match b.name {
                "random" => "random() gives 0 to 1; random_int(1, 6) gives a whole number".to_string(),
                _ => format!("see lumel help script for {}", b.name),
            };
            self.error(line, "arity", format!("{} takes {count}, got {}", b.name, args.len()), fix);
        }
        let base = self.f.next_reg as Reg;
        let mut types = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let r = self.temp();
            let ty = self.expr(a, r);
            types.push(ty);
            let want = b.param(i);
            let fits = want == Type::Any || ty == Type::Any || ty == want || (want == Type::Object && ty == Type::Nil);
            if !fits {
                let fix = format!("see lumel help script for {}", b.name);
                self.error(
                    a.line,
                    "type",
                    format!("{} needs a {} as value {}, not a {}", b.name, want.name(), i + 1, ty.name()),
                    fix,
                );
            }
        }
        if args.is_empty() {
            self.temp();
        }
        self.literal_names(b.name, args, &types);
        super::world_check::check(self, b.name, args);
        self.line = line;
        self.emit(Op::Builtin(id, base, args.len().min(32) as u8));
        self.result(dst, base);
        match (b.name, args.get(1).map(|a| &a.kind)) {
            ("get", Some(ExprKind::Str(p))) => self.schema.property(p).map_or(Type::Any, |p| p.ty),
            ("get_scene", _) => match args.first().map(|a| &a.kind) {
                Some(ExprKind::Str(p)) => self.schema.scene_property(p).map_or(Type::Any, |p| p.ty),
                _ => Type::Any,
            },
            ("get_camera", Some(ExprKind::Str(p))) => self.schema.camera_property(p).map_or(Type::Any, |p| p.ty),
            ("get_noise", Some(ExprKind::Str(p))) => match NoiseValue::from_name(p).map(NoiseValue::count) {
                Some(1) => Type::Number,
                Some(_) => Type::Vec,
                None => Type::Any,
            },
            _ => b.ret,
        }
    }

    /// An object property set to a value of another known type.
    fn property_value(&mut self, on_object: bool, name: &str, want: Type, got: Type, line: u32) {
        if on_object && want != Type::Any && got != Type::Any && want != got {
            let what = format!("{name} takes a {}, not a {}", want.name(), got.name());
            self.error(line, "type", what, format!("give {name} a {}", want.name()));
        }
    }

    /// An error unless `ease` is an ease's name.
    fn ease_name(&mut self, ease: &str, line: u32) {
        let eases: Vec<String> = self.schema.eases().iter().map(|s| s.to_string()).collect();
        if !eases.iter().any(|e| e == ease) {
            let hint = did_you_mean(ease, eases.iter().map(String::as_str));
            let (what, fix) = (format!("no ease called {ease}{hint}"), format!("eases: {}", eases.join(", ")));
            self.error(line, "unknown_ease", what, fix);
        }
    }

    /// Checks property, ease and event names written as texts in `get`,
    /// `set`, `get_scene`, `set_scene` and `emit`.
    fn literal_names(&mut self, name: &str, args: &[Expr], types: &[Type]) {
        let text = |i: usize| match args.get(i).map(|a| &a.kind) {
            Some(ExprKind::Str(s)) => Some((s.clone(), args[i].line)),
            _ => None,
        };
        match name {
            "get" | "set" => {
                if let Some((p, line)) = text(1) {
                    let want = self.property(&p, line, name == "set");
                    if let (true, Some(&got)) = (name == "set", types.get(2)) {
                        self.property_value(true, &p, want, got, line);
                    }
                    // Only numbers blend: a switch, name or object changes at once.
                    let seconds = args.get(3).map(|a| &a.kind);
                    let blends = matches!(want, Type::Number | Type::Vec | Type::List | Type::Any);
                    if let (true, false, Some(ExprKind::Num(s))) = (name == "set", blends, seconds) {
                        if *s != 0.0 {
                            let what = format!(
                                "{p} is a {}, so it changes at once and can't blend over {s} seconds",
                                want.name()
                            );
                            self.error(line, "type", what, format!("drop the seconds: set(obj, \"{p}\", value)"));
                        }
                    }
                }
                if let Some((ease, line)) = text(4) {
                    self.ease_name(&ease, line);
                }
            }
            "get_scene" | "set_scene" => {
                if let Some((ease, line)) = text(3) {
                    self.ease_name(&ease, line);
                }
                let Some((p, line)) = text(0) else { return };
                let Some(want) = self.schema.scene_property(&p).map(|p| p.ty) else {
                    let props = self.schema.scene_properties();
                    let hint = did_you_mean(&p, props.iter().map(String::as_str));
                    let what = format!("the scene has no property {p}{hint}");
                    self.error(line, "unknown_property", what, format!("scene properties: {}", props.join(", ")));
                    return;
                };
                if name == "set_scene" {
                    if let Some(&got) = types.get(1) {
                        self.property_value(true, &p, want, got, line);
                    }
                    if let (Type::Bool, Some(ExprKind::Num(s))) = (want, args.get(2).map(|a| &a.kind)) {
                        if *s != 0.0 {
                            let what =
                                format!("{p} is on or off, so it changes at once and can't blend over {s} seconds");
                            self.error(line, "type", what, format!("drop the seconds: set_scene(\"{p}\", value)"));
                        }
                    }
                }
            }
            "get_camera" | "set_camera" => {
                // `smooth` is the camera's own blend (smoothstep), and its default.
                if let Some((ease, line)) = text(4).filter(|(e, _)| e != "smooth") {
                    self.ease_name(&ease, line);
                }
                let Some((p, line)) = text(1) else { return };
                let Some(want) = self.schema.camera_property(&p).map(|p| p.ty) else {
                    let props = self.schema.camera_properties();
                    let hint = did_you_mean(&p, props.iter().map(String::as_str));
                    let what = format!("cameras have no property {p}{hint}");
                    self.error(line, "unknown_property", what, format!("camera properties: {}", props.join(", ")));
                    return;
                };
                if name == "set_camera" {
                    // One number sets all of a vec that takes one for all (smooth).
                    if let Some(&got) = types.get(2).filter(|&&t| !(p == "smooth" && t == Type::Number)) {
                        self.property_value(true, &p, want, got, line);
                    }
                    let blends = matches!(want, Type::Number | Type::Vec | Type::List | Type::Any);
                    if let (false, Some(ExprKind::Num(s))) = (blends, args.get(3).map(|a| &a.kind)) {
                        if *s != 0.0 {
                            let what = format!(
                                "{p} is a {}, so it changes at once and can't blend over {s} seconds",
                                want.name()
                            );
                            let fix = format!("drop the seconds: set_camera(camera, \"{p}\", value)");
                            self.error(line, "type", what, fix);
                        }
                    }
                }
            }
            "get_noise" | "set_noise" => {
                if let Some((ease, line)) = text(4) {
                    self.ease_name(&ease, line);
                }
                let Some((p, line)) = text(1) else { return };
                if NoiseValue::from_name(&p).is_none() {
                    let props = NoiseValue::ALL.map(NoiseValue::name);
                    let hint = did_you_mean(&p, props);
                    let what = format!("noise blocks have no property {p}{hint}");
                    self.error(line, "unknown_property", what, format!("noise properties: {}", props.join(", ")));
                }
            }
            "emit" => {
                if let Some((event, line)) = text(0) {
                    if self.schema.event(&event).is_some() {
                        let what = format!("{event} is the engine's own event; only the engine sends it");
                        self.error(line, "engine_event", what, format!("give yours its own name, like \"my_{event}\""));
                    }
                    self.emitted.push(event);
                }
            }
            "set_value" => {
                if let Some((name, line)) = text(0) {
                    self.values_set.push(name.clone());
                    if self.schema.taken_values().contains(&name.as_str()) {
                        let what =
                            format!("{{{name}}} is already the UI's own value, so the UI would never show yours");
                        self.error(line, "taken_value", what, format!("pick another name, like \"{name}_left\""));
                    }
                }
            }
            "held" | "pressed" | "released" | "axis" | "watch" | "bind" | "unbind" => {
                let at: &[usize] = if name == "axis" { &[0, 1] } else { &[0] };
                for &i in at {
                    let Some((key, line)) = text(i) else { continue };
                    let keys: Vec<String> = self.schema.inputs().iter().map(|s| s.to_string()).collect();
                    if !keys.iter().any(|k| k.eq_ignore_ascii_case(&key)) {
                        let hint = did_you_mean(&key, keys.iter().map(String::as_str));
                        let fix = "keys as bind lines name them: a to z, 0 to 9, space, shift, mouse-left... (lumel help scene)";
                        self.error(line, "unknown_input", format!("no key or button called {key}{hint}"), fix);
                    } else if !matches!(name, "watch" | "bind" | "unbind") {
                        // Read keys are listened to as a bind line's are (watch keeps the default job).
                        self.inputs.push(key.to_ascii_lowercase());
                    }
                }
            }
            "get_setting" | "set_setting" => {
                let Some((setting, line)) = text(0) else { return };
                match self.schema.setting(&setting) {
                    Some(want) if name == "set_setting" => {
                        if let Some(&got) = types.get(1) {
                            self.property_value(true, &setting, want.ty, got, line);
                        }
                    }
                    Some(_) => {}
                    None => {
                        let all = self.schema.settings();
                        let hint = did_you_mean(&setting, all.iter().copied());
                        let what = format!("there is no setting called {setting}{hint}");
                        self.error(line, "unknown_property", what, format!("settings: {}", all.join(", ")));
                    }
                }
            }
            "get_sound" | "set_sound" | "get_bus" | "set_bus" | "get_ui" | "set_ui" | "get_timer" | "set_timer"
            | "get_track" | "set_track" => {
                use super::host::Table;
                let table = Table::ALL.into_iter().find(|t| name[4..] == *t.name()).expect("a table's built-in");
                if let Some((ease, line)) = text(4) {
                    self.ease_name(&ease, line);
                }
                if let Some((prop, line)) = text(1) {
                    let known = match table {
                        Table::Ui => self.schema.ui_property(&prop),
                        _ => table.prop(&prop).is_some(),
                    };
                    if !known {
                        let names: Vec<&str> = table.props().iter().map(|p| p.name).collect();
                        let hint = did_you_mean(&prop, names.iter().copied());
                        let what = format!("a {} has no property {prop}{hint}", table.noun());
                        let more = if table == Table::Ui { ", or a line a .ui file may hold" } else { "" };
                        self.error(line, "unknown_property", what, format!("properties: {}{more}", names.join(", ")));
                    }
                }
                if table == Table::Bus {
                    let Some((bus, line)) = text(0) else { return };
                    // A game declares its own buses: the name is checked against them
                    // when it runs (with a guess); here only that it can be a bus name.
                    if let Err((_, what, fix)) = crate::audio::bus_name(&bus) {
                        let buses = self.schema.buses().join(", ");
                        self.error(line, "unknown_property", what, format!("{fix} (every game has {buses})"));
                    }
                }
            }
            "ui" => {
                if let Some((action, line)) = text(0) {
                    if let Err((what, fix)) = self.schema.ui_action(&action) {
                        self.error(line, "command", format!("ui(\"{action}\"): {what}"), fix);
                    }
                }
            }
            "run" => {
                if let Some((command, line)) = text(0) {
                    if let Err((what, fix)) = self.schema.command(&command) {
                        self.error(line, "command", format!("run(\"{command}\"): {what}"), fix);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn assign(&mut self, target: &Expr, value: &Expr) {
        let line = target.line;
        match &target.kind {
            ExprKind::Name(name) => {
                if let Some(i) = self.local(name) {
                    if self.f.locals[i].loop_var {
                        self.error(
                            line,
                            "loop_var",
                            format!("setting {name} doesn't change the loop"),
                            "use a while loop, or another local",
                        );
                    }
                    let reg = self.f.locals[i].reg;
                    let ty = self.expr(value, reg);
                    let local = &mut self.f.locals[i];
                    local.ty = if local.ty == ty || local.ty == Type::Nil { ty } else { Type::Any };
                } else if name == "self" {
                    self.error(line, "builtin_name", "self can't be changed", "keep the object in another local");
                } else if let Some(g) = self.global(name) {
                    let r = self.temp();
                    let ty = self.expr(value, r);
                    if self.globals[g].ty != ty {
                        self.globals[g].ty = if self.globals[g].ty == Type::Nil { ty } else { Type::Any };
                    }
                    self.line = line;
                    self.emit(Op::SetGlobal(g as u16, r));
                    if self.f.is_main && !self.globals[g].declared {
                        let at = self.globals[g].line;
                        self.error(
                            line,
                            "before_local",
                            format!("{name} is set before its local on line {at}"),
                            "move the local above this line",
                        );
                    }
                } else if self.function(name).is_some() || builtins::find(name).is_some() || name == "pi" {
                    self.error(
                        line,
                        "builtin_name",
                        format!("{name} is a function, not a value to set"),
                        "use another name",
                    );
                } else {
                    let names: Vec<String> = self
                        .globals
                        .iter()
                        .map(|g| g.name.clone())
                        .chain(self.f.locals.iter().map(|l| l.name.clone()))
                        .collect();
                    let hint = did_you_mean(name, names.iter().map(String::as_str));
                    self.error(
                        line,
                        "not_declared",
                        format!("{name} is not declared{hint}"),
                        format!("declare it: local {name} = ..."),
                    );
                }
            }
            ExprKind::Field(obj, name) => {
                let (r, ty) = self.expr_any(obj);
                let want = self.field_type(ty, name, line, true);
                let (v, got) = self.expr_any(value);
                self.property_value(ty == Type::Object, name, want, got, line);
                if name == "tags" {
                    super::world_check::tags_written(self, value);
                }
                let k = self.constant(super::value::Value::text(name));
                self.line = line;
                self.emit(Op::SetField(r, k, v));
            }
            ExprKind::Index(list, index) => {
                let (r, _) = self.expr_any(list);
                if matches!(index.kind, ExprKind::Num(n) if n <= 0.0) {
                    self.error(index.line, "index_zero", "list positions start at 1", "the first item is list[1]");
                }
                let (ri, _) = self.expr_any(index);
                let (v, _) = self.expr_any(value);
                self.line = line;
                self.emit(Op::SetIndex(r, ri, v));
            }
            _ => self.error(line, "syntax", "only a name, a .field or a [key] can be set", "write name = value"),
        }
    }
}
