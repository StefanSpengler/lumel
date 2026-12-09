//! The built-ins that ask the scene's walk map (`walkmap` lines; `nav`
//! answers): `route`, `reachable` and `closest_walkable`, and the player's
//! own: `player_at` (where it is, a place to route to), `player_turn` (which
//! way it faces) and `idle_time` (how long it has neither moved nor turned). [`ROUTES`] is
//! their table, after `world::WORLD` in `builtins::all`; the game answers
//! through [`Host::walkmap`](super::host::Host::walkmap). Points are on the
//! ground (a column's centre on its floor); a walker's centre may be given
//! as a point too (anything up to its height above a floor counts as on it).
//!
//! A route is a list of points, the first where the walker starts, the
//! last the goal, or the nearest place to it the walker can reach; an
//! empty list when the start is not on the map. Answered at once, in the
//! step that asks, the same every time. A route costs one instruction plus
//! one for every 64 cells the search looked at and one a point.

use super::builtins::{Builtin, Ctx};
use super::host::Type;
use super::value::{Key, Value};

/// One question to the walk map, in world units.
#[derive(Clone, Debug, PartialEq)]
pub enum WalkQuestion {
    /// The way from one point to another; `avoid`: tags whose objects it must not step on.
    Route {
        from: [f64; 3],
        to: [f64; 3],
        avoid: Vec<String>,
    },
    Reachable {
        from: [f64; 3],
        to: [f64; 3],
    },
    Closest {
        point: [f64; 3],
    },
    /// Where the player is (works without a walk map).
    Player,
    /// Which way the player faces: yaw and pitch, degrees.
    Turn,
    /// Seconds since the player last moved or turned.
    Idle,
}

/// The walk map's answer.
#[derive(Clone, Debug, PartialEq)]
pub enum WalkAnswer {
    Route { points: Vec<[f64; 3]>, looked: usize },
    Reachable(bool),
    Closest(Option<[f64; 3]>),
    Player([f64; 3]),
    Seconds(f64),
}

fn vec(f: &str, a: &[Value], i: usize) -> Result<[f64; 3], String> {
    match a.get(i) {
        Some(Value::Vec(v)) => Ok(*v),
        other => Err(format!("{f} needs a vec as value {}, got {}", i + 1, other.unwrap_or(&Value::Nil).ty().name())),
    }
}

/// The tags in a route's filter map (`{avoid = ["lava"]}`), none without one.
fn avoid(a: &[Value]) -> Result<Vec<String>, String> {
    let Some(v) = a.get(2) else { return Ok(Vec::new()) };
    let Value::Map(m) = v else { return Err("route takes a filter map as value 3, like {avoid = [\"lava\"]}".into()) };
    let mut out = Vec::new();
    for (k, v) in &m.0.borrow().entries {
        match (k, v) {
            (Key::Str(k), Value::Str(s)) if &**k == "avoid" => out.push(s.to_string()),
            (Key::Str(k), Value::List(l)) if &**k == "avoid" => {
                for item in l.0.borrow().iter() {
                    match item {
                        Value::Str(s) => out.push(s.to_string()),
                        other => return Err(format!("route's avoid takes tag names, got a {}", other.ty().name())),
                    }
                }
            }
            (Key::Str(k), _) if &**k == "avoid" => return Err("route's avoid takes tag names".into()),
            _ => return Err("route's filter has one key: avoid".into()),
        }
    }
    Ok(out)
}

fn ask(c: &mut Ctx, f: &str, q: WalkQuestion) -> Result<WalkAnswer, String> {
    c.host.walkmap(&q).map_err(|e| format!("{f}: {e}"))
}

