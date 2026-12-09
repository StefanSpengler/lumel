//! The built-in functions: one table, [`BUILTINS`], that the compiler
//! (names, arity, argument types for the check), the VM (running them)
//! and the help test (`help.rs` lists exactly these) all read. A built-in
//! checks its own argument types and returns a message naming itself when
//! one is wrong. Work that grows with a value's size (keys of a big map,
//! inserting into a long list) is charged to the budget through `Ctx::extra`.

use super::host::{Host, Input, Place, Type};
use super::math;
use super::saving;
use super::value::{show, Value, MAX_ITEMS, MAX_TEXT};
use std::rc::Rc;

/// What a built-in may touch while it runs.
pub struct Ctx<'a> {
    pub host: &'a mut dyn Host,
    pub rng: &'a mut u64,
    /// Extra budget the call used (beyond its one instruction).
    pub extra: u64,
    /// The script's function names, for printing function values.
    pub functions: &'a [String],
}

pub type Run = fn(&mut Ctx, &[Value]) -> Result<Value, String>;

pub struct Builtin {
    pub name: &'static str,
    /// One letter per argument: n number, s text, v vec, o object, l list,
    /// m map, a anything; `?` after one makes it optional, `*` at the end
    /// takes any number more.
    pub params: &'static str,
    pub ret: Type,
    pub run: Run,
}

impl Builtin {
    /// (fewest, most) arguments.
    pub fn arity(&self) -> (usize, usize) {
        let letters = self.params.chars().filter(|c| c.is_ascii_alphabetic()).count();
        let optional = self.params.matches('?').count();
        let most = if self.params.ends_with('*') { usize::MAX } else { letters };
        (letters - optional, most)
    }

    /// The type argument `i` should have.
    pub fn param(&self, i: usize) -> Type {
        let letter = self.params.chars().filter(|c| c.is_ascii_alphabetic()).nth(i).unwrap_or('a');
        match letter {
            'n' => Type::Number,
            's' => Type::Text,
            'v' => Type::Vec,
            'o' => Type::Object,
            'l' => Type::List,
            'm' => Type::Map,
            _ => Type::Any,
        }
    }
}

/// The built-in called `name`, by index (into [`BUILTINS`], `world::WORLD`, `clips::CLIPS`, then `routes::ROUTES`).
pub fn find(name: &str) -> Option<u16> {
    all().position(|b| b.name == name).map(|i| i as u16)
}

/// Whether a script may not name its own local, global or function `name`:
/// the built-ins up to `routes::ROUTES`. Those after them (`game_api`,
/// `input_api`, `draw_api`) give way to a script's own name, so scripts
/// written before they came keep working; a script that names one its own
/// can't call that built-in where the name is seen.
pub fn reserved(name: &str) -> bool {
    let first_yielding =
        BUILTINS.len() + super::world::WORLD.len() + super::clips::CLIPS.len() + super::routes::ROUTES.len();
    find(name).is_some_and(|id| (id as usize) < first_yielding)
}

/// Every built-in: [`BUILTINS`], then the world's (`world.rs`: tags and
/// questions), then the clips' and bones' (`clips.rs`), then the walk map's (`routes.rs`), then
/// the game around the world's (`game_api.rs`: sound, UI, timers, settings; `input_api.rs`: keys, chance;
/// `draw_api.rs`: lines and labels to see what a script does).
pub fn all() -> impl Iterator<Item = &'static Builtin> {
    BUILTINS
        .iter()
        .chain(super::world::WORLD.iter())
        .chain(super::clips::CLIPS.iter())
        .chain(super::routes::ROUTES.iter())
        .chain(super::game_api::GAME.iter())
        .chain(super::input_api::INPUT.iter())
        .chain(super::draw_api::DRAW.iter())
}

