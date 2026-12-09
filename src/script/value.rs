//! Script values: nil, bool, number (f64), text, vec (3 numbers, a value
//! like a number), list and map (shared, changed in place), object handles
//! and functions. Lists and maps compare by identity, everything else by
//! value. Maps keep insertion order; lookups in a big map go through an
//! index with a fixed hasher, so nothing about them depends on the run.
//! Dropping a deeply nested list or map never recurses (`Drop` below), and
//! printing one stops at [`PRINT_DEPTH`], so no value can overflow the stack.
//! Lists and maps that hold each other are freed by [`collect_cycles`],
//! which scripts run between calls when due (notes at its code).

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
pub struct List(pub RefCell<Vec<Value>>, Noted);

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
pub struct Map(pub RefCell<MapData>, Noted);

/// Whether a list or map is in the notes [`collect_cycles`] reads: it is
/// once it holds a list or map (only those can be part of a cycle).
#[derive(Debug, Default)]
pub struct Noted(std::cell::Cell<bool>);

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

    /// A new list (every list and map is made here, so [`collect_cycles`] can see it).
    #[inline]
    pub fn list(items: Vec<Value>) -> Value {
        let holds = items.iter().any(Value::is_container);
        let list = Value::List(Rc::new(List(RefCell::new(items), Noted::default())));
        if holds {
            list.note();
        }
        list
    }

    /// A new map.
    #[inline]
    pub fn map(data: MapData) -> Value {
        let holds = data.entries.iter().any(|(_, v)| v.is_container());
        let map = Value::Map(Rc::new(Map(RefCell::new(data), Noted::default())));
        if holds {
            map.note();
        }
        map
    }

    #[inline]
    fn is_container(&self) -> bool {
        matches!(self, Value::List(_) | Value::Map(_))
    }

    /// `item` goes into this list or map: if it is a list or map, this one
    /// could now be part of a cycle, so [`collect_cycles`] looks at it. Every
    /// write of a value into a list or map calls this.
    #[inline]
    pub fn holds(&self, item: &Value) {
        if item.is_container() {
            self.note();
        }
    }

    #[cold]
    fn note(&self) {
        match self {
            Value::List(l) if !l.1 .0.replace(true) => track(Tracked::List(Rc::downgrade(l))),
            Value::Map(m) if !m.1 .0.replace(true) => track(Tracked::Map(Rc::downgrade(m))),
            _ => {}
        }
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

// Cycles. A list holding itself (`push(l, l)`), or two holding each other,
// keep their counts above zero after the script lets go: plain counting
// never frees them. Only a list or map that holds a list or map can be in
// a cycle, so one is noted the first time it does ([`Value::holds`], and
// as it is made; a weak note: it doesn't keep one alive), and lists of
// numbers or texts cost nothing. [`collect_cycles`] finds the noted ones
// held only by each other, by counting (as CPython's collector does): one
// whose count is more than the times other noted ones hold it is held from
// outside (a script's variables, the stack, the game, a list not noted), so
// it and all it reaches stay; the rest are only a cycle's, and are emptied,
// which frees them. It needs no list of roots, and a missed holder only
// keeps something alive, never frees it. Scripts run it between calls once
// as many were noted as there were live ones ([`collect_cycles_if_due`]):
// its cost is spread over the noting.

enum Tracked {
    List(std::rc::Weak<List>),
    Map(std::rc::Weak<Map>),
}

impl Tracked {
    fn value(&self) -> Option<Value> {
        match self {
            Tracked::List(w) => w.upgrade().map(Value::List),
            Tracked::Map(w) => w.upgrade().map(Value::Map),
        }
    }

    fn alive(&self) -> bool {
        match self {
            Tracked::List(w) => w.strong_count() > 0,
            Tracked::Map(w) => w.strong_count() > 0,
        }
    }
}

/// The notes of this thread's lists and maps, when to drop the notes of
/// freed ones, and how many were made since the last collection.
struct Notes {
    all: Vec<Tracked>,
    prune_at: usize,
    made: usize,
    collect_at: usize,
}

/// The fewest notes kept before freed ones are dropped, and new lists before a collection.
const FIRST_NOTES: usize = 4096;

thread_local! {
    static NOTES: RefCell<Notes> = const {
        RefCell::new(Notes { all: Vec::new(), prune_at: FIRST_NOTES, made: 0, collect_at: FIRST_NOTES })
    };
}

fn track(t: Tracked) {
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        n.all.push(t);
        n.made += 1;
        // Notes of freed lists go once they double, so they never outgrow the live ones much.
        if n.all.len() >= n.prune_at {
            n.all.retain(Tracked::alive);
            n.prune_at = (n.all.len() * 2).max(FIRST_NOTES);
        }
    });
}

