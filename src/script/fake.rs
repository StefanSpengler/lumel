//! A small world for building and testing scripts without the game: named
//! objects with the game schema's properties, a step count, a seed, held
//! and pressed keys (the schema's key names), named values, and one log of everything that
//! happened (`print` lines as written, world changes and commands starting
//! with `> `), which golden tests compare. Used by the tests here and in
//! `tests/`, and by the speed test.

use super::host::{Ask, Host, Input, ObjectId, Place, Query, Schema, SCHEMA};
use super::value::Value;

pub struct Thing {
    pub name: String,
    pub alive: bool,
    pub props: Vec<(String, Value)>,
}

#[derive(Default)]
pub struct FakeWorld {
    pub things: Vec<Thing>,
    pub step: u64,
    pub seed: u64,
    pub held: Vec<String>,
    pub pressed: Vec<String>,
    pub released: Vec<String>,
    pub log: Vec<String>,
    pub values: Vec<(String, Value)>,
    /// What `act` changed that `query` reads back: every table's set
    /// properties (table, which, property, value), and the sounds started.
    pub sets: Vec<(&'static str, String, String, Value)>,
    pub sounds: u32,
}

impl FakeWorld {
    /// A world with these objects, each at the origin.
    pub fn with(names: &[&str]) -> FakeWorld {
        let mut w = FakeWorld { seed: 1, ..FakeWorld::default() };
        for n in names {
            w.add(n);
        }
        w
    }

    pub fn add(&mut self, name: &str) -> ObjectId {
        let props = vec![
            ("name".to_string(), Value::text(name)),
            ("at".to_string(), Value::Vec([0.0; 3])),
            ("color".to_string(), Value::Vec([1.0; 3])),
            ("visible".to_string(), Value::Bool(true)),
        ];
        self.things.push(Thing { name: name.to_string(), alive: true, props });
        ObjectId(self.things.len() as u64 - 1)
    }

    fn thing(&mut self, id: ObjectId) -> Result<&mut Thing, String> {
        match self.things.get_mut(id.0 as usize) {
            Some(t) if t.alive => Ok(t),
            Some(t) => Err(format!("{} was destroyed", t.name)),
            None => Err("no such object".into()),
        }
    }

    /// A value as `print` shows it, objects by name.
    fn show(&self, value: &Value) -> String {
        let mut out = String::new();
        super::value::show(value, &mut |id| self.name(id), &[], &mut out);
        out
    }

