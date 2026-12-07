//! Events and the rules that react to them: one queue per step, drained at
//! fixed points of the step, running each event's `on` lines (from the
//! level file) and then the game's [`Listener`] (where scripts plug in).
//!
//! # How events are ordered
//!
//! Every event goes to the back of the step's queue as it happens, and the
//! queue is worked through front to back, so the order is the order things
//! happened in. Inside one phase of the step, things happen in slot order
//! (the object's ID), so ties never depend on anything else. The phases of a
//! step (`step.rs` has the whole step):
//!
//! 1. `start` (the first step only), then due timers in file order;
//! 2. tweens move, in (slot, property) order; those that end send `finished`;
//! 3. touches, in slot order: `touched` (then `collected`) or `left`, with
//!    the old touch parts (collect, trigger, kill) as before;
//! 4. **drain**: each event runs, in order, the rules it wakes: an object
//!    event its object's `on` lines (self = it), a level event (`start`,
//!    `timer`, `event`) the level's own lines and then every object's in
//!    slot order (self = that object); then the listener;
//! 5. end of step: everything removed this step (collected, trigger
//!    `remove`, `destroy` commands, and what is attached to them) sends
//!    `destroyed` while still there, a **drain**, then it goes (a destroy
//!    asked for in that drain goes the same way, in another round); then
//!    spawner copies arrive and send `spawned`, a **drain**, and the removal
//!    rounds again;
//! 6. attached objects follow their parents (parents first), and a walking
//!    player standing on something a rule moved is carried with it.
//!
//! A command runs at once (a `set` with seconds starts its tween now; a
//! `spawn` adds the copy now, so later commands can name it), except
//! `destroy`, which waits for the end of the step. Events a rule causes go
//! to the back of the queue one level deeper; a cascade deeper than
//! [`MAX_DEPTH`] stops with an error event, as does a step past
//! [`MAX_EVENTS`] events. Nothing is recorded in a world without rules or a
//! listener, so plain levels pay nothing.

use super::props::PROPS;
use super::{Event, Game, ObjectId};
use crate::level::{Command, Place, Rule, Target, Timer, When};

/// How deep events may cause events in one step.
pub const MAX_DEPTH: u8 = 10;
/// Most events one step may have.
pub const MAX_EVENTS: usize = 10_000;
/// A slot that is not drawn (in `Game::drawn`).
pub(super) const NOT_DRAWN: u32 = u32::MAX;

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// The level began (its first step).
    Start,
    /// The player entered its box.
    Touched,
    /// The player left its box.
    Left,
    Collected,
    /// It was just made (`other`: the spawner or the rule's object that made it).
    Spawned,
    /// It goes at the end of this step (`other`: the object whose rule destroyed it).
    Destroyed,
    /// A tween of this property (an index into `PROPS`) ended.
    Finished(usize),
    Timer(String),
    /// Sent by an `emit` command or [`Game::emit_event`] (`other`: the sender).
    Custom(String),
}

/// One event of a step.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldEvent {
    pub kind: EventKind,
    /// The object it is about (`None`: the level's: start, timer, custom).
    pub about: Option<ObjectId>,
    /// The object that caused it, if any.
    pub other: Option<ObjectId>,
    /// 0 for what the step did, one more for each rule in between.
    pub depth: u8,
}

/// Something that hears every event after the level's rules (a script host).
pub trait Listener {
    /// Called once per event, in order; it may change the world through the
    /// `Game` API (events it causes go one level deeper).
    fn heard(&mut self, game: &mut Game, event: &WorldEvent);
}

/// A level timer while the game runs.
#[derive(Clone, Debug)]
pub(super) struct Clock {
    pub(super) name: String,
    every: u64,
    repeat: bool,
    /// The step it fires next (`None` once a one-shot has fired).
    pub(super) next: Option<u64>,
}