/// Lists and maps alive on this thread now that hold (or held) lists or maps: the ones a cycle can be made of.
pub fn live_lists_and_maps() -> usize {
    NOTES.with(|n| n.borrow().all.iter().filter(|t| t.alive()).count())
}

/// Many lists and maps may just have been let go at once (a script
/// dropped or reloaded): the next [`collect_cycles_if_due`] collects,
/// however few were noted since the last, so a cycle that was dropped can't
/// wait for a count a quieter scene never reaches.
pub fn collect_soon() {
    // (Not while the thread ends: then nothing is left to collect for.)
    let _ = NOTES.try_with(|n| {
        let mut n = n.borrow_mut();
        n.made = n.made.max(n.collect_at);
    });
}

/// [`collect_cycles`] once enough lists and maps were made since the last.
#[inline]
pub fn collect_cycles_if_due() {
    let due = NOTES.with(|n| {
        let n = n.borrow();
        n.made >= n.collect_at
    });
    if due {
        collect_cycles();
    }
}

/// The address a list or map is known by here.
fn address(v: &Value) -> Option<usize> {
    match v {
        Value::List(l) => Some(Rc::as_ptr(l) as *const () as usize),
        Value::Map(m) => Some(Rc::as_ptr(m) as *const () as usize),
        _ => None,
    }
}

fn strong(v: &Value) -> usize {
    match v {
        Value::List(l) => Rc::strong_count(l),
        Value::Map(m) => Rc::strong_count(m),
        _ => 0,
    }
}

