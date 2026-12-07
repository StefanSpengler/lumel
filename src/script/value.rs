//! Script values: nil, bool, number (f64), text, vec (3 numbers, a value
//! like a number), list and map (shared, changed in place), object handles
//! and functions. Lists and maps compare by identity, everything else by
//! value. Maps keep insertion order; lookups in a big map go through an
//! index with a fixed hasher, so nothing about them depends on the run.
//! Dropping a deeply nested list or map never recurses (`Drop` below), and
//! printing one stops at [`PRINT_DEPTH`], so no value can overflow the stack.

use super::host::{ObjectId, Type};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// The most items a list or map may hold, and bytes a text may have, so a
/// script that keeps growing one stops with an error instead of eating memory.
pub const MAX_ITEMS: usize = 1 << 20;
pub const MAX_TEXT: usize = 1 << 20;
/// How deep `str` looks into lists inside lists.
pub const PRINT_DEPTH: usize = 6;

#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Vec([f64; 3]),
    List(Rc<List>),
    Map(Rc<Map>),
    Obj(ObjectId),
    /// A function of the script, by its index in the program.
    Func(u16),
}

/// A list: values from position 1.
#[derive(Debug, Default)]
pub struct List(pub RefCell<Vec<Value>>);

/// A map key: the values that can be one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Bool(bool),
    /// The number's bits (-0 is stored as 0).
    Num(u64),
    Str(Rc<str>),
    Obj(ObjectId),
}

/// FNV-1a: a fixed hasher, so a map's speed is the same every run.
#[derive(Default)]
pub struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for b in bytes {
            h = (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

/// Maps up to this size are searched in order; bigger ones keep an index.
const SMALL_MAP: usize = 8;

/// A map in insertion order.
#[derive(Debug, Default)]
pub struct Map(pub RefCell<MapData>);

#[derive(Debug, Default)]
pub struct MapData {
    pub entries: Vec<(Key, Value)>,
    index: HashMap<Key, usize, BuildHasherDefault<Fnv>>,
}

impl MapData {
    pub fn position(&self, key: &Key) -> Option<usize> {
        if self.entries.len() <= SMALL_MAP {
            self.entries.iter().position(|(k, _)| k == key)
        } else {
            self.index.get(key).copied()
        }
    }

    pub fn get(&self, key: &Key) -> Option<&Value> {
        self.position(key).map(|i| &self.entries[i].1)
    }

    /// Sets the value (a new key goes last). `Err` when the map is full.
    pub fn set(&mut self, key: Key, value: Value) -> Result<(), String> {
        if let Some(i) = self.position(&key) {
            self.entries[i].1 = value;
            return Ok(());
        }
        if self.entries.len() >= MAX_ITEMS {
            return Err(format!("a map can hold at most {MAX_ITEMS} keys"));
        }
        self.entries.push((key.clone(), value));
        let n = self.entries.len();
        if n == SMALL_MAP + 1 {
            self.index = self.entries.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).collect();
        } else if n > SMALL_MAP + 1 {
            self.index.insert(key, n - 1);
        }
        Ok(())
    }

    /// Removes a key, keeping the others in order; returns its value.
    pub fn remove(&mut self, key: &Key) -> Option<Value> {
        let i = self.position(key)?;
        let (_, value) = self.entries.remove(i);
        if self.entries.len() > SMALL_MAP {
            self.index.remove(key);
            for (j, (k, _)) in self.entries.iter().enumerate().skip(i) {
                self.index.insert(k.clone(), j);
            }
        } else {
            self.index.clear();
        }
        Some(value)
    }
}

impl Value {
    pub fn text(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    pub fn list(items: Vec<Value>) -> Value {
        Value::List(Rc::new(List(RefCell::new(items))))
    }

    pub fn ty(&self) -> Type {
        match self {
            Value::Nil => Type::Nil,
            Value::Bool(_) => Type::Bool,
            Value::Num(_) => Type::Number,
            Value::Str(_) => Type::Text,
            Value::Vec(_) => Type::Vec,
            Value::List(_) => Type::List,
            Value::Map(_) => Type::Map,
            Value::Obj(_) => Type::Object,
            Value::Func(_) => Type::Function,
        }
    }

    /// The value as a map key, or the reason it can't be one.
    pub fn key(&self) -> Result<Key, String> {
        match self {
            Value::Bool(b) => Ok(Key::Bool(*b)),
            Value::Num(n) => Ok(Key::Num(if *n == 0.0 { 0 } else { n.to_bits() })),
            Value::Str(s) => Ok(Key::Str(s.clone())),
            Value::Obj(o) => Ok(Key::Obj(*o)),
            other => {
                Err(format!("a {} can't be a map key (keys are text, numbers, bools or objects)", other.ty().name()))
            }
        }
    }

    /// `==`: by value, but lists and maps by identity; different types are unequal.
    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Vec(a), Value::Vec(b)) => a == b,
            (Value::List(a), Value::List(b)) => Rc::ptr_eq(a, b),
            (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b),
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (Value::Func(a), Value::Func(b)) => a == b,
            _ => false,
        }
    }
}

impl From<Key> for Value {
    fn from(key: Key) -> Value {
        match key {
            Key::Bool(b) => Value::Bool(b),
            Key::Num(bits) => Value::Num(f64::from_bits(bits)),
            Key::Str(s) => Value::Str(s),
            Key::Obj(o) => Value::Obj(o),
        }
    }
}

