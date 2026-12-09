//! The running game as a script sees it: [`World`] implements
//! [`script::Host`](crate::script::Host) on top of the game's API
//! (`api.rs`), so a script's `set` does exactly what a `set object` line
//! does, through the same property table. Values cross between the two
//! worlds here: numbers of one value are a number, of three a vec, of two
//! a list; switches are bools, names texts, `parent` an object (or nil).
//! Game numbers are f32: a script reads them as the shortest decimal that
//! reads back to the same f32 (0.3, not 0.30000001192092896).
//!
//! `self` and `other` in a `run("...")` command are the script's object
//! and the other of the event being handled.

use super::props::{ObjectValue, Value as GameValue};
use super::queries::{Ask, Filter as GameFilter};
use super::rules::{Args, EventKind};
use super::schema::{property_of, script_name, SCHEMA};
use super::{Ease, Event, Game, ObjectId};
use crate::control::bind::Button;
use crate::control::command::{CameraValue, Command, SceneValue, Shape};
use crate::control::noise_command::NoiseValue;
use crate::math::Vec3;
use crate::script::host::{Ask as ScriptAsk, Host, Input, ObjectId as ScriptId, Place, Query, Schema};
use crate::script::routes::{WalkAnswer, WalkQuestion};
use crate::script::world::{Answer, Filter, Hit, Question};
use crate::script::Value;

/// A game object's ID as a script holds it.
pub(super) fn sid(id: ObjectId) -> ScriptId {
    ScriptId((id.generation as u64) << 32 | id.index as u64)
}

/// A script's object back to the game's ID.
pub(super) fn gid(id: ScriptId) -> ObjectId {
    ObjectId { index: id.0 as u32, generation: (id.0 >> 32) as u32 }
}

/// Exact powers of ten (each literal reads as exactly that number).
const TENS: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20,
    1e21, 1e22,
];

/// An f32 as the f64 its shortest decimal reads as (what `format!("{x}")`
/// then `parse` gives, without the text: that took 100 ns a number, most
/// of a script's `self.at`). For K significant digits from 1 up, the
/// K-digit decimals on either side of `x` are tried, nearer first; the
/// first that reads back as `x` is it. `n / 10^m` and `n * 10^m` are exact
/// operands with one rounding, so they equal parsing the decimal. Whatever
/// this can't settle goes through the text.
fn wide(x: f32) -> f64 {
    let d = x as f64;
    if !d.is_finite() || d == 0.0 || (d == d.trunc() && d.abs() < 16_777_216.0) {
        return d; // also every whole number an f32 holds exactly
    }
    let e = d.abs().log10().floor() as i32;
    for k in 1..=10 {
        let m = k - 1 - e;
        let Some(&p) = TENS.get(m.unsigned_abs() as usize) else { break };
        let scaled = if m >= 0 { d * p } else { d / p };
        let n = scaled.round();
        let other = if n > scaled { n - 1.0 } else { n + 1.0 };
        for n in [n, other] {
            if n.abs() >= 9_007_199_254_740_992.0 {
                continue; // not an exact integer any more
            }
            let c = if m >= 0 { n / p } else { n * p };
            if c as f32 == x {
                return c;
            }
        }
    }
    format!("{x}").parse().unwrap_or(d)
}

/// A property's value as a script holds it.
pub(super) fn to_script(p: ObjectValue, v: &GameValue) -> Value {
    value_to_script(p.count(), v)
}

/// A value of `count` numbers (or a switch or a name) as a script holds it.
fn value_to_script(count: usize, v: &GameValue) -> Value {
    match v {
        GameValue::Switch(on) => Value::Bool(*on),
        GameValue::Name(n) => Value::text(n),
        GameValue::Numbers(n) => match count {
            1 => Value::Num(wide(n[0])),
            3 => Value::Vec([wide(n[0]), wide(n[1]), wide(n[2])]),
            count => Value::list(n[..count].iter().map(|&x| Value::Num(wide(x))).collect()),
        },
    }
}

/// A script's value for property `p`, or what is wrong with it.
pub(super) fn from_script(p: ObjectValue, v: &Value) -> Result<GameValue, String> {
    value_from_script(script_name(p), p.shape(), super::schema::script_type(p), v)
}

