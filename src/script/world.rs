//! The built-ins that pick objects out of the world: tags (`tag`, `untag`,
//! `has_tag`, `tagged`, `first_tagged`, `tags`) and questions (`raycast`,
//! `raycast_all`, `spherecast`, `boxcast`, `overlap_sphere`,
//! `overlap_box`, `nearest`). [`WORLD`] is their table, read with
//! `builtins::BUILTINS` through `builtins::get`; the game answers through
//! [`Host`](super::host::Host) (`game::tags`, `game::queries`).
//!
//! A hit is a map `{object, point, normal, distance, inside}`; a question
//! that finds nothing gives nil (lists: an empty list). The last value of
//! a question is an optional filter map `{tags = [..], without = [..],
//! solid = true, ignore = [..], layers = [..]}`; any other key is an error (the check
//! names it before the game runs, `world_check.rs`). A question costs one
//! instruction plus one for every 4 exact tests (a shape is one, a mesh one
//! per triangle) and one for every answer.

use super::builtins::{Builtin, Ctx};
use super::host::{ObjectId, Type};
use super::value::{Key, Map, MapData, Value};
use std::cell::RefCell;
use std::rc::Rc;

/// One question, in world units (`game::queries::Ask` says what each means).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Question {
    Ray { from: [f64; 3], dir: [f64; 3], max: f64, all: bool },
    Ball { from: [f64; 3], radius: f64, dir: [f64; 3], max: f64 },
    Box { from: [f64; 3], half: [f64; 3], dir: [f64; 3], max: f64 },
    OverlapBall { center: [f64; 3], radius: f64 },
    OverlapBox { center: [f64; 3], half: [f64; 3] },
    Nearest { point: [f64; 3], max: f64 },
}

/// Which objects a question may find (see the module doc).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub tags: Vec<String>,
    pub without: Vec<String>,
    pub solid: Option<bool>,
    pub ignore: Vec<ObjectId>,
    /// Layer names: keep only objects in any of them.
    pub layers: Vec<String>,
}

/// One answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub object: ObjectId,
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub distance: f64,
    pub inside: bool,
}

/// A question's answers (nearest first, or by ID for overlaps) and how many exact tests it made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub hits: Vec<Hit>,
    pub tested: usize,
}

/// The keys a filter map may have.
pub const FILTER_KEYS: [&str; 5] = ["tags", "without", "solid", "ignore", "layers"];