/// The walk map built-ins, in help order.
pub const ROUTES: [Builtin; 6] = [
    Builtin {
        name: "route",
        params: "vvm?",
        ret: Type::List,
        run: |c, a| {
            let q = WalkQuestion::Route { from: vec("route", a, 0)?, to: vec("route", a, 1)?, avoid: avoid(a)? };
            match ask(c, "route", q)? {
                WalkAnswer::Route { points, looked } => {
                    c.extra += looked as u64 / 64 + points.len() as u64;
                    Ok(Value::list(points.into_iter().map(Value::Vec).collect()))
                }
                _ => Err("route: the world answered another question".into()),
            }
        },
    },
    Builtin {
        name: "reachable",
        params: "vv",
        ret: Type::Bool,
        run: |c, a| {
            let q = WalkQuestion::Reachable { from: vec("reachable", a, 0)?, to: vec("reachable", a, 1)? };
            match ask(c, "reachable", q)? {
                WalkAnswer::Reachable(yes) => Ok(Value::Bool(yes)),
                _ => Err("reachable: the world answered another question".into()),
            }
        },
    },
    Builtin {
        name: "closest_walkable",
        params: "v",
        ret: Type::Any,
        run: |c, a| {
            let q = WalkQuestion::Closest { point: vec("closest_walkable", a, 0)? };
            match ask(c, "closest_walkable", q)? {
                WalkAnswer::Closest(p) => Ok(p.map_or(Value::Nil, Value::Vec)),
                _ => Err("closest_walkable: the world answered another question".into()),
            }
        },
    },
    Builtin {
        name: "player_at",
        params: "",
        ret: Type::Vec,
        run: |c, _| match ask(c, "player_at", WalkQuestion::Player)? {
            WalkAnswer::Player(p) => Ok(Value::Vec(p)),
            _ => Err("player_at: the world answered another question".into()),
        },
    },
    Builtin {
        name: "player_turn",
        params: "",
        ret: Type::Vec,
        run: |c, _| match ask(c, "player_turn", WalkQuestion::Turn)? {
            WalkAnswer::Player(p) => Ok(Value::Vec(p)),
            _ => Err("player_turn: the world answered another question".into()),
        },
    },
    Builtin {
        name: "idle_time",
        params: "",
        ret: Type::Number,
        run: |c, _| match ask(c, "idle_time", WalkQuestion::Idle)? {
            WalkAnswer::Seconds(s) => Ok(Value::Num(s)),
            _ => Err("idle_time: the world answered another question".into()),
        },
    },
];

pub const HELP: crate::help::Section = crate::help::Section {
    title: "Routes on the scene's walk map (walkmap lines; points are on the ground, a walker's centre counts too)",
    lines: &[
        crate::help::line(
            "route",
            "route(FROM, TO[, {avoid = [TAG..]}]) -> LIST",
            "the way a walker goes from FROM to TO round what is in the way: vecs, the first where it starts, the \
             last TO or the nearest place to it it can reach; empty if FROM is off the map",
            "local way = route(self.at, vec(10, 0, 4), {avoid = [\"lava\"]})",
        ),
        crate::help::line(
            "reachable",
            "reachable(FROM, TO) -> BOOL",
            "whether a walker at FROM can walk to TO at all",
            "print(reachable(self.at, vec(10, 0, 4)))",
        ),
        crate::help::line(
            "closest_walkable",
            "closest_walkable(POINT) -> VEC",
            "the walkable place nearest the point (within 8 m), or nil",
            "print(closest_walkable(vec(3, 5, 0)))",
        ),
        crate::help::line(
            "player_at",
            "player_at() -> VEC",
            "where the player's feet are this step (flying: its eyes), a point to route to; works without a walk map",
            "local way = route(self.at, player_at())",
        ),
        crate::help::line(
            "player_turn",
            "player_turn() -> VEC",
            "which way the player faces this step: vec(yaw, pitch, 0), degrees (yaw -180 to 180, 0 looks down -Z)",
            "run(\"set player turn 0 \" .. player_turn().y .. \" 0.5 out\")",
        ),
        crate::help::line(
            "idle_time",
            "idle_time() -> NUMBER",
            "seconds since the player last held a move or turned the view, in whole steps",
            "if idle_time() > 1 then print(\"resting\") end",
        ),
    ],
};