/// The built-in [`find`] gave.
pub fn get(id: u16) -> &'static Builtin {
    let (id, world) = (id as usize, BUILTINS.len() + super::world::WORLD.len());
    let clips = world + super::clips::CLIPS.len();
    let routes = clips + super::routes::ROUTES.len();
    let game = routes + super::game_api::GAME.len();
    let input = game + super::input_api::INPUT.len();
    match id {
        _ if id < BUILTINS.len() => &BUILTINS[id],
        _ if id < world => &super::world::WORLD[id - BUILTINS.len()],
        _ if id < clips => &super::clips::CLIPS[id - world],
        _ if id < routes => &super::routes::ROUTES[id - clips],
        _ if id < game => &super::game_api::GAME[id - routes],
        _ if id < input => &super::input_api::INPUT[id - game],
        _ => &super::draw_api::DRAW[id - input],
    }
}

/// The longest blend a built-in takes, in seconds (`set`, `set_scene`, the tables' `set_T`; `set_clip` too).
pub const MAX_SECONDS: f64 = 3600.0;

/// The optional SECONDS and EASE at positions `i` and `i + 1` (0 and linear when left off).
pub(super) fn seconds_ease(a: &[Value], i: usize, f: &str) -> Result<(f64, String), String> {
    let seconds = if a.len() > i { num(a, i, f)? } else { 0.0 };
    if !(0.0..=MAX_SECONDS).contains(&seconds) {
        return Err(format!("{f} takes 0 to {MAX_SECONDS} seconds, got {seconds}"));
    }
    let ease = if a.len() > i + 1 { text(a, i + 1, f)?.to_string() } else { "linear".to_string() };
    Ok((seconds, ease))
}

pub(super) fn wrong(f: &str, i: usize, want: &str, got: &Value) -> String {
    format!("{f} needs {want} as value {}, got {}", i + 1, got.ty().name())
}

pub(super) fn num(a: &[Value], i: usize, f: &str) -> Result<f64, String> {
    match a.get(i) {
        Some(Value::Num(n)) => Ok(*n),
        other => Err(wrong(f, i, "a number", other.unwrap_or(&Value::Nil))),
    }
}

pub(super) fn text<'v>(a: &'v [Value], i: usize, f: &str) -> Result<&'v Rc<str>, String> {
    match a.get(i) {
        Some(Value::Str(s)) => Ok(s),
        other => Err(wrong(f, i, "a text", other.unwrap_or(&Value::Nil))),
    }
}

pub(super) fn vec3(a: &[Value], i: usize, f: &str) -> Result<[f64; 3], String> {
    match a.get(i) {
        Some(Value::Vec(v)) => Ok(*v),
        other => Err(wrong(f, i, "a vec", other.unwrap_or(&Value::Nil))),
    }
}

pub(super) fn obj(a: &[Value], i: usize, f: &str) -> Result<super::host::ObjectId, String> {
    match a.get(i) {
        Some(Value::Obj(o)) => Ok(*o),
        Some(Value::Nil) => Err(format!("{f} got nil, not an object (find returns nil when no object has the name)")),
        other => Err(wrong(f, i, "an object", other.unwrap_or(&Value::Nil))),
    }
}

pub(super) fn list<'v>(a: &'v [Value], i: usize, f: &str) -> Result<&'v Rc<super::value::List>, String> {
    match a.get(i) {
        Some(Value::List(l)) => Ok(l),
        other => Err(wrong(f, i, "a list", other.unwrap_or(&Value::Nil))),
    }
}

/// A whole-number position in a list of `len` items (1 to `len + extra`).
pub fn position(n: f64, len: usize, extra: usize) -> Result<usize, String> {
    if n != n.trunc() {
        return Err(format!("list positions are whole numbers, got {n}"));
    }
    if n < 1.0 || n > (len + extra) as f64 {
        let first = if n == 0.0 { " (lists start at 1)" } else { "" };
        return Err(format!("position {n} is outside the list of {len} items{first}"));
    }
    Ok(n as usize - 1)
}

fn n(x: f64) -> Result<Value, String> {
    Ok(Value::Num(x))
}

fn one(f: fn(f64) -> f64, name: &'static str, a: &[Value]) -> Result<Value, String> {
    n(f(num(a, 0, name)?))
}

/// `str(x)`, the text of any value.
pub fn to_text(c: &mut Ctx, v: &Value) -> String {
    let host = &mut *c.host;
    let mut out = String::new();
    show(v, &mut |id| host.name(id), c.functions, &mut out);
    c.extra += out.len() as u64 / 64;
    out
}