fn text(f: &str, a: &[Value], i: usize) -> Result<Rc<str>, String> {
    match a.get(i) {
        Some(Value::Str(s)) => Ok(s.clone()),
        other => Err(format!("{f} needs a text as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name())),
    }
}

fn obj(f: &str, a: &[Value], i: usize) -> Result<ObjectId, String> {
    match a.get(i) {
        Some(Value::Obj(o)) => Ok(*o),
        Some(Value::Nil) => Err(format!("{f} got nil, not an object (find returns nil when no object has the name)")),
        other => {
            Err(format!("{f} needs an object as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name()))
        }
    }
}

fn vec(f: &str, a: &[Value], i: usize) -> Result<[f64; 3], String> {
    match a.get(i) {
        Some(Value::Vec(v)) => Ok(*v),
        other => Err(format!("{f} needs a vec as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name())),
    }
}

fn num(f: &str, a: &[Value], i: usize) -> Result<f64, String> {
    match a.get(i) {
        Some(Value::Num(n)) => Ok(*n),
        other => {
            Err(format!("{f} needs a number as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name()))
        }
    }
}

/// Texts from a list of texts (or one text).
fn names(f: &str, key: &str, v: &Value) -> Result<Vec<String>, String> {
    let one = |v: &Value| match v {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(format!("{f}'s filter {key} takes names (texts), got a {}", other.ty().name())),
    };
    match v {
        Value::List(l) => l.0.borrow().iter().map(one).collect(),
        v => Ok(vec![one(v)?]),
    }
}

/// The filter map at `a[i]` (none: no filter).
fn filter(f: &str, a: &[Value], i: usize) -> Result<Filter, String> {
    let Some(v) = a.get(i) else { return Ok(Filter::default()) };
    let Value::Map(m) = v else {
        return Err(format!("{f} takes a filter map as value {}, like {{tags = [\"enemy\"]}}", i + 1));
    };
    let mut out = Filter::default();
    for (k, v) in &m.0.borrow().entries {
        let key = match k {
            Key::Str(s) => s.to_string(),
            _ => String::from("that is not a name"),
        };
        match (key.as_str(), v) {
            ("tags", v) => out.tags = names(f, "tags", v)?,
            ("without", v) => out.without = names(f, "without", v)?,
            ("layers", v) => out.layers = names(f, "layers", v)?,
            ("solid", Value::Bool(b)) => out.solid = Some(*b),
            ("solid", other) => {
                return Err(format!("{f}'s filter solid takes true or false, got a {}", other.ty().name()))
            }
            ("ignore", Value::Obj(o)) => out.ignore = vec![*o],
            ("ignore", Value::List(l)) => {
                for item in l.0.borrow().iter() {
                    match item {
                        Value::Obj(o) => out.ignore.push(*o),
                        Value::Nil => {}
                        other => return Err(format!("{f}'s filter ignore takes objects, got a {}", other.ty().name())),
                    }
                }
            }
            ("ignore", Value::Nil) => {}
            ("ignore", other) => return Err(format!("{f}'s filter ignore takes objects, got a {}", other.ty().name())),
            (key, _) => return Err(format!("{f}'s filter has no key {key} (keys: {})", FILTER_KEYS.join(", "))),
        }
    }
    Ok(out)
}

/// A hit as a script holds it.
fn hit_value(h: &Hit) -> Value {
    let mut data = MapData::default();
    let entries = [
        ("object", Value::Obj(h.object)),
        ("point", Value::Vec(h.point)),
        ("normal", Value::Vec(h.normal)),
        ("distance", Value::Num(h.distance)),
        ("inside", Value::Bool(h.inside)),
    ];
    for (k, v) in entries {
        data.set(Key::Str(Rc::from(k)), v).expect("five keys fit");
    }
    Value::Map(Rc::new(Map(RefCell::new(data))))
}

/// Asks `q` with the filter at `a[at]` and charges the budget.
fn ask(c: &mut Ctx, f: &str, q: Question, a: &[Value], at: usize) -> Result<Answer, String> {
    let filter = filter(f, a, at)?;
    let answer = c.host.ask(&q, &filter).map_err(|e| format!("{f}: {e}"))?;
    c.extra += answer.tested as u64 / 4 + answer.hits.len() as u64;
    Ok(answer)
}

/// The first hit as a map, or nil.
fn first(answer: Answer) -> Value {
    answer.hits.first().map_or(Value::Nil, hit_value)
}

fn objects(ids: impl Iterator<Item = ObjectId>) -> Value {
    Value::list(ids.map(Value::Obj).collect())
}

use Type::{Any, Bool, List as L, Nil, Object as O};

/// The world built-ins, in help order.
pub const WORLD: [Builtin; 14] = [
    Builtin {
        name: "tag",
        params: "os",
        ret: Nil,
        run: |c, a| c.host.tag(obj("tag", a, 0)?, &text("tag", a, 1)?, true).map(|_| Value::Nil),
    },
    Builtin {
        name: "untag",
        params: "os",
        ret: Nil,
        run: |c, a| c.host.tag(obj("untag", a, 0)?, &text("untag", a, 1)?, false).map(|_| Value::Nil),
    },
    Builtin {
        name: "has_tag",
        params: "os",
        ret: Bool,
        run: |c, a| Ok(Value::Bool(c.host.has_tag(obj("has_tag", a, 0)?, &text("has_tag", a, 1)?)?)),
    },
    Builtin {
        name: "tagged",
        params: "s",
        ret: L,
        run: |c, a| {
            let ids = c.host.tagged(&text("tagged", a, 0)?);
            c.extra += ids.len() as u64 / 8;
            Ok(objects(ids.into_iter()))
        },
    },
    Builtin {
        name: "objects",
        params: "",
        ret: L,
        run: |c, _| {
            let ids = c.host.objects();
            c.extra += ids.len() as u64 / 8;
            Ok(objects(ids.into_iter()))
        },
    },
    Builtin {
        name: "first_tagged",
        params: "s",
        ret: O,
        run: |c, a| Ok(c.host.tagged(&text("first_tagged", a, 0)?).first().map_or(Value::Nil, |&o| Value::Obj(o))),
    },
    Builtin {
        name: "tags",
        params: "o",
        ret: L,
        run: |c, a| Ok(Value::list(c.host.tags(obj("tags", a, 0)?)?.iter().map(|t| Value::text(t)).collect())),
    },
    Builtin {
        name: "raycast",
        params: "vvnm?",
        ret: Any,
        run: |c, a| {
            let q = Question::Ray {
                from: vec("raycast", a, 0)?,
                dir: vec("raycast", a, 1)?,
                max: num("raycast", a, 2)?,
                all: false,
            };
            Ok(first(ask(c, "raycast", q, a, 3)?))
        },
    },
    Builtin {
        name: "raycast_all",
        params: "vvnm?",
        ret: L,
        run: |c, a| {
            let f = "raycast_all";
            let q = Question::Ray { from: vec(f, a, 0)?, dir: vec(f, a, 1)?, max: num(f, a, 2)?, all: true };
            Ok(Value::list(ask(c, f, q, a, 3)?.hits.iter().map(hit_value).collect()))
        },
    },
    Builtin {
        name: "spherecast",
        params: "vnvnm?",
        ret: Any,
        run: |c, a| {
            let f = "spherecast";
            let q =
                Question::Ball { from: vec(f, a, 0)?, radius: num(f, a, 1)?, dir: vec(f, a, 2)?, max: num(f, a, 3)? };
            Ok(first(ask(c, f, q, a, 4)?))
        },
    },
    Builtin {
        name: "boxcast",
        params: "vvvnm?",
        ret: Any,
        run: |c, a| {
            let f = "boxcast";
            let q = Question::Box { from: vec(f, a, 0)?, half: vec(f, a, 1)?, dir: vec(f, a, 2)?, max: num(f, a, 3)? };
            Ok(first(ask(c, f, q, a, 4)?))
        },
    },
    Builtin {
        name: "overlap_sphere",
        params: "vnm?",
        ret: L,
        run: |c, a| {
            let f = "overlap_sphere";
            let q = Question::OverlapBall { center: vec(f, a, 0)?, radius: num(f, a, 1)? };
            Ok(objects(ask(c, f, q, a, 2)?.hits.iter().map(|h| h.object)))
        },
    },
    Builtin {
        name: "overlap_box",
        params: "vvm?",
        ret: L,
        run: |c, a| {
            let f = "overlap_box";
            let q = Question::OverlapBox { center: vec(f, a, 0)?, half: vec(f, a, 1)? };
            Ok(objects(ask(c, f, q, a, 2)?.hits.iter().map(|h| h.object)))
        },
    },
    Builtin {
        name: "nearest",
        params: "vnm?",
        ret: Any,
        run: |c, a| {
            let q = Question::Nearest { point: vec("nearest", a, 0)?, max: num("nearest", a, 1)? };
            Ok(first(ask(c, "nearest", q, a, 2)?))
        },
    },
];

/// Where each question's filter goes (its position among the values), by name.
pub fn filter_at(name: &str) -> Option<usize> {
    match name {
        "raycast" | "raycast_all" => Some(3),
        "spherecast" | "boxcast" => Some(4),
        "overlap_sphere" | "overlap_box" | "nearest" => Some(2),
        _ => None,
    }
}