/// A number as scripts print it: whole numbers without a point, others in
/// the shortest form that reads back the same, very big or small ones with
/// an exponent.
pub fn number_text(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else if n.abs() >= 1e15 || n.abs() < 1e-4 {
        format!("{n:e}")
    } else {
        format!("{n}")
    }
}

/// How `str` and `print` show a value; `name` gives an object's name. A
/// list or map stops adding items once the text passes [`MAX_TEXT`] (a list
/// holding itself many times would otherwise print gigabytes).
pub fn show(value: &Value, name: &mut dyn FnMut(ObjectId) -> String, functions: &[String], out: &mut String) {
    show_at(value, name, functions, out, 0)
}

fn show_at(value: &Value, name: &mut dyn FnMut(ObjectId) -> String, f: &[String], out: &mut String, depth: usize) {
    match value {
        Value::Nil => out.push_str("nil"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => out.push_str(&number_text(*n)),
        Value::Str(s) if depth == 0 => out.push_str(s),
        Value::Str(s) => {
            out.push('"');
            out.push_str(s);
            out.push('"');
        }
        Value::Vec(v) => {
            out.push_str(&format!("vec({}, {}, {})", number_text(v[0]), number_text(v[1]), number_text(v[2])))
        }
        Value::Obj(o) => out.push_str(&name(*o)),
        Value::Func(i) => out.push_str(&format!("function {}", f.get(*i as usize).map_or("?", |s| s))),
        Value::List(_) | Value::Map(_) if depth >= PRINT_DEPTH => out.push_str("..."),
        Value::List(l) => {
            out.push('[');
            for (i, item) in l.0.borrow().iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if out.len() > MAX_TEXT {
                    out.push_str("...");
                    break;
                }
                show_at(item, name, f, out, depth + 1);
            }
            out.push(']');
        }
        Value::Map(m) => {
            out.push('{');
            for (i, (k, v)) in m.0.borrow().entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if out.len() > MAX_TEXT {
                    out.push_str("...");
                    break;
                }
                match k {
                    Key::Str(s) if is_name(s) => out.push_str(s),
                    _ => {
                        out.push('[');
                        show_at(&Value::from(k.clone()), name, f, out, depth + 1);
                        out.push(']');
                    }
                }
                out.push_str(" = ");
                show_at(v, name, f, out, depth + 1);
            }
            out.push('}');
        }
    }
}

/// Whether `s` could be written as a name (so `{a = 1}` prints as written).
pub fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Takes the items out of lists and maps nobody else holds, and drops them
/// one by one: nesting a million lists deep can't overflow the stack.
fn drop_flat(mut pending: Vec<Value>) {
    while let Some(v) = pending.pop() {
        match v {
            Value::List(rc) => {
                if let Ok(list) = Rc::try_unwrap(rc) {
                    pending.append(&mut list.0.borrow_mut());
                }
            }
            Value::Map(rc) => {
                if let Ok(map) = Rc::try_unwrap(rc) {
                    let entries = std::mem::take(&mut map.0.borrow_mut().entries);
                    pending.extend(entries.into_iter().map(|(_, v)| v));
                }
            }
            _ => {}
        }
    }
}

impl Drop for List {
    fn drop(&mut self) {
        let items = std::mem::take(self.0.get_mut());
        if items.iter().any(|v| matches!(v, Value::List(_) | Value::Map(_))) {
            drop_flat(items);
        }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        let entries = std::mem::take(&mut self.0.get_mut().entries);
        if entries.iter().any(|(_, v)| matches!(v, Value::List(_) | Value::Map(_))) {
            drop_flat(entries.into_iter().map(|(_, v)| v).collect());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_short() {
        assert_eq!(number_text(3.0), "3");
        assert_eq!(number_text(-0.5), "-0.5");
        assert_eq!(number_text(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(number_text(1e300), "1e300");
        assert_eq!(number_text(1.5e-7), "1.5e-7");
    }

    #[test]
    fn maps_keep_order_through_the_index() {
        let mut m = MapData::default();
        for i in 0..20 {
            m.set(Value::Num(i as f64).key().unwrap(), Value::Num(i as f64 * 2.0)).unwrap();
        }
        m.remove(&Value::Num(3.0).key().unwrap());
        m.set(Value::Num(3.0).key().unwrap(), Value::Nil).unwrap();
        let order: Vec<f64> = m
            .entries
            .iter()
            .map(|(k, _)| Value::from(k.clone()))
            .map(|v| match v {
                Value::Num(n) => n,
                _ => -1.0,
            })
            .collect();
        assert_eq!(order[2..4], [2.0, 4.0]);
        assert_eq!(*order.last().unwrap(), 3.0);
        assert!(matches!(m.get(&Value::Num(19.0).key().unwrap()), Some(Value::Num(n)) if *n == 38.0));
        assert_eq!(Value::Num(-0.0).key().unwrap(), Value::Num(0.0).key().unwrap());
    }

    #[test]
    fn deep_nesting_drops_without_recursion() {
        let mut v = Value::list(vec![]);
        for _ in 0..1_000_000 {
            v = Value::list(vec![v]);
        }
        drop(v);
    }

    #[test]
    fn a_list_inside_itself_prints_with_a_cut() {
        let l = Value::list(vec![Value::Num(1.0)]);
        if let Value::List(rc) = &l {
            rc.0.borrow_mut().push(l.clone());
        }
        let mut out = String::new();
        show(&l, &mut |_| String::new(), &[], &mut out);
        assert!(out.starts_with("[1, [1, [1,") && out.contains("..."), "{out}");
        if let Value::List(rc) = &l {
            rc.0.borrow_mut().clear(); // break the cycle so the test doesn't leak
        }
    }
}