/// A script's value for the property a script calls `name`, of `shape` and script type `ty`.
fn value_from_script(name: &str, shape: Shape, ty: crate::script::host::Type, v: &Value) -> Result<GameValue, String> {
    let wrong = || format!("{name} takes a {}, not a {}", ty.name(), v.ty().name());
    let narrow = |x: f64| x as f32;
    match (shape, v) {
        (Shape::Switch, Value::Bool(on)) => Ok(GameValue::Switch(*on)),
        (Shape::Name { .. }, Value::Str(s)) => Ok(GameValue::Name(s.to_string())),
        (Shape::Word(words), Value::Str(s)) => match words.iter().find(|w| w.eq_ignore_ascii_case(s)) {
            Some(w) => Ok(GameValue::Name(w.to_string())),
            None => Err(format!("{name} takes one of {}, not \"{s}\"", words.join(", "))),
        },
        (Shape::Numbers { count: 1, .. }, Value::Num(x)) => Ok(GameValue::numbers(&[narrow(*x)])),
        (Shape::Numbers { count: 3, .. }, Value::Vec(v)) => Ok(GameValue::numbers(&v.map(narrow))),
        (Shape::Numbers { count, .. }, Value::List(l)) => {
            let items = l.0.borrow();
            if items.len() != count {
                return Err(format!("{name} takes a list of {count} numbers, got {}", items.len()));
            }
            let mut n = Vec::with_capacity(count);
            for item in items.iter() {
                match item {
                    Value::Num(x) => n.push(narrow(*x)),
                    _ => return Err(format!("{name} takes a list of {count} numbers")),
                }
            }
            Ok(GameValue::numbers(&n))
        }
        _ => Err(wrong()),
    }
}

/// The scene property a script names (`sun_angle`), or the message listing them all.
fn scene_prop(name: &str) -> Result<SceneValue, String> {
    super::schema::scene_property_of(name).ok_or_else(|| {
        let names: Vec<String> = SceneValue::ALL.iter().map(|p| p.script_name()).collect();
        format!("the scene has no property {name} (properties: {})", names.join(", "))
    })
}

/// The camera property a script names (`smooth_turn`), or the message listing them all.
fn camera_prop(name: &str) -> Result<CameraValue, String> {
    super::schema::camera_property_of(name).ok_or_else(|| {
        let names = SCHEMA.camera_properties();
        let hint = match crate::scene_file::CameraProp::closest(&name.replace('_', "-")) {
            Some(k) => format!(" (did you mean {}?)", k.replace('-', "_")),
            None => String::new(),
        };
        format!("cameras have no property {name}{hint} (properties: {})", names.join(", "))
    })
}

/// The noise property a script names (`amount`), or the message listing them all.
fn noise_prop(name: &str) -> Result<NoiseValue, String> {
    NoiseValue::from_name(name).ok_or_else(|| {
        let names = NoiseValue::ALL.map(|p| p.name()).join(", ");
        format!("noise blocks have no property {name} (properties: {names})")
    })
}

fn unknown(name: &str) -> String {
    let names = SCHEMA.properties().join(", ");
    match name {
        // A property that is gone says what replaced it.
        "see_through" | "see-through" => {
            format!("objects have no property {name}: {}", ObjectValue::did_you_mean(name))
        }
        _ => format!("objects have no property {name} (properties: {names})"),
    }
}

/// The game while one script runs: who it is (`me`) and the event's `other`.
pub(super) struct World<'a> {
    pub game: &'a mut Game,
    pub me: Option<ObjectId>,
    pub other: Option<ObjectId>,
}

