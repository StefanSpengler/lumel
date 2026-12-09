//! The built-ins for keys, the mouse and chance: `released` and `axis` (with
//! `held` and `pressed` in `builtins.rs`), `action` (a move the player makes,
//! whatever button makes it, so a script survives rebinding), `mouse` and `mouse_ray` (the
//! pointer, in the step's input like a key), `watch` (hear a key and keep its
//! default job), `bind`/`unbind` (a `bind` line made while the game runs),
//! and the seeded random numbers `seed`, `random_range`, `pick`, `shuffle`.
//! [`INPUT`] is their table (after `game_api::GAME` in `builtins::all`),
//! [`HELP`] their help.
//!
//! Key names may be worked out while the game runs (`held(keys[i])`): a key
//! first named that way is listened to from then on (it reads false that
//! step), as a key written as a text is from the start. Chance is the
//! script's own stream (`math::next_random`), seeded per object and scene,
//! so a replay draws the same numbers; `seed(N)` starts it again from N.

use super::builtins::{list, num, text, Builtin, Ctx};
use super::host::{Ask, Input, Query, Type};
use super::math;
use super::value::Value;
use crate::help::{line, Section};

fn key(c: &mut Ctx, a: &[Value], i: usize, how: Input, f: &str) -> Result<bool, String> {
    c.host.input(text(a, i, f)?, how)
}

/// A whole number below `n` from the script's stream.
fn below(c: &mut Ctx, n: usize) -> usize {
    ((math::next_random(c.rng) >> 11) % n as u64) as usize
}

use Type::{Any, Bool, Nil, Number as N};

/// The key and chance built-ins, in help order.
pub const INPUT: [Builtin; 12] = [
    Builtin {
        name: "released",
        params: "s",
        ret: Bool,
        run: |c, a| Ok(Value::Bool(key(c, a, 0, Input::Released, "released")?)),
    },
    Builtin {
        name: "axis",
        params: "ss",
        ret: N,
        run: |c, a| {
            let low = key(c, a, 0, Input::Held, "axis")? as i32;
            let high = key(c, a, 1, Input::Held, "axis")? as i32;
            Ok(Value::Num((high - low) as f64))
        },
    },
    Builtin {
        name: "action",
        params: "s",
        ret: Bool,
        run: |c, a| Ok(Value::Bool(c.host.action(text(a, 0, "action")?)?)),
    },
    Builtin { name: "mouse", params: "", ret: Any, run: |c, _| c.host.query(Query::Mouse) },
    Builtin { name: "mouse_ray", params: "", ret: Any, run: |c, _| c.host.query(Query::MouseRay) },
    Builtin {
        name: "watch",
        params: "s",
        ret: Nil,
        run: |c, a| c.host.act(Ask::Watch(text(a, 0, "watch")?)).map(|_| Value::Nil),
    },
    Builtin {
        name: "bind",
        params: "ss",
        ret: Nil,
        run: |c, a| {
            let action = text(a, 1, "bind")?;
            if action.trim().is_empty() {
                return Err("bind needs an action (unbind(KEY) takes a key's bindings away)".into());
            }
            c.host.act(Ask::Bind { key: text(a, 0, "bind")?, action }).map(|_| Value::Nil)
        },
    },
    Builtin {
        name: "unbind",
        params: "s",
        ret: Nil,
        run: |c, a| c.host.act(Ask::Bind { key: text(a, 0, "unbind")?, action: "" }).map(|_| Value::Nil),
    },
    Builtin {
        name: "seed",
        params: "n",
        ret: Nil,
        run: |c, a| {
            let n = num(a, 0, "seed")?;
            if n != n.trunc() || n.abs() >= 9e15 {
                return Err(format!("seed needs a whole number, got {n}"));
            }
            // Mixed once, so seeds 1 and 2 start far apart.
            let mut state = n as i64 as u64;
            *c.rng = math::next_random(&mut state);
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "random_range",
        params: "nn",
        ret: N,
        run: |c, a| {
            let (lo, hi) = (num(a, 0, "random_range")?, num(a, 1, "random_range")?);
            if lo > hi || !(hi - lo).is_finite() {
                return Err(format!("random_range needs FROM <= TO, got {lo} and {hi}"));
            }
            Ok(Value::Num(lo + (hi - lo) * math::random_fraction(c.rng)))
        },
    },
    Builtin {
        name: "pick",
        params: "l",
        ret: Any,
        run: |c, a| {
            let items = list(a, 0, "pick")?.0.borrow();
            if items.is_empty() {
                return Err("pick got an empty list".into());
            }
            let i = below(c, items.len());
            Ok(items[i].clone())
        },
    },
    Builtin {
        name: "shuffle",
        params: "l",
        ret: Nil,
        run: |c, a| {
            let mut items = list(a, 0, "shuffle")?.0.borrow_mut();
            c.extra += items.len() as u64 / 4;
            // Fisher-Yates from the back: every order equally likely.
            for i in (1..items.len()).rev() {
                let j = below(c, i + 1);
                items.swap(i, j);
            }
            Ok(Value::Nil)
        },
    },
];

/// Their help lines.
pub const HELP: Section = Section {
    title: "Keys and chance (KEY: as bind lines name keys; a name worked out while running is heard from then on)",
    lines: &[
        line(
            "released",
            "released(KEY) -> BOOL",
            "whether KEY went up in this step",
            "if released(\"e\") then print(1) end",
        ),
        line(
            "axis",
            "axis(NEGATIVE, POSITIVE) -> NUMBER",
            "-1 while only NEGATIVE is held, 1 while only POSITIVE is, else 0",
            "print(axis(\"left\", \"right\"))",
        ),
        line(
            "action",
            "action(MOVE) -> BOOL",
            "whether the player makes MOVE in this step (forward, back, left, right, jump, down, run, turn-left, \
             turn-right, look-up, look-down), whichever button the scene binds to it",
            "if action(\"jump\") then print(\"up\") end",
        ),
        line(
            "mouse",
            "mouse() -> VEC|nil",
            "where the pointer is, vec(X, Y, 0) in pixels of the picture from its top left (nil until it first moves)",
            "print(mouse())",
        ),
        line(
            "mouse_ray",
            "mouse_ray() -> MAP|nil",
            "the ray from the seen camera through the pointer: {from = VEC, dir = VEC}, for raycast(r.from, r.dir, 100)",
            "print(mouse_ray())",
        ),
        line(
            "watch",
            "watch(KEY)",
            "the scripts hear KEY and it keeps its default job (W still walks); call it at the top level",
            "watch(\"w\")",
        ),
        line(
            "bind",
            "bind(KEY, ACTION)",
            "adds a bind line while the game runs: a command, camera NAME or a UI action (bind lines' words); the same one twice stays one",
            "bind(\"m\", \"toggle map\")",
        ),
        line("unbind", "unbind(KEY)", "takes every binding of KEY away (bind lines' too)", "unbind(\"m\")"),
        line("seed", "seed(N)", "starts this script's random numbers again from the whole number N", "seed(42)"),
        line(
            "random_range",
            "random_range(FROM, TO) -> NUMBER",
            "a number from FROM up to (not including) TO",
            "print(random_range(-1, 1))",
        ),
        line("pick", "pick(LIST) -> VALUE", "one item, each as likely", "print(pick([\"a\", \"b\"]))"),
        line("shuffle", "shuffle(LIST)", "puts the list's items in a random order, in place", "shuffle([1, 2, 3])"),
    ],
};