fn input(c: &mut Ctx, a: &[Value], how: Input, f: &str) -> Result<Value, String> {
    Ok(Value::Bool(c.host.input(text(a, 0, f)?, how)?))
}

use Type::{Bool, List as L, Nil, Number as N, Object as O, Text as T, Vec as V};

/// Every built-in, in help order.
pub const BUILTINS: [Builtin; 67] = [
    Builtin {
        name: "print",
        params: "*",
        ret: Nil,
        run: |c, a| {
            let line: Vec<String> = a.iter().map(|v| to_text(c, v)).collect();
            c.host.log(&line.join(" "));
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "find",
        params: "s",
        ret: O,
        run: |c, a| Ok(c.host.find(text(a, 0, "find")?).map_or(Value::Nil, Value::Obj)),
    },
    Builtin {
        name: "alive",
        params: "a",
        ret: Bool,
        run: |c, a| match &a[0] {
            Value::Nil => Ok(Value::Bool(false)),
            _ => Ok(Value::Bool(c.host.alive(obj(a, 0, "alive")?))),
        },
    },
    Builtin {
        name: "get",
        params: "os",
        ret: Type::Any,
        run: |c, a| c.host.get(obj(a, 0, "get")?, text(a, 1, "get")?),
    },
    Builtin {
        name: "set",
        params: "osan?s?",
        ret: Nil,
        run: |c, a| {
            let (seconds, ease) = seconds_ease(a, 3, "set")?;
            c.host.set(obj(a, 0, "set")?, text(a, 1, "set")?, &a[2], seconds, &ease)?;
            Ok(Value::Nil)
        },
    },
    Builtin { name: "get_scene", params: "s", ret: Type::Any, run: |c, a| c.host.get_scene(text(a, 0, "get_scene")?) },
    Builtin {
        name: "set_scene",
        params: "san?s?",
        ret: Nil,
        run: |c, a| {
            let (seconds, ease) = seconds_ease(a, 2, "set_scene")?;
            c.host.set_scene(text(a, 0, "set_scene")?, &a[1], seconds, &ease)?;
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "get_camera",
        params: "ss",
        ret: Type::Any,
        run: |c, a| c.host.get_camera(text(a, 0, "get_camera")?, text(a, 1, "get_camera")?),
    },
    Builtin {
        name: "set_camera",
        params: "ssan?s?",
        ret: Nil,
        run: |c, a| {
            let seconds = if a.len() > 3 { num(a, 3, "set_camera")? } else { 0.0 };
            if !(0.0..=600.0).contains(&seconds) {
                return Err(format!("set_camera takes 0 to 600 seconds, got {seconds}"));
            }
            let ease = if a.len() > 4 { text(a, 4, "set_camera")?.to_string() } else { "smooth".to_string() };
            c.host.set_camera(text(a, 0, "set_camera")?, text(a, 1, "set_camera")?, &a[2], seconds, &ease)?;
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "camera_names",
        params: "",
        ret: Type::List,
        run: |c, _| Ok(Value::list(c.host.camera_names().iter().map(|n| Value::text(n)).collect())),
    },
    Builtin {
        name: "live_camera",
        params: "",
        ret: Type::Any,
        run: |c, _| Ok(c.host.live_camera().map_or(Value::Nil, |n| Value::text(&n))),
    },
    Builtin {
        name: "get_noise",
        params: "ss",
        ret: Type::Any,
        run: |c, a| c.host.get_noise(text(a, 0, "get_noise")?, text(a, 1, "get_noise")?),
    },
    Builtin {
        name: "set_noise",
        params: "ssan?s?",
        ret: Nil,
        run: |c, a| {
            let seconds = if a.len() > 3 { num(a, 3, "set_noise")? } else { 0.0 };
            if !(0.0..=600.0).contains(&seconds) {
                return Err(format!("set_noise takes 0 to 600 seconds, got {seconds}"));
            }
            let ease = if a.len() > 4 { text(a, 4, "set_noise")?.to_string() } else { "linear".to_string() };
            c.host.set_noise(text(a, 0, "set_noise")?, text(a, 1, "set_noise")?, &a[2], seconds, &ease)?;
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "noise_names",
        params: "",
        ret: Type::List,
        run: |c, _| Ok(Value::list(c.host.noise_names().iter().map(|n| Value::text(n)).collect())),
    },
    Builtin {
        name: "spawn",
        params: "sa",
        ret: O,
        run: |c, a| {
            let at = match &a[1] {
                Value::Vec(v) => Place::Point(*v),
                Value::Obj(o) => Place::Object(*o),
                other => return Err(wrong("spawn", 1, "a vec or an object", other)),
            };
            Ok(Value::Obj(c.host.spawn(text(a, 0, "spawn")?, at)?))
        },
    },
    Builtin {
        name: "destroy",
        params: "o",
        ret: Nil,
        run: |c, a| c.host.destroy(obj(a, 0, "destroy")?).map(|_| Value::Nil),
    },
    Builtin {
        name: "attach",
        params: "oos?",
        ret: Nil,
        run: |c, a| {
            let (child, parent) = (obj(a, 0, "attach")?, obj(a, 1, "attach")?);
            match a.len() > 2 {
                true => c.host.attach_bone(child, parent, text(a, 2, "attach")?),
                false => c.host.attach(child, parent),
            }
            .map(|_| Value::Nil)
        },
    },
    Builtin {
        name: "detach",
        params: "o",
        ret: Nil,
        run: |c, a| c.host.detach(obj(a, 0, "detach")?).map(|_| Value::Nil),
    },
    Builtin {
        name: "part",
        params: "os",
        ret: O,
        run: |c, a| {
            let (o, path) = (obj(a, 0, "part")?, text(a, 1, "part")?);
            let whole = c.host.name(o);
            let name = format!("{whole}.{path}");
            let fix = "a part is an object of the piece it was placed or spawned from, by its name there";
            c.host.find(&name).map(Value::Obj).ok_or_else(|| format!("'{whole}' has no part '{path}' ({fix})"))
        },
    },
    Builtin {
        name: "emit",
        params: "s*",
        ret: Nil,
        run: |c, a| c.host.emit(text(a, 0, "emit")?, &a[1..]).map(|_| Value::Nil),
    },
    Builtin { name: "run", params: "s", ret: Nil, run: |c, a| c.host.run(text(a, 0, "run")?).map(|_| Value::Nil) },
    Builtin {
        name: "impulse",
        params: "ov",
        ret: Nil,
        run: |c, a| c.host.impulse(obj(a, 0, "impulse")?, vec3(a, 1, "impulse")?).map(|_| Value::Nil),
    },
    Builtin {
        name: "set_value",
        params: "sa",
        ret: Nil,
        run: |c, a| match &a[1] {
            Value::Num(_) | Value::Str(_) | Value::Bool(_) | Value::List(_) => {
                c.host.set_value(text(a, 0, "set_value")?, &a[1]).map(|_| Value::Nil)
            }
            other => Err(wrong("set_value", 1, "a number, text, bool or list", other)),
        },
    },
    Builtin { name: "value", params: "s", ret: Type::Any, run: |c, a| Ok(c.host.value(text(a, 0, "value")?)) },
    Builtin { name: "load_scene", params: "s", ret: Nil, run: saving::load_scene },
    Builtin { name: "restart_scene", params: "", ret: Nil, run: saving::restart_scene },
    Builtin { name: "scene", params: "", ret: T, run: saving::scene },
    Builtin { name: "save", params: "sl?", ret: Nil, run: saving::save },
    Builtin { name: "load", params: "s", ret: Bool, run: saving::load },
    Builtin { name: "has_save", params: "s", ret: Bool, run: saving::has_save },
    Builtin { name: "delete_save", params: "s", ret: Bool, run: saving::delete_save },
    Builtin { name: "saves", params: "", ret: L, run: saving::saves },
    Builtin { name: "held", params: "s", ret: Bool, run: |c, a| input(c, a, Input::Held, "held") },
    Builtin { name: "pressed", params: "s", ret: Bool, run: |c, a| input(c, a, Input::Pressed, "pressed") },
    Builtin { name: "step", params: "", ret: N, run: |c, _| n(c.host.step() as f64) },
    Builtin { name: "random", params: "", ret: N, run: |c, _| n(math::random_fraction(c.rng)) },
    Builtin {
        name: "random_int",
        params: "nn",
        ret: N,
        run: |c, a| {
            let (lo, hi) = (num(a, 0, "random_int")?, num(a, 1, "random_int")?);
            if lo != lo.trunc() || hi != hi.trunc() || lo > hi || hi - lo >= 9e15 {
                return Err(format!("random_int needs whole numbers FROM <= TO, got {lo} and {hi}"));
            }
            let span = (hi - lo) as u64 + 1;
            n(lo + ((math::next_random(c.rng) >> 11) % span) as f64)
        },
    },
    Builtin { name: "abs", params: "n", ret: N, run: |_, a| one(f64::abs, "abs", a) },
    Builtin { name: "floor", params: "n", ret: N, run: |_, a| one(f64::floor, "floor", a) },
    Builtin { name: "ceil", params: "n", ret: N, run: |_, a| one(f64::ceil, "ceil", a) },
    Builtin { name: "round", params: "n", ret: N, run: |_, a| one(f64::round, "round", a) },
    Builtin { name: "min", params: "nn", ret: N, run: |_, a| n(num(a, 0, "min")?.min(num(a, 1, "min")?)) },
    Builtin { name: "max", params: "nn", ret: N, run: |_, a| n(num(a, 0, "max")?.max(num(a, 1, "max")?)) },
    Builtin {
        name: "clamp",
        params: "nnn",
        ret: N,
        run: |_, a| {
            let (x, lo, hi) = (num(a, 0, "clamp")?, num(a, 1, "clamp")?, num(a, 2, "clamp")?);
            if lo > hi {
                return Err(format!("clamp needs LOW <= HIGH, got {lo} and {hi}"));
            }
            n(x.max(lo).min(hi))
        },
    },
    Builtin {
        name: "sqrt",
        params: "n",
        ret: N,
        run: |_, a| match num(a, 0, "sqrt")? {
            x if x < 0.0 => Err(format!("sqrt of a negative number ({x})")),
            x => n(x.sqrt()),
        },
    },
    Builtin { name: "pow", params: "nn", ret: N, run: |_, a| n(math::pow(num(a, 0, "pow")?, num(a, 1, "pow")?)) },
    Builtin { name: "sin", params: "n", ret: N, run: |_, a| one(math::sin, "sin", a) },
    Builtin { name: "cos", params: "n", ret: N, run: |_, a| one(math::cos, "cos", a) },
    Builtin { name: "tan", params: "n", ret: N, run: |_, a| one(math::tan, "tan", a) },
    Builtin {
        name: "atan2",
        params: "nn",
        ret: N,
        run: |_, a| n(math::atan2(num(a, 0, "atan2")?, num(a, 1, "atan2")?)),
    },
    Builtin { name: "exp", params: "n", ret: N, run: |_, a| one(math::exp, "exp", a) },
    Builtin {
        name: "log",
        params: "n",
        ret: N,
        run: |_, a| match num(a, 0, "log")? {
            x if x <= 0.0 => Err(format!("log needs a number above 0, got {x}")),
            x => n(math::log(x)),
        },
    },
    Builtin {
        name: "vec",
        params: "nnn",
        ret: V,
        run: |_, a| Ok(Value::Vec([num(a, 0, "vec")?, num(a, 1, "vec")?, num(a, 2, "vec")?])),
    },
    Builtin {
        name: "length",
        params: "v",
        ret: N,
        run: |_, a| {
            let v = vec3(a, 0, "length")?;
            n((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())
        },
    },
    Builtin {
        name: "normalize",
        params: "v",
        ret: V,
        run: |_, a| {
            let v = vec3(a, 0, "normalize")?;
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if len == 0.0 {
                return Err("normalize got vec(0, 0, 0), which has no direction".into());
            }
            Ok(Value::Vec([v[0] / len, v[1] / len, v[2] / len]))
        },
    },
    Builtin {
        name: "dot",
        params: "vv",
        ret: N,
        run: |_, a| {
            let (p, q) = (vec3(a, 0, "dot")?, vec3(a, 1, "dot")?);
            n(p[0] * q[0] + p[1] * q[1] + p[2] * q[2])
        },
    },
    Builtin {
        name: "cross",
        params: "vv",
        ret: V,
        run: |_, a| {
            let (p, q) = (vec3(a, 0, "cross")?, vec3(a, 1, "cross")?);
            Ok(Value::Vec([p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]]))
        },
    },
    Builtin {
        name: "len",
        params: "a",
        ret: N,
        run: |_, a| match &a[0] {
            Value::Str(s) => n(s.chars().count() as f64),
            Value::List(l) => n(l.0.borrow().len() as f64),
            Value::Map(m) => n(m.0.borrow().entries.len() as f64),
            other => Err(wrong("len", 0, "a text, list or map", other)),
        },
    },
    Builtin {
        name: "push",
        params: "la",
        ret: Nil,
        run: |_, a| {
            let mut items = list(a, 0, "push")?.0.borrow_mut();
            if items.len() >= MAX_ITEMS {
                return Err(format!("a list can hold at most {MAX_ITEMS} items"));
            }
            items.push(a[1].clone());
            a[0].holds(&a[1]);
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "pop",
        params: "l",
        ret: Type::Any,
        run: |_, a| Ok(list(a, 0, "pop")?.0.borrow_mut().pop().unwrap_or_default()),
    },
    Builtin {
        name: "insert",
        params: "lna",
        ret: Nil,
        run: |c, a| {
            let mut items = list(a, 0, "insert")?.0.borrow_mut();
            let at = position(num(a, 1, "insert")?, items.len(), 1)?;
            if items.len() >= MAX_ITEMS {
                return Err(format!("a list can hold at most {MAX_ITEMS} items"));
            }
            c.extra += (items.len() - at) as u64 / 8;
            items.insert(at, a[2].clone());
            a[0].holds(&a[2]);
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "remove",
        params: "aa",
        ret: Type::Any,
        run: |c, a| match &a[0] {
            Value::List(l) => {
                let mut items = l.0.borrow_mut();
                let at = position(num(a, 1, "remove")?, items.len(), 0)?;
                c.extra += (items.len() - at) as u64 / 8;
                Ok(items.remove(at))
            }
            Value::Map(m) => {
                let mut data = m.0.borrow_mut();
                c.extra += data.entries.len() as u64 / 8;
                Ok(data.remove(&a[1].key()?).unwrap_or_default())
            }
            other => Err(wrong("remove", 0, "a list or map", other)),
        },
    },
    Builtin {
        name: "keys",
        params: "m",
        ret: L,
        run: |c, a| match &a[0] {
            Value::Map(m) => {
                let data = m.0.borrow();
                c.extra += data.entries.len() as u64 / 8;
                Ok(Value::list(data.entries.iter().map(|(k, _)| Value::from(k.clone())).collect()))
            }
            other => Err(wrong("keys", 0, "a map", other)),
        },
    },
    Builtin {
        name: "has",
        params: "aa",
        ret: Bool,
        run: |c, a| match &a[0] {
            Value::Map(m) => Ok(Value::Bool(m.0.borrow().position(&a[1].key()?).is_some())),
            Value::List(l) => {
                let items = l.0.borrow();
                c.extra += items.len() as u64 / 8;
                Ok(Value::Bool(items.iter().any(|v| v.equals(&a[1]))))
            }
            other => Err(wrong("has", 0, "a map or list", other)),
        },
    },
    Builtin {
        name: "str",
        params: "a",
        ret: T,
        run: |c, a| {
            let s = to_text(c, &a[0]);
            if s.len() > MAX_TEXT {
                return Err(format!("a text can be at most {MAX_TEXT} bytes"));
            }
            Ok(Value::text(&s))
        },
    },
    Builtin {
        name: "num",
        params: "a",
        ret: Type::Any,
        run: |_, a| match &a[0] {
            Value::Num(x) => n(*x),
            Value::Str(s) => Ok(s.trim().parse::<f64>().ok().filter(|x| x.is_finite()).map_or(Value::Nil, Value::Num)),
            other => Err(wrong("num", 0, "a text or number", other)),
        },
    },
    Builtin { name: "type", params: "a", ret: T, run: |_, a| Ok(Value::text(a[0].ty().name())) },
];