impl Host for World<'_> {
    fn find(&mut self, name: &str) -> Option<ScriptId> {
        self.game.find(name).map(sid)
    }
    fn alive(&self, id: ScriptId) -> bool {
        self.game.get(gid(id)).is_some()
    }
    fn name(&self, id: ScriptId) -> String {
        self.game.get(gid(id)).map_or("(gone)".to_string(), |t| t.name.clone())
    }
    fn get(&mut self, id: ScriptId, property: &str) -> Result<Value, String> {
        let p = property_of(property).ok_or_else(|| unknown(property))?;
        let id = gid(id);
        if p == ObjectValue::Parent {
            let t = self.game.get(id).ok_or("that object is gone")?;
            let parent = t.link.as_ref().map(|l| l.parent).filter(|&p| self.game.get(p).is_some());
            return Ok(parent.map_or(Value::Nil, |p| Value::Obj(sid(p))));
        }
        if p == ObjectValue::Ground {
            return Ok(self.game.walker_ground(id)?.map_or(Value::Nil, |g| Value::Obj(sid(g))));
        }
        Ok(to_script(p, &self.game.property(id, p)?))
    }
    fn set(&mut self, id: ScriptId, property: &str, value: &Value, seconds: f64, ease: &str) -> Result<(), String> {
        let p = property_of(property).ok_or_else(|| unknown(property))?;
        let e =
            Ease::from_name(ease).ok_or_else(|| format!("no ease called {ease} (eases: linear, in, out, in-out)"))?;
        let v = from_script(p, value)?;
        self.game.set_property(gid(id), p, v, seconds as f32, e)
    }
    fn get_scene(&mut self, property: &str) -> Result<Value, String> {
        let p = scene_prop(property)?;
        Ok(value_to_script(p.count(), &self.game.scene_property(p)))
    }
    fn set_scene(&mut self, property: &str, value: &Value, seconds: f64, ease: &str) -> Result<(), String> {
        let p = scene_prop(property)?;
        let e =
            Ease::from_name(ease).ok_or_else(|| format!("no ease called {ease} (eases: linear, in, out, in-out)"))?;
        let v = value_from_script(&p.script_name(), p.shape(), super::schema::scene_script_type(p), value)?;
        self.game.set_scene(p, v, seconds as f32, e)
    }
    fn get_camera(&mut self, camera: &str, property: &str) -> Result<Value, String> {
        let p = camera_prop(property)?;
        let cameras = self.game.cameras().ok_or("this scene has no cameras")?;
        let v =
            cameras.value(camera, p).ok_or_else(|| format!("there is no camera called '{camera}' in this scene"))?;
        Ok(value_to_script(p.count(), &v))
    }
    fn set_camera(
        &mut self,
        camera: &str,
        property: &str,
        value: &Value,
        seconds: f64,
        ease: &str,
    ) -> Result<(), String> {
        let p = camera_prop(property)?;
        let ease = match ease {
            "smooth" => None,
            e => Some(Ease::from_name(e).ok_or_else(|| {
                format!("no ease called {e} (eases: smooth, the camera's own, linear, in, out, in-out)")
            })?),
        };
        let name = super::schema::camera_script_name(p);
        let ty = super::schema::camera_script_type(p);
        // One number for all three of a property that takes that (smooth).
        let v = match (p.one_for_all(), value) {
            (true, Value::Num(x)) => GameValue::numbers(&[*x as f32; 3]),
            _ => value_from_script(&name, p.shape(), ty, value)?,
        };
        // The same checks as a set camera line: its range, a blend only for numbers.
        let text = p.text(&v);
        p.read(&text.split_whitespace().collect::<Vec<_>>()).map_err(|(_, what, fix)| format!("{what}: {fix}"))?;
        if seconds > 0.0 && p.count() == 0 {
            return Err(format!("{name} changes at once and can't blend over {seconds} seconds"));
        }
        let kind = crate::control::command::Kind::Camera;
        let command = Command::Set { kind, name: camera.to_string(), prop: p, value: v, seconds: seconds as f32, ease };
        self.game.run_in(&command, None, None)
    }
    fn camera_names(&mut self) -> Vec<String> {
        self.game.cameras().map_or_else(Vec::new, |c| c.setup.rigs.iter().map(|r| r.name.clone()).collect())
    }
    fn live_camera(&mut self) -> Option<String> {
        self.game.cameras().map(|c| c.live().name.clone())
    }
    fn noise_names(&mut self) -> Vec<String> {
        self.game.noise_names()
    }
    fn get_noise(&mut self, noise: &str, property: &str) -> Result<Value, String> {
        let p = noise_prop(property)?;
        let v = self.game.noise_value(noise, p)?;
        Ok(value_to_script(p.count(), &GameValue::Numbers(v)))
    }
    fn set_noise(
        &mut self,
        noise: &str,
        property: &str,
        value: &Value,
        seconds: f64,
        ease: &str,
    ) -> Result<(), String> {
        let p = noise_prop(property)?;
        let ease =
            Ease::from_name(ease).ok_or_else(|| format!("no ease called {ease} (eases: linear, in, out, in-out)"))?;
        // One number for all three of scale, as a noise line writes it.
        let words: Vec<String> = match value {
            Value::Num(x) => vec![format!("{x}")],
            Value::Vec(v) if p.count() == 3 => v.iter().map(|x| format!("{x}")).collect(),
            _ => {
                let ty = if p.count() == 3 { "number or vec" } else { "number" };
                return Err(format!("{} takes a {ty}, not a {}", p.name(), value.ty().name()));
            }
        };
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let v = p.read(&words, true).map_err(|(_, what, fix)| format!("{what}: {fix}"))?;
        let command = Command::SetNoise { name: noise.to_string(), prop: p, value: v, seconds: seconds as f32, ease };
        self.game.run_noise(&command)
    }
    fn spawn(&mut self, template: &str, at: Place) -> Result<ScriptId, String> {
        let piece = crate::scene_file::parse_piece::is_piece(template);
        let source = match piece {
            true => None,
            false => Some(
                self.game.find(template).ok_or_else(|| format!("there is no object called '{template}' to copy"))?,
            ),
        };
        let point = match at {
            Place::Point([x, y, z]) => Vec3::new(x as f32, y as f32, z as f32),
            Place::Object(o) => {
                let time = self.game.rules.time;
                self.game.get(gid(o)).ok_or("the object to spawn at is gone")?.place_at(time)
            }
        };
        if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
            return Err("spawn needs a point with finite numbers".into());
        }
        match source {
            Some(source) => self.game.spawn_copy(source, Some(point), self.me).map(sid),
            None => self.game.spawn_piece(template, Some(point), self.me).map(sid),
        }
    }
    fn destroy(&mut self, id: ScriptId) -> Result<(), String> {
        match self.game.destroy_by(gid(id), self.me) {
            true => Ok(()),
            false => Err("that object is gone already".into()),
        }
    }
    fn attach(&mut self, child: ScriptId, parent: ScriptId) -> Result<(), String> {
        self.game.attach(gid(child), gid(parent))
    }
    fn detach(&mut self, child: ScriptId) -> Result<(), String> {
        self.game.detach(gid(child))
    }
    fn attach_bone(&mut self, child: ScriptId, parent: ScriptId, bone: &str) -> Result<(), String> {
        self.game.attach_to(gid(child), gid(parent), Some(bone))
    }
    fn clip(&mut self, id: ScriptId, clip: &str, value: &str) -> Result<Value, String> {
        super::clip_values::script_clip(self.game, gid(id), clip, value)
    }
    fn set_clip(
        &mut self,
        id: ScriptId,
        clip: &str,
        value: &str,
        to: &Value,
        s: f64,
        ease: &str,
    ) -> Result<(), String> {
        super::clip_values::script_set_clip(self.game, gid(id), clip, value, to, s, ease)
    }
    fn clips(&mut self, id: ScriptId) -> Result<Vec<String>, String> {
        self.game.clip_names(gid(id))
    }
    fn bones(&mut self, id: ScriptId) -> Result<Vec<String>, String> {
        self.game.bone_names(gid(id))
    }
    fn bone(&mut self, id: ScriptId, bone: &str) -> Result<[f64; 3], String> {
        let at = self.game.bone_at(gid(id), bone)?;
        Ok([at.x as f64, at.y as f64, at.z as f64])
    }
    fn step(&self) -> u64 {
        self.game.steps()
    }
    fn seed(&self) -> u64 {
        // Fixed per object (by slot), so each copy has its own stream and a replay the same one;
        // each scene switch so far changes it (none: as it always was), so a scene loaded again rolls anew.
        let slot = self.me.map_or(u64::MAX, |id| id.index as u64);
        let loads = self.game.run.loads as u64;
        0x5eed_1e5e_ed1e_5eed
            ^ slot.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ loads.wrapping_mul(0xd1b5_4a32_d192_ed03)
    }
    fn input(&mut self, key: &str, how: Input) -> Result<bool, String> {
        let b = Button::from_name(key).ok_or_else(|| format!("no key or button called {key}"))?;
        // A name worked out while running: heard from now on.
        self.game.listen_key(b);
        Ok(self.game.key(b, how))
    }
    fn action(&mut self, name: &str) -> Result<bool, String> {
        let key = crate::control::bind::move_named(name).ok_or_else(|| {
            let names: Vec<&str> = crate::control::bind::MOVES.iter().map(|m| m.0).collect();
            format!("no move called {name} (moves: {})", names.join(", "))
        })?;
        Ok(self.game.making(key))
    }
    fn act(&mut self, ask: ScriptAsk) -> Result<(), String> {
        self.game.script_act(ask)
    }
    fn query(&mut self, q: Query) -> Result<Value, String> {
        self.game.script_query(q)
    }
    fn run(&mut self, command: &str) -> Result<(), String> {
        let c = Command::parse_line(command).map_err(|(_, what, fix)| format!("{what} ({fix})"))?;
        self.game.run_in(&c, self.me, self.other)
    }
    fn emit(&mut self, event: &str, args: &[Value]) -> Result<(), String> {
        if event.is_empty() || event.contains(char::is_whitespace) {
            return Err(format!("'{event}' is not an event name (one word)"));
        }
        if SCHEMA.event(event).is_some() {
            return Err(format!("{event} is the engine's own event; only the engine sends it"));
        }
        self.game.emit_with(EventKind::Custom(event.to_string()), None, self.me, Args(args.to_vec()));
        Ok(())
    }
    fn log(&mut self, line: &str) {
        self.game.script_note(Event::Log(line.to_string()));
    }
    fn impulse(&mut self, id: ScriptId, impulse: [f64; 3]) -> Result<(), String> {
        let [x, y, z] = impulse.map(|v| v as f32);
        self.game.impulse(gid(id), Vec3::new(x, y, z))
    }
    fn set_value(&mut self, name: &str, value: &Value) -> Result<(), String> {
        // The score is the world's own value ({score}, collectibles add to it): one place.
        if name == "score" {
            return match value {
                Value::Num(n) if *n == n.trunc() && (0.0..=u32::MAX as f64).contains(n) => {
                    self.game.score = *n as u32;
                    Ok(())
                }
                Value::Num(n) => Err(format!("the score is a whole number from 0, not {n}")),
                _ => Err(format!("the score is a whole number from 0, not a {}", value.ty().name())),
            };
        }
        self.game.set_value(name, value.clone())
    }
    fn value(&mut self, name: &str) -> Value {
        match self.game.value(name) {
            Some(v) => v.clone(),
            None => self.game.own_value(name).unwrap_or_default(),
        }
    }
    fn load_scene(&mut self, name: &str) -> Result<(), String> {
        self.game.ask_scene(name)
    }
    fn restart_scene(&mut self) -> Result<(), String> {
        self.game.ask_restart()
    }
    fn scene(&self) -> String {
        self.game.scene_name()
    }
    fn save(&mut self, slot: &str, names: Option<&[String]>) -> Result<(), String> {
        self.game.save(slot, names)
    }
    fn load(&mut self, slot: &str) -> Result<bool, String> {
        self.game.load(slot)
    }
    fn has_save(&mut self, slot: &str) -> Result<bool, String> {
        self.game.has_save(slot)
    }
    fn delete_save(&mut self, slot: &str) -> Result<bool, String> {
        self.game.delete_save(slot)
    }
    fn saves(&mut self) -> Vec<String> {
        self.game.save_slots()
    }
    fn tag(&mut self, id: ScriptId, name: &str, on: bool) -> Result<(), String> {
        self.game.tag(gid(id), name, on)
    }
    fn has_tag(&mut self, id: ScriptId, name: &str) -> Result<bool, String> {
        self.game.has_tag(gid(id), name)
    }
    fn tagged(&mut self, name: &str) -> Vec<ScriptId> {
        self.game.tagged(name).into_iter().map(sid).collect()
    }
    fn objects(&mut self) -> Vec<ScriptId> {
        let going = self.game.going();
        let live = self.game.things().filter(|(id, t)| !t.template && going.binary_search(&id.index).is_err());
        live.map(|(id, _)| sid(id)).collect()
    }
    fn tags(&mut self, id: ScriptId) -> Result<Vec<String>, String> {
        self.game.tags_of(gid(id))
    }
    fn ask(&mut self, q: &Question, f: &Filter) -> Result<Answer, String> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x as f32, y as f32, z as f32);
        let ask = match *q {
            Question::Ray { from, dir, max, all: false } => Ask::Ray { from: v(from), dir: v(dir), max: max as f32 },
            Question::Ray { from, dir, max, all: true } => Ask::RayAll { from: v(from), dir: v(dir), max: max as f32 },
            Question::Ball { from, radius, dir, max } => {
                Ask::Ball { from: v(from), radius: radius as f32, dir: v(dir), max: max as f32 }
            }
            Question::Box { from, half, dir, max } => {
                Ask::Box { from: v(from), half: v(half), dir: v(dir), max: max as f32 }
            }
            Question::OverlapBall { center, radius } => Ask::OverlapBall { center: v(center), radius: radius as f32 },
            Question::OverlapBox { center, half } => Ask::OverlapBox { center: v(center), half: v(half) },
            Question::Nearest { point, max } => Ask::Nearest { point: v(point), max: max as f32 },
        };
        let filter = GameFilter {
            tags: f.tags.clone(),
            without: f.without.clone(),
            solid: f.solid,
            ignore: f.ignore.iter().map(|&o| gid(o)).collect(),
            layers: f.layers.clone(),
        };
        let answer = self.game.ask(&ask, &filter)?;
        let w = |p: Vec3| [wide(p.x), wide(p.y), wide(p.z)];
        let hits = answer.found.iter().map(|h| Hit {
            object: sid(h.id),
            point: w(h.point),
            normal: w(h.normal),
            distance: wide(h.distance),
            inside: h.inside,
        });
        Ok(Answer { hits: hits.collect(), tested: answer.tested })
    }
    fn walkmap(&mut self, q: &WalkQuestion) -> Result<WalkAnswer, String> {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x as f32, y as f32, z as f32);
        let w = |p: Vec3| [wide(p.x), wide(p.y), wide(p.z)];
        Ok(match q {
            WalkQuestion::Route { from, to, avoid } => {
                let r = self.game.route(v(*from), v(*to), avoid)?;
                WalkAnswer::Route { points: r.points.into_iter().map(w).collect(), looked: r.looked }
            }
            WalkQuestion::Reachable { from, to } => WalkAnswer::Reachable(self.game.reachable(v(*from), v(*to))?),
            WalkQuestion::Closest { point } => WalkAnswer::Closest(self.game.closest_walkable(v(*point))?.map(w)),
            WalkQuestion::Player => WalkAnswer::Player(w(self.game.player_at)),
            WalkQuestion::Turn => {
                let [yaw, pitch] = self.game.player_turn();
                WalkAnswer::Player([wide(yaw), wide(pitch), 0.0])
            }
            WalkQuestion::Idle => WalkAnswer::Seconds(wide(self.game.idle_time())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_gives_what_the_shortest_text_reads_as() {
        // Every 4093rd f32 bit pattern (a million), both signs, all
        // exponents (every 251st, 17 million, also matched when written).
        let mut checked = 0;
        for bits in (0..=u32::MAX).step_by(4093) {
            let x = f32::from_bits(bits);
            let text: f64 = format!("{x}").parse().unwrap_or(x as f64);
            let fast = wide(x);
            assert!(fast.to_bits() == text.to_bits() || (fast.is_nan() && text.is_nan()), "{x:e}: {fast} vs {text}");
            checked += 1;
        }
        assert!(checked > 1_000_000);
        for x in [0.1f32, 0.3, -2.5, 1.0 / 3.0, 16_777_216.0, 123_456_789.0, f32::MIN_POSITIVE, f32::MAX, -0.0] {
            let text: f64 = format!("{x}").parse().unwrap();
            assert_eq!(wide(x).to_bits(), text.to_bits(), "{x}");
        }
    }

    #[test]
    fn values_cross_both_ways_and_read_as_written() {
        let at = GameValue::numbers(&[0.3, 1.0, -2.5]);
        let v = to_script(ObjectValue::At, &at);
        assert!(v.equals(&Value::Vec([0.3, 1.0, -2.5])), "{v:?}");
        assert_eq!(from_script(ObjectValue::At, &v).unwrap(), at);
        let cone = to_script(ObjectValue::Cone, &GameValue::numbers(&[20.0, 32.0]));
        assert_eq!(from_script(ObjectValue::Cone, &cone).unwrap(), GameValue::numbers(&[20.0, 32.0]));
        assert!(to_script(ObjectValue::Visible, &GameValue::Switch(true)).equals(&Value::Bool(true)));
        assert_eq!(from_script(ObjectValue::Mass, &Value::Num(4.0)).unwrap(), GameValue::numbers(&[4.0]));
        let wrong = from_script(ObjectValue::At, &Value::Num(1.0)).unwrap_err();
        assert_eq!(wrong, "at takes a vec, not a number");
        let short = from_script(ObjectValue::Cone, &Value::list(vec![Value::Num(1.0)])).unwrap_err();
        assert!(short.contains("list of 2 numbers"), "{short}");
        let id = ObjectId { index: 7, generation: 3 };
        assert_eq!(gid(sid(id)), id);
    }
}