/// The rules' part of the world.
#[derive(Default)]
pub(super) struct Rules {
    pub(super) clocks: Vec<Clock>,
    /// The level's own `on` lines.
    level: Vec<Rule>,
    pub(super) tweens: Vec<super::tweens::Tween>,
    /// This step's events; those before `head` have run.
    queue: Vec<WorldEvent>,
    head: usize,
    /// The last step's events, in order, and as text.
    pub(super) fired: Vec<WorldEvent>,
    fired_text: Vec<String>,
    /// This step's events as text so far.
    said: Vec<String>,
    /// To go at the end of the step: (what, who asked, depth of its event).
    pub(super) doomed: Vec<(ObjectId, Option<ObjectId>, u8)>,
    /// Attached objects' slots, parents before children.
    pub(super) linked: Vec<u32>,
    listener: Option<Box<dyn Listener>>,
    /// Events are recorded (there are rules or a listener).
    pub(super) listening: bool,
    /// The step's time, for reading and setting properties.
    pub(super) time: f32,
    /// The depth events caused now get.
    depth: u8,
    /// Too many events this step: the rest are dropped (said once).
    overflowed: bool,
    /// A cascade went too deep this step (said once).
    too_deep: bool,
    /// What the rules did, for the step's returned events (rules run, errors, spawns, destroys).
    pub(super) report: Vec<Event>,
}

impl Rules {
    /// The depth an event caused now gets.
    pub(super) fn depth_now(&self) -> u8 {
        self.depth
    }

    pub(super) fn set_depth(&mut self, depth: u8) {
        self.depth = depth;
    }

    pub(super) fn new(timers: &[Timer], level: Vec<Rule>, listening: bool) -> Rules {
        let clocks = timers
            .iter()
            .map(|t| Clock { name: t.name.clone(), every: t.steps(), repeat: t.repeat, next: Some(t.steps()) })
            .collect();
        Rules { clocks, level, listening, ..Rules::default() }
    }
}

impl Game {
    /// Makes the world record its events (for [`Game::events`]) and run its
    /// rules even without `on` lines; a listener turns this on too.
    pub fn listen(&mut self) {
        self.rules.listening = true;
    }

    /// Hears every event from now on, after the level's rules (see [`Listener`]).
    pub fn set_listener(&mut self, listener: Box<dyn Listener>) {
        self.rules.listener = Some(listener);
        self.rules.listening = true;
    }

    /// The last step's events, in the order they ran.
    pub fn events(&self) -> &[WorldEvent] {
        &self.rules.fired
    }

    /// Sends the event `name` to every `on event NAME` line and the listener,
    /// from `from` (their `other`). In a step it runs at the next drain;
    /// between steps, in the next step's first drain.
    pub fn emit_event(&mut self, name: &str, from: Option<ObjectId>) {
        self.emit(EventKind::Custom(name.to_string()), None, from);
    }

    /// Queues an event (nothing in a world that isn't listening).
    pub(super) fn emit(&mut self, kind: EventKind, about: Option<ObjectId>, other: Option<ObjectId>) {
        if !self.rules.listening || self.rules.overflowed {
            return;
        }
        let event = WorldEvent { kind, about, other, depth: self.rules.depth };
        if self.rules.queue.len() >= MAX_EVENTS {
            self.rules.overflowed = true;
            let error = format!("more than {MAX_EVENTS} events in one step: the rest are dropped");
            self.rules.report.push(Event::Error(error));
        } else if event.depth > MAX_DEPTH {
            if !std::mem::replace(&mut self.rules.too_deep, true) {
                let what = self.event_text(&event);
                let error = format!("events caused events more than {MAX_DEPTH} deep: '{what}' and deeper are dropped");
                self.rules.report.push(Event::Error(error));
            }
        } else {
            self.rules.queue.push(event);
        }
    }

