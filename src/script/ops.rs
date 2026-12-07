//! The VM's slower paths: operators on vecs and texts, conditions,
//! indexing lists and maps, and fields of objects (through the host), maps
//! and vecs. Each returns the message a script sees when the values don't fit.

use super::builtins::position;
use super::host::Host;
use super::types::condition_fix;
use super::value::{number_text, MapData, Value, MAX_ITEMS, MAX_TEXT};
use std::rc::Rc;

fn cant(verb: &str, a: &Value, b: &Value, fix: &str) -> String {
    format!("can't {verb} a {} and a {} ({fix})", a.ty().name(), b.ty().name())
}

/// Extra budget for work that grows with a text's length (comparing,
/// hashing, counting its letters): one instruction per 64 bytes.
pub fn cost(v: &Value) -> u64 {
    match v {
        Value::Str(s) => s.len() as u64 / 64,
        _ => 0,
    }
}

/// Extra budget for setting a map key to nil: removing it moves every later
/// key (the same as the `remove` built-in charges).
pub fn removal_cost(target: &Value, value: &Value) -> u64 {
    match (target, value) {
        (Value::Map(m), Value::Nil) => m.0.borrow().entries.len() as u64 / 8,
        _ => 0,
    }
}

pub fn not_finite(x: f64, y: f64) -> String {
    format!("{} and {} give a number too big to keep", number_text(x), number_text(y))
}

fn finite(v: [f64; 3]) -> Result<Value, String> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(Value::Vec(v))
    } else {
        Err("a vec part became too big to keep".into())
    }
}

pub fn add(a: &Value, b: &Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Vec(p), Value::Vec(q)) => finite([p[0] + q[0], p[1] + q[1], p[2] + q[2]]),
        (Value::Str(_), _) | (_, Value::Str(_)) => Err(cant("add", a, b, "join text with ..")),
        _ => Err(cant("add", a, b, "add numbers to numbers and vecs to vecs")),
    }
}

pub fn sub(a: &Value, b: &Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Vec(p), Value::Vec(q)) => finite([p[0] - q[0], p[1] - q[1], p[2] - q[2]]),
        _ => Err(cant("subtract", a, b, "subtract numbers from numbers and vecs from vecs")),
    }
}

pub fn mul(a: &Value, b: &Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Vec(v), Value::Num(k)) | (Value::Num(k), Value::Vec(v)) => finite([v[0] * k, v[1] * k, v[2] * k]),
        _ => Err(cant("multiply", a, b, "dot(a, b) or cross(a, b) for two vecs")),
    }
}

pub fn div(a: &Value, b: &Value) -> Result<Value, String> {
    match (a, b) {
        (Value::Vec(v), Value::Num(k)) if *k != 0.0 => finite([v[0] / k, v[1] / k, v[2] / k]),
        (Value::Vec(_), Value::Num(_)) => Err("division by zero".into()),
        _ => Err(cant("divide", a, b, "divide numbers, or a vec by a number")),
    }
}

pub fn modulo(a: &Value, b: &Value) -> Result<Value, String> {
    Err(cant("take % of", a, b, "% takes two numbers"))
}

/// `a .. b` for texts and numbers.
pub fn concat(a: &Value, b: &Value, _functions: &[String]) -> Result<Rc<str>, String> {
    let part = |v: &Value| match v {
        Value::Str(s) => Ok(s.to_string()),
        Value::Num(n) => Ok(number_text(*n)),
        other => Err(format!("can't join a {} with .. (turn it into text with str(x))", other.ty().name())),
    };
    let (x, y) = (part(a)?, part(b)?);
    if x.len() + y.len() > MAX_TEXT {
        return Err(format!("a text can be at most {MAX_TEXT} bytes"));
    }
    Ok(Rc::from(x + &y))
}

/// `a < b` (or `<=`) for two numbers or two texts.
pub fn less(a: &Value, b: &Value, or_equal: bool) -> Result<bool, String> {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => Ok(*x < *y || or_equal && x == y),
        (Value::Str(x), Value::Str(y)) => Ok(*x < *y || or_equal && x == y),
        _ => Err(cant("compare", a, b, "compare two numbers or two texts")),
    }
}

/// A condition's value: true, false, nil, objects and functions only.
pub fn truth(v: &Value) -> Result<bool, String> {
    match v {
        Value::Nil | Value::Bool(false) => Ok(false),
        Value::Bool(true) | Value::Obj(_) | Value::Func(_) => Ok(true),
        other => Err(format!("a {} is not true or false ({})", other.ty().name(), condition_fix(other.ty()))),
    }
}