/// Frees the lists and maps only cycles hold (see the notes above); gives how many.
/// Safe at any point: one borrowed now is held from outside, and if any
/// can't be read the collection stops without freeing anything.
pub fn collect_cycles() -> usize {
    // (Called as a scene's scripts drop too: not once the thread's notes are gone.)
    let Ok(all) = NOTES.try_with(|n| {
        let mut n = n.borrow_mut();
        n.all.retain(Tracked::alive);
        n.made = 0;
        n.all.iter().filter_map(Tracked::value).collect::<Vec<Value>>()
    }) else {
        return 0;
    };
    let index: HashMap<usize, usize, BuildHasherDefault<Fnv>> =
        all.iter().enumerate().filter_map(|(i, v)| Some((address(v)?, i))).collect();
    // Who holds whom, as edges from each to the noted lists and maps in it.
    let (mut starts, mut edges) = (Vec::with_capacity(all.len() + 1), Vec::new());
    for v in &all {
        starts.push(edges.len());
        let mut add = |item: &Value| {
            if let Some(&j) = address(item).and_then(|a| index.get(&a)) {
                edges.push(j);
            }
        };
        match v {
            Value::List(l) => match l.0.try_borrow() {
                Ok(items) => items.iter().for_each(&mut add),
                Err(_) => return 0,
            },
            Value::Map(m) => match m.0.try_borrow() {
                Ok(data) => data.entries.iter().for_each(|(_, v)| add(v)),
                Err(_) => return 0,
            },
            _ => {}
        }
    }
    starts.push(edges.len());
    let mut held_inside = vec![0usize; all.len()];
    for &j in &edges {
        held_inside[j] += 1;
    }
    // Held from outside: more holders than the others plus `all`'s own.
    let mut keep: Vec<bool> = all.iter().zip(&held_inside).map(|(v, &inside)| strong(v) > inside + 1).collect();
    let mut pending: Vec<usize> = (0..all.len()).filter(|&i| keep[i]).collect();
    while let Some(i) = pending.pop() {
        for &j in &edges[starts[i]..starts[i + 1]] {
            if !keep[j] {
                keep[j] = true;
                pending.push(j);
            }
        }
    }
    // The rest are only a cycle's: empty them (the items are dropped after every borrow ends).
    let mut freed = Vec::new();
    for (v, _) in all.iter().zip(&keep).filter(|(_, &k)| !k) {
        match v {
            Value::List(l) => {
                if let Ok(mut items) = l.0.try_borrow_mut() {
                    freed.append(&mut items);
                }
            }
            Value::Map(m) => {
                if let Ok(mut data) = m.0.try_borrow_mut() {
                    freed.extend(std::mem::take(&mut data.entries).into_iter().map(|(_, v)| v));
                    data.index.clear();
                }
            }
            _ => {}
        }
    }
    let count = keep.iter().filter(|k| !**k).count();
    let survivors = all.len() - count;
    drop(freed);
    drop(all);
    let _ = NOTES.try_with(|n| n.borrow_mut().collect_at = survivors.max(FIRST_NOTES));
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the `push` built-in: the list notes what it holds.
    fn push(list: &Value, item: Value) {
        if let Value::List(l) = list {
            list.holds(&item);
            l.0.borrow_mut().push(item);
        }
    }

    #[test]
    fn lists_and_maps_only_cycles_hold_are_freed_and_held_ones_stay() {
        collect_cycles();
        let base = live_lists_and_maps();
        // A list in itself, a list and a map in each other, and a plain list a cycle holds.
        let a = Value::list(Vec::new());
        push(&a, a.clone());
        let (b, mut data) = (Value::list(Vec::new()), MapData::default());
        data.set(Key::Str("plain".into()), Value::list(vec![Value::Num(1.0)])).unwrap();
        data.set(Key::Str("b".into()), b.clone()).unwrap();
        let m = Value::map(data);
        push(&b, m.clone());
        // A cycle a variable still holds, through a map in it.
        let kept = Value::list(Vec::new());
        push(&kept, kept.clone());
        let weak = match &a {
            Value::List(l) => Rc::downgrade(l),
            _ => unreachable!(),
        };
        drop((a, b, m));
        // (The plain list holds no list or map: it is never in the notes, and goes with the map.)
        assert_eq!(live_lists_and_maps(), base + 4, "plain counting frees none of them");
        assert_eq!(collect_cycles(), 3);
        assert_eq!(live_lists_and_maps(), base + 1);
        assert!(weak.upgrade().is_none());
        match &kept {
            Value::List(l) => assert_eq!(l.0.borrow().len(), 1, "a held cycle keeps its items"),
            _ => unreachable!(),
        }
        // Borrowed for reading now (a script mid-loop): nothing is freed, nothing breaks.
        let lock = Value::list(Vec::new());
        push(&lock, lock.clone());
        let guard = match &lock {
            Value::List(l) => l.clone(),
            _ => unreachable!(),
        };
        let reading = guard.0.borrow_mut();
        assert_eq!(collect_cycles(), 0, "a list that can't be read stops the collection");
        drop(reading);
        drop((guard, lock, kept));
        assert_eq!(collect_cycles(), 2);
        assert_eq!(live_lists_and_maps(), base);
    }

    #[test]
    fn ten_thousand_cycles_made_and_dropped_leave_the_count_flat() {
        collect_cycles();
        let base = live_lists_and_maps();
        let mut most = 0;
        for i in 0..10_000 {
            let a = Value::list(Vec::new());
            push(&a, a.clone());
            let mut data = MapData::default();
            data.set(Key::Str("a".into()), a.clone()).unwrap();
            let m = Value::map(data);
            push(&a, m);
            drop(a);
            if i % 100 == 99 {
                collect_cycles_if_due();
            }
            most = most.max(live_lists_and_maps() - base);
        }
        // Collections came as they were due: never more than two rounds' worth alive.
        assert!(most <= 2 * FIRST_NOTES + 200, "{most}");
        collect_cycles();
        assert_eq!(live_lists_and_maps(), base);
        assert!(NOTES.with(|n| n.borrow().all.len()) <= 2 * FIRST_NOTES, "notes of freed lists are dropped");
    }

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
