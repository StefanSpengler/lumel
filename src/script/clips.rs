//! The built-ins for objects whose shape is a moving glTF model: their
//! clips' values (`get_clip`, `set_clip`, `clips`) and their bones (`bones`,
//! `bone`; `attach(CHILD, PARENT, BONE)` rides one, in `builtins.rs`).
//! [`CLIPS`] is their table, read after `world::WORLD` through
//! `builtins::get`; the game answers through [`Host`](super::host::Host)
//! (`game::anim`). Clip values: `weight` (0 to 1) and `speed` (-100 to 100)
//! blend over seconds with an ease, `time` and `loop` change at once,
//! `length` is read-only.

use super::builtins::Builtin;
use super::host::{ObjectId, Type};
use super::value::Value;
use crate::help::{line, Section};

fn text<'v>(f: &str, a: &'v [Value], i: usize) -> Result<&'v str, String> {
    match a.get(i) {
        Some(Value::Str(s)) => Ok(s),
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

fn texts(names: Vec<String>) -> Value {
    Value::list(names.iter().map(|n| Value::text(n)).collect())
}

/// The clip and bone built-ins, in help order.
pub const CLIPS: [Builtin; 5] = [
    Builtin {
        name: "get_clip",
        params: "oss",
        ret: Type::Any,
        run: |c, a| {
            let f = "get_clip";
            c.host.clip(obj(f, a, 0)?, text(f, a, 1)?, text(f, a, 2)?)
        },
    },
    Builtin {
        name: "set_clip",
        params: "ossan?s?",
        ret: Type::Nil,
        run: |c, a| {
            let f = "set_clip";
            let seconds = match a.get(4) {
                None => 0.0,
                Some(Value::Num(n)) if (0.0..=3600.0).contains(n) => *n,
                Some(Value::Num(n)) => return Err(format!("set_clip takes 0 to 3600 seconds, got {n}")),
                Some(v) => return Err(format!("set_clip needs a number of seconds as value 5, got {}", v.ty().name())),
            };
            let ease = if a.len() > 5 { text(f, a, 5)? } else { "linear" };
            c.host.set_clip(obj(f, a, 0)?, text(f, a, 1)?, text(f, a, 2)?, &a[3], seconds, ease)?;
            Ok(Value::Nil)
        },
    },
    Builtin { name: "clips", params: "o", ret: Type::List, run: |c, a| Ok(texts(c.host.clips(obj("clips", a, 0)?)?)) },
    Builtin { name: "bones", params: "o", ret: Type::List, run: |c, a| Ok(texts(c.host.bones(obj("bones", a, 0)?)?)) },
    Builtin {
        name: "bone",
        params: "os",
        ret: Type::Vec,
        run: |c, a| Ok(Value::Vec(c.host.bone(obj("bone", a, 0)?, text("bone", a, 1)?)?)),
    },
];

/// Their help lines.
pub const HELP: Section = Section {
    title: "Clips and bones (objects whose shape is a glTF model with animations or skins; \
            VALUE is weight, speed, time, loop or length)",
    lines: &[
        line(
            "get_clip",
            "get_clip(OBJECT, CLIP, VALUE) -> NUMBER|BOOL",
            "a clip's value now: weight 0 to 1, speed, time in seconds, loop, length in seconds",
            "print(get_clip(self, \"walk\", \"length\"))",
        ),
        line(
            "set_clip",
            "set_clip(OBJECT, CLIP, VALUE, X[, SECONDS[, EASE]])",
            "sets weight (0 to 1) or speed (-100 to 100, negative: backwards), blended over SECONDS with EASE; \
             time (0 to the length) and loop (a bool) at once; the pose follows at this step's end",
            "set_clip(self, \"walk\", \"weight\", 1, 0.3, \"in-out\")",
        ),
        line("clips", "clips(OBJECT) -> LIST", "its clips' names, in the file's order", "print(clips(self))"),
        line("bones", "bones(OBJECT) -> LIST", "its bones' names (every node of its model)", "print(bones(self))"),
        line(
            "bone",
            "bone(OBJECT, BONE) -> VEC",
            "where the bone is in the world now (its pose at the last step); attach(CHILD, OBJECT, BONE) rides it",
            "print(bone(self, \"hand.R\"))",
        ),
    ],
};