pub fn for_numbers(i: &Value, limit: &Value, step: &Value) -> String {
    let names: Vec<&str> = [i, limit, step].iter().map(|v| v.ty().name()).collect();
    format!("for needs numbers, got {}", names.join(", "))
}

/// A `{...}` literal from key, value register pairs (a nil value leaves the key out).
pub fn map_literal(pairs: &[Value]) -> Result<Value, String> {
    let mut data = MapData::default();
    for pair in pairs.chunks(2) {
        if !matches!(pair[1], Value::Nil) {
            data.set(pair[0].key()?, pair[1].clone())?;
        }
    }
    Ok(Value::Map(Rc::new(super::value::Map(std::cell::RefCell::new(data)))))
}

fn nil_message(what: &str) -> String {
    format!("{what} nil (find gives nil when no object has the name; a map gives nil for a missing key)")
}

/// `a[i]`.
pub fn index(a: &Value, i: &Value) -> Result<Value, String> {
    match (a, i) {
        (Value::List(l), Value::Num(n)) => {
            let items = l.0.borrow();
            Ok(items[position(*n, items.len(), 0)?].clone())
        }
        (Value::List(_), other) => Err(format!("list positions are numbers, not a {}", other.ty().name())),
        (Value::Map(m), key) => Ok(m.0.borrow().get(&key.key()?).cloned().unwrap_or_default()),
        (Value::Nil, _) => Err(nil_message("can't look inside")),
        (other, _) => Err(format!("a {} can't be indexed with [ ]", other.ty().name())),
    }
}

/// `a[i] = v`. A list grows by one when `i` is one past its end; a nil
/// value removes a map's key.
pub fn set_index(a: &Value, i: &Value, v: Value) -> Result<(), String> {
    match (a, i) {
        (Value::List(l), Value::Num(n)) => {
            let mut items = l.0.borrow_mut();
            let at = position(*n, items.len(), 1)?;
            if at == items.len() {
                if items.len() >= MAX_ITEMS {
                    return Err(format!("a list can hold at most {MAX_ITEMS} items"));
                }
                items.push(v);
            } else {
                items[at] = v;
            }
            Ok(())
        }
        (Value::List(_), other) => Err(format!("list positions are numbers, not a {}", other.ty().name())),
        (Value::Map(m), key) => {
            let key = key.key()?;
            let mut data = m.0.borrow_mut();
            match v {
                Value::Nil => {
                    data.remove(&key);
                    Ok(())
                }
                v => data.set(key, v),
            }
        }
        (Value::Nil, _) => Err(nil_message("can't set inside")),
        (other, _) => Err(format!("a {} can't be indexed with [ ]", other.ty().name())),
    }
}

fn name_of(k: &Value) -> &str {
    match k {
        Value::Str(s) => s,
        _ => "?",
    }
}

/// `a.name`: an object's property, a map's key, a vec's part.
pub fn field(a: &Value, k: &Value, host: &mut dyn Host) -> Result<Value, String> {
    let name = name_of(k);
    match a {
        Value::Obj(o) => host.get(*o, name),
        Value::Map(m) => Ok(m.0.borrow().get(&k.key()?).cloned().unwrap_or_default()),
        Value::Vec(v) => match name {
            "x" => Ok(Value::Num(v[0])),
            "y" => Ok(Value::Num(v[1])),
            "z" => Ok(Value::Num(v[2])),
            _ => Err(format!("a vec has x, y and z, not {name}")),
        },
        Value::Nil => Err(nil_message(&format!("can't read .{name} of"))),
        other => Err(format!("a {} has no .{name}", other.ty().name())),
    }
}

/// `a.name = v`: sets an object's property at once, or a map's key.
pub fn set_field(a: &Value, k: &Value, v: &Value, host: &mut dyn Host) -> Result<(), String> {
    let name = name_of(k);
    match a {
        Value::Obj(o) => host.set(*o, name, v, 0.0, "linear"),
        Value::Map(_) => set_index(a, k, v.clone()),
        Value::Vec(_) => Err("a vec's parts can't be set one by one (make a new one: v = vec(1, v.y, v.z))".into()),
        Value::Nil => Err(nil_message(&format!("can't set .{name} of"))),
        other => Err(format!("a {} has no .{name}", other.ty().name())),
    }
}