    /// The step's first phase: `start` in the first step, then due timers in file order.
    pub(super) fn begin_rules(&mut self, time: f32) {
        self.rules.time = time;
        (self.rules.overflowed, self.rules.too_deep) = (false, false);
        if !self.rules.listening {
            return;
        }
        if self.steps == 1 {
            self.emit(EventKind::Start, None, None);
        }
        let mut due = Vec::new();
        for c in &mut self.rules.clocks {
            if c.next == Some(self.steps) {
                due.push(c.name.clone());
                c.next = c.repeat.then_some(self.steps + c.every);
            }
        }
        for name in due {
            self.emit(EventKind::Timer(name), None, None);
        }
    }

    /// Runs every queued event's rules and the listener, in order, until the queue is empty.
    pub(super) fn drain(&mut self) {
        while self.rules.head < self.rules.queue.len() {
            let event = self.rules.queue[self.rules.head].clone();
            self.rules.head += 1;
            let text = self.event_text(&event);
            self.rules.said.push(text);
            self.rules.depth = event.depth + 1;
            self.wake(&event);
            if let Some(mut listener) = self.rules.listener.take() {
                listener.heard(self, &event);
                self.rules.listener = Some(listener);
            }
        }
        self.rules.depth = 0;
    }

    /// The step's events are done: they become [`Game::events`].
    pub(super) fn end_rules(&mut self) {
        let head = std::mem::take(&mut self.rules.head);
        self.rules.fired = self.rules.queue.drain(..head).collect();
        self.rules.fired_text = std::mem::take(&mut self.rules.said);
    }

    /// The last step's events as text, named while their objects were there
    /// ("touched door", "timer drop", "finished at door", "event open").
    pub fn event_lines(&self) -> &[String] {
        &self.rules.fired_text
    }

    /// Runs the rules `event` wakes (see the module notes for whose).
    fn wake(&mut self, event: &WorldEvent) {
        let matches = |r: &Rule| wakes(&r.when, &event.kind);
        let mut runs: Vec<(Option<ObjectId>, Rule)> = Vec::new();
        match event.about {
            Some(id) => {
                let Some(t) = self.get(id) else { return };
                runs.extend(t.rules.iter().filter(|r| matches(r)).map(|r| (Some(id), r.clone())));
            }
            None => {
                runs.extend(self.rules.level.iter().filter(|r| matches(r)).map(|r| (None, r.clone())));
                for (id, t) in self.things().filter(|(_, t)| !t.template) {
                    runs.extend(t.rules.iter().filter(|r| matches(r)).map(|r| (Some(id), r.clone())));
                }
            }
        }
        for (this, rule) in runs {
            let owner = this.and_then(|id| self.get(id)).map_or("level".to_string(), |t| t.name.clone());
            self.rules.report.push(Event::Rule(format!("{owner} on {}: {}", rule.when, rule.command)));
            if let Err(e) = self.run_rule(&rule.command, this, event.other) {
                self.rules.report.push(Event::Error(format!("{owner} on {}: {} ({e})", rule.when, rule.command)));
            }
        }
    }

    /// The object `target` names, for a rule whose self is `this` and other `other`.
    fn target(&self, target: &Target, this: Option<ObjectId>, other: Option<ObjectId>) -> Result<ObjectId, String> {
        let alive = |id: Option<ObjectId>, what: &str| {
            id.filter(|&id| self.get(id).is_some()).ok_or_else(|| format!("{what} is not there"))
        };
        match target {
            Target::This => alive(this, "self"),
            Target::Other => alive(other, "other"),
            Target::Named(name) => self.find(name).ok_or_else(|| format!("there is no '{name}'")),
        }
    }