    /// The log as one text, a line each.
    pub fn text(&self) -> String {
        self.log.join("\n")
    }
}

impl Host for FakeWorld {
    fn find(&mut self, name: &str) -> Option<ObjectId> {
        self.things.iter().position(|t| t.alive && t.name.eq_ignore_ascii_case(name)).map(|i| ObjectId(i as u64))
    }
    fn alive(&self, id: ObjectId) -> bool {
        self.things.get(id.0 as usize).is_some_and(|t| t.alive)
    }
    fn name(&self, id: ObjectId) -> String {
        self.things.get(id.0 as usize).map_or("?".into(), |t| t.name.clone())
    }
    fn get(&mut self, id: ObjectId, property: &str) -> Result<Value, String> {
        if SCHEMA.property(property).is_none() {
            return Err(format!("objects have no property {property}"));
        }
        let t = self.thing(id)?;
        Ok(t.props.iter().find(|p| p.0 == property).map_or(Value::Nil, |p| p.1.clone()))
    }
    fn set(&mut self, id: ObjectId, property: &str, value: &Value, seconds: f64, ease: &str) -> Result<(), String> {
        let Some(p) = SCHEMA.property(property) else { return Err(format!("objects have no property {property}")) };
        if value.ty() != p.ty {
            return Err(format!("{property} takes a {}, not a {}", p.ty.name(), value.ty().name()));
        }
        if !SCHEMA.eases().contains(&ease) {
            return Err(format!("no ease called {ease}"));
        }
        let shown = self.show(value);
        let t = self.thing(id)?;
        let line = format!("> set {}.{property} = {shown} over {seconds} {ease}", t.name);
        match t.props.iter_mut().find(|p| p.0 == property) {
            Some(slot) => slot.1 = value.clone(),
            None => t.props.push((property.to_string(), value.clone())),
        }
        self.log.push(line);
        Ok(())
    }
    fn spawn(&mut self, template: &str, at: Place) -> Result<ObjectId, String> {
        let Some(from) = self.find(template) else { return Err(format!("no template called {template}")) };
        let point = match at {
            Place::Point(p) => p,
            Place::Object(o) => match self.get(o, "at")? {
                Value::Vec(p) => p,
                _ => [0.0; 3],
            },
        };
        let count = self.things.len();
        let name = format!("{template} #{count}");
        let mut props = self.things[from.0 as usize].props.clone();
        for p in &mut props {
            match p.0.as_str() {
                "name" => p.1 = Value::text(&name),
                "at" => p.1 = Value::Vec(point),
                _ => {}
            }
        }
        self.things.push(Thing { name: name.clone(), alive: true, props });
        let id = ObjectId(count as u64);
        self.log.push(format!("> spawn {name}"));
        Ok(id)
    }
    fn destroy(&mut self, id: ObjectId) -> Result<(), String> {
        let t = self.thing(id)?;
        t.alive = false;
        let line = format!("> destroy {}", t.name);
        self.log.push(line);
        Ok(())
    }
    fn attach(&mut self, child: ObjectId, parent: ObjectId) -> Result<(), String> {
        let (c, p) = (self.thing(child)?.name.clone(), self.thing(parent)?.name.clone());
        self.log.push(format!("> attach {c} to {p}"));
        Ok(())
    }
    fn detach(&mut self, child: ObjectId) -> Result<(), String> {
        let c = self.thing(child)?.name.clone();
        self.log.push(format!("> detach {c}"));
        Ok(())
    }
    fn step(&self) -> u64 {
        self.step
    }
    fn seed(&self) -> u64 {
        self.seed
    }
    fn input(&mut self, key: &str, how: Input) -> Result<bool, String> {
        if !SCHEMA.inputs().iter().any(|k| k.eq_ignore_ascii_case(key)) {
            return Err(format!("no key or button called {key}"));
        }
        let list = match how {
            Input::Held => &self.held,
            Input::Pressed => &self.pressed,
            Input::Released => &self.released,
        };
        Ok(list.iter().any(|k| k.eq_ignore_ascii_case(key)))
    }
    fn act(&mut self, ask: Ask) -> Result<(), String> {
        let line = match ask {
            Ask::Sound { handle, cue, options } => {
                let o = options;
                let at = o.at.map_or(String::new(), |at| format!(" at {}", self.show(&Value::Vec(at))));
                let bus = o.bus.map_or(String::new(), |b| format!(" bus {b}"));
                let looping = o.looping.map_or(String::new(), |l| format!(" loop {l}"));
                format!(
                    "sound {handle} {cue}{at}{bus}{looping} volume {} pitch {} fade {} start {}",
                    o.volume, o.pitch, o.fade, o.start
                )
            }
            Ask::StopSound { handle, seconds } => format!("stop-sound {handle} {seconds}"),
            Ask::Set { table, which, prop, value, seconds, ease } => {
                let (which, shown) = (self.show(which), self.show(value));
                self.sets.retain(|s| !(s.0 == table.name() && s.1 == which && s.2 == prop));
                self.sets.push((table.name(), which.clone(), prop.to_string(), value.clone()));
                format!("set {} {which} {prop} {shown} {seconds} {ease}", table.name())
            }
            Ask::Ui(words) => format!("ui {words}"),
            Ask::Timer { name, seconds, repeat } => {
                let set = |p: &str, v: Value| ("timer", name.to_string(), p.to_string(), v);
                self.sets.retain(|s| !(s.0 == "timer" && s.1 == name));
                self.sets.push(set("left", Value::Num(seconds)));
                format!("start-timer {name} {seconds}{}", if repeat { " repeat" } else { "" })
            }
            Ask::StopTimer(name) => {
                self.sets.retain(|s| !(s.0 == "timer" && s.1 == name));
                format!("stop-timer {name}")
            }
            Ask::Track { name, play } => format!("{}-track {name}", if play { "play" } else { "stop" }),
            Ask::Keep(name) => format!("keep {name}"),
            Ask::Setting { name, value } => {
                if SCHEMA.setting(name).is_none() {
                    return Err(format!("there is no setting called {name}"));
                }
                format!("setting {name} {}", self.show(value))
            }
            Ask::Quit => "quit".to_string(),
            Ask::Bind { key, action } => format!("bind {key} {action}"),
            Ask::Watch(key) => format!("watch {key}"),
            Ask::Line { from, to, color } => format!("line {from:?} {to:?} {color:?}"),
            Ask::Label { at, text } => format!("label {at:?} {text}"),
        };
        self.log.push(format!("> {}", line.trim_end()));
        Ok(())
    }
    fn query(&mut self, q: Query) -> Result<Value, String> {
        Ok(match q {
            Query::NewSound => {
                self.sounds += 1;
                Value::Num(self.sounds as f64)
            }
            Query::Get { table, which, prop } => {
                let which = self.show(which);
                let set = self.sets.iter().find(|s| s.0 == table.name() && s.1 == which && s.2 == prop);
                set.map_or(Value::Nil, |s| s.3.clone())
            }
            Query::Names(table) => Value::list(vec![Value::text(table.name())]),
            Query::Playing(handle) => Value::Bool(handle <= self.sounds as f64),
            Query::Mouse => Value::Vec([640.0, 360.0, 0.0]),
            Query::MouseRay => Value::Nil,
            Query::Setting(name) => match SCHEMA.setting(name) {
                Some(_) => Value::Num(100.0),
                None => return Err(format!("there is no setting called {name}")),
            },
        })
    }
    fn run(&mut self, command: &str) -> Result<(), String> {
        SCHEMA.command(command).map_err(|(what, fix)| format!("{what} ({fix})"))?;
        self.log.push(format!("> run {command}"));
        Ok(())
    }
    fn emit(&mut self, event: &str, args: &[Value]) -> Result<(), String> {
        let shown: Vec<String> = args.iter().map(|a| self.show(a)).collect();
        self.log.push(format!("> emit {event}({})", shown.join(", ")));
        Ok(())
    }
    fn log(&mut self, line: &str) {
        self.log.push(line.to_string());
    }
    fn impulse(&mut self, id: ObjectId, impulse: [f64; 3]) -> Result<(), String> {
        let shown = self.show(&Value::Vec(impulse));
        let t = self.thing(id)?;
        let line = format!("> impulse {} {shown}", t.name);
        self.log.push(line);
        Ok(())
    }
    fn set_value(&mut self, name: &str, value: &Value) -> Result<(), String> {
        let line = format!("> value {name} = {}", self.show(value));
        match self.values.iter_mut().find(|v| v.0 == name) {
            Some(slot) => slot.1 = value.clone(),
            None => self.values.push((name.to_string(), value.clone())),
        }
        self.log.push(line);
        Ok(())
    }
    fn value(&mut self, name: &str) -> Value {
        self.values.iter().find(|v| v.0 == name).map_or(Value::Nil, |v| v.1.clone())
    }
}