    /// Carries out `command` for a rule whose self is `this` and other `other`.
    pub fn run_rule(
        &mut self,
        command: &Command,
        this: Option<ObjectId>,
        other: Option<ObjectId>,
    ) -> Result<(), String> {
        let time = self.rules.time;
        match command {
            Command::Set { target, prop, value, seconds, ease } => {
                let id = self.target(target, this, other)?;
                let ease = ease.unwrap_or(super::Ease::Linear);
                self.tween(id, *prop, value.clone(), seconds.unwrap_or(0.0), ease)
            }
            Command::Spawn { template, at } => {
                let source = self.target(template, this, other)?;
                let point = match at {
                    None => None,
                    Some(Place::Point(p)) => Some(*p),
                    Some(Place::Object(t)) => {
                        let id = self.target(t, this, other)?;
                        Some(self.get(id).map_or(crate::math::Vec3::ZERO, |t| t.place_at(time)))
                    }
                };
                self.spawn_copy(source, point, this).map(|_| ())
            }
            Command::Destroy(t) | Command::Remove(t) => {
                let id = self.target(t, this, other)?;
                self.destroy_by(id, this);
                Ok(())
            }
            Command::Start(t) | Command::Stop(t) => {
                let id = self.target(t, this, other)?;
                let thing = self.get_mut(id).expect("found above");
                let Some(slide) = thing.object.as_mut().and_then(|o| o.slide.as_mut()) else {
                    return Err(format!("'{}' has no mover", thing.name));
                };
                match command {
                    Command::Start(_) => slide.start(time),
                    _ => slide.stop(time),
                }
                self.dirty = true;
                Ok(())
            }
            Command::Attach { child, parent } => {
                let (child, parent) = (self.target(child, this, other)?, self.target(parent, this, other)?);
                self.attach(child, parent)
            }
            Command::Detach(t) => {
                let id = self.target(t, this, other)?;
                self.detach(id)
            }
            Command::Camera(name) => self.use_camera(name),
            Command::Emit(name) => {
                self.emit(EventKind::Custom(name.clone()), None, this);
                Ok(())
            }
        }
    }

    /// The names of objects rules may move, hide or remove (for `play`'s
    /// motion check, which leaves them out of the still world): every object
    /// with `on` lines, everything attached, and every name a command targets.
    pub fn moved_by_rules(&self) -> Vec<String> {
        let mut names = Vec::new();
        let level = self.rules.level.iter().map(|r| (None, r));
        let things = self.things().flat_map(|(_, t)| t.rules.iter().map(move |r| (Some(t), r)));
        for (owner, rule) in level.chain(things) {
            names.extend(owner.map(|t| t.name.clone()));
            for target in rule.command.targets() {
                if let Target::Named(name) = target {
                    names.push(name.clone());
                }
            }
        }
        names.extend(self.things().filter(|(_, t)| t.link.is_some()).map(|(_, t)| t.name.clone()));
        names
    }

    /// An event as text: "touched door", "timer drop", "finished at door".
    pub fn event_text(&self, e: &WorldEvent) -> String {
        let name = |id: Option<ObjectId>| id.and_then(|id| self.get(id)).map_or("?".to_string(), |t| t.name.clone());
        let what = match &e.kind {
            EventKind::Start => return "start".into(),
            EventKind::Timer(n) => return format!("timer {n}"),
            EventKind::Custom(n) => return format!("event {n}"),
            EventKind::Touched => "touched",
            EventKind::Left => "left",
            EventKind::Collected => "collected",
            EventKind::Spawned => "spawned",
            EventKind::Destroyed => "destroyed",
            EventKind::Finished(p) => return format!("finished {} {}", PROPS[*p].name, name(e.about)),
        };
        format!("{what} {}", name(e.about))
    }
}

/// Whether a rule waiting for `when` wakes for `kind`.
fn wakes(when: &When, kind: &EventKind) -> bool {
    match (when, kind) {
        (When::Start, EventKind::Start)
        | (When::Touched, EventKind::Touched)
        | (When::Left, EventKind::Left)
        | (When::Collected, EventKind::Collected)
        | (When::Spawned, EventKind::Spawned)
        | (When::Destroyed, EventKind::Destroyed) => true,
        (When::Finished(p), EventKind::Finished(q)) => p.map_or(true, |p| p == *q),
        (When::Timer(a), EventKind::Timer(b)) | (When::Event(a), EventKind::Custom(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}
