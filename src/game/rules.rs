//! Events and the rules that react to them: one queue per step, drained at
//! fixed points of the step, running each event's `on` lines (from the
//! scene file), then the scripts' handlers (`scripts.rs`), then the game's
//! [`Listener`].
//!
//! # How events are ordered
//!
//! Every event goes to the back of the step's queue as it happens, and the
//! queue is worked through front to back, so the order is the order things
//! happened in. Inside one phase of the step, things happen in slot order
//! (the object's ID), so ties never depend on anything else. The phases of a
//! step (`step.rs` has the whole step):
//!
//! 1. `start` (the first step only), then `step` (only while a script
//!    handles it), then due timers in file order;
//! 2. channels move (`set` with seconds, tracks, scene and clip blends), in
//!    key order; those that end send `finished` (`scene_finished` for the
//!    scene's), then tracks that ended send `track_finished`;
//! 3. touches, in slot order: `touched` (then `collected`) or `left`, with
//!    the old touch parts (collect, trigger, kill) as before;
//! 4. **drain**: each event runs, in order, the rules it wakes: an object
//!    event its object's `on` lines (self = it), a scene event (`start`,
//!    `timer`, `event`) the scene's own lines and then every object's in
//!    slot order (self = that object); then the scripts (object event: its
//!    own script, then the scene's; scene event: the scene's, then each
//!    object's in slot order); then the listener;
//! 5. end of step: everything removed this step (collected, trigger
//!    `remove`, `destroy` commands, and what is attached to them) sends
//!    `destroyed` while still there, a **drain**, then it goes (a destroy
//!    asked for in that drain goes the same way, in another round); then
//!    spawner copies arrive and send `spawned`, a **drain**, and the removal
//!    rounds again;
//! 6. physics bodies move, then `hit` for each new touch between two
//!    objects (one per object of the pair, in sorted order; only while an
//!    `on hit` line or handler wants them), a **drain** and its removals;
//!    then attached objects follow their parents (parents first), and a walking
//!    player standing on something a rule moved is carried with it.
//!
//! A command runs at once (a `set` with seconds starts its tween now; a
//! `spawn` adds the copy now, so later commands can name it), except
//! `destroy`, which waits for the end of the step. Events a rule causes go
//! to the back of the queue one level deeper; a cascade deeper than
//! [`MAX_DEPTH`] stops with an error event, as does a step past
//! [`MAX_EVENTS`] events. Nothing is recorded in a world without rules or a
//! listener, so plain scenes pay nothing.

use super::{Event, Game, ObjectId};
use crate::control::command::{Command, ObjectValue, Place};
use crate::scene_file::{Rule, Timer, When};

/// How deep events may cause events in one step.
pub const MAX_DEPTH: u8 = 10;
/// Most events one step may have.
pub const MAX_EVENTS: usize = 10_000;
/// Most timers a scene keeps (its own and those commands and scripts start).
pub const MAX_TIMERS: usize = 1000;
/// A slot that is not drawn (in `Game::drawn`).
pub(super) const NOT_DRAWN: u32 = u32::MAX;

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// The scene began (its first step).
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
    /// A tween of this property ended.
    Finished(ObjectValue),
    Timer(String),
    /// Sent by an `emit` command or [`Game::emit_event`] (`other`: the sender).
    Custom(String),
    /// Every step, before the timers; only while a script handles it.
    Step,
    /// It started touching `other` (physics); the step's impulse, newton seconds.
    Hit(f32),
    /// This scene is about to be replaced by the one named (`switch.rs`).
    Leaving(String),
    /// This scene was loaded by a switch from the one named (after `start`).
    SceneLoaded(String),
    /// A save of this version was loaded (after `scene_loaded`).
    SaveLoaded(u32),
    /// The player went back to its start: "killed" or "fell" (`player.rs`).
    Respawned(String),
    /// The track named played to its end (an object's, the scene's or a camera's).
    TrackFinished(String),
    /// The clip named, not looping, reached its end on the object.
    ClipFinished(String),
    /// A blend of this scene property ended.
    SceneFinished(crate::control::command::SceneValue),
    /// The UI did something (`args`: what, the element's path, its value).
    Ui,
    /// A text field changed the named value it edits (`args`: name, value, path).
    ValueChanged,
}

impl EventKind {
    /// Its name, as `on` lines and script handlers write it (a custom event's own name).
    pub fn name(&self) -> &str {
        match self {
            EventKind::Start => "start",
            EventKind::Step => "step",
            EventKind::Timer(_) => "timer",
            EventKind::Touched => "touched",
            EventKind::Left => "left",
            EventKind::Collected => "collected",
            EventKind::Spawned => "spawned",
            EventKind::Destroyed => "destroyed",
            EventKind::Finished(_) => "finished",
            EventKind::Hit(_) => "hit",
            EventKind::Leaving(_) => "leaving",
            EventKind::SceneLoaded(_) => "scene_loaded",
            EventKind::SaveLoaded(_) => "save_loaded",
            EventKind::Respawned(_) => "respawned",
            EventKind::TrackFinished(_) => "track_finished",
            EventKind::ClipFinished(_) => "clip_finished",
            EventKind::SceneFinished(_) => "scene_finished",
            EventKind::Ui => "ui",
            EventKind::ValueChanged => "value_changed",
            EventKind::Custom(name) => name,
        }
    }
}

/// One event of a step.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldEvent {
    pub kind: EventKind,
    /// The object it is about (`None`: the scene's: start, step, timer, custom).
    pub about: Option<ObjectId>,
    /// The object that caused it, if any.
    pub other: Option<ObjectId>,
    /// 0 for what the step did, one more for each rule in between.
    pub depth: u8,
    /// What a script's `emit` sent along (empty for everything else).
    pub args: Args,
}

/// The values a script's `emit` sends with its event (equal when every value is).
#[derive(Clone, Debug, Default)]
pub struct Args(pub Vec<crate::script::Value>);

impl PartialEq for Args {
    fn eq(&self, other: &Args) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a.equals(b))
    }
}

/// Something that hears every event after the scene's rules (a script host).
pub trait Listener {
    /// Called once per event, in order; it may change the world through the
    /// `Game` API (events it causes go one level deeper).
    fn heard(&mut self, game: &mut Game, event: &WorldEvent);
}

/// A scene timer while the game runs.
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
    /// The scene's own `on` lines.
    scene: Vec<Rule>,
    /// Every value on its way, in key order (`channels.rs`).
    pub(super) channels: Vec<super::channels::Channel>,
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
    pub(super) queued_removals: std::collections::HashSet<(u32, u32)>,
    /// Attached objects' slots, parents before children.
    pub(super) linked: Vec<u32>,
    /// What each of `linked` needs to be placed again (`attach.rs`).
    pub(super) link_state: Vec<super::attach::LinkState>,
    /// Slots whose place may have changed since attached objects were last
    /// placed: a flag by slot, and the same slots as a list (to clear them).
    pub(super) shifted: Vec<bool>,
    pub(super) shifted_list: Vec<u32>,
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
    /// The events the scene file's `on` lines wait for (`events::bit`s).
    pub(super) line_events: u32,
    /// The events a line or a script handler waits for: those that cost
    /// something to watch are sent only then (`events.rs`).
    pub(super) heard: u32,
    /// What this step set, while tracing (`timeline.rs`), and how many more past the cap.
    pub(super) tracing: bool,
    pub(super) changes: Vec<super::channels::Target>,
    pub(super) more_changes: usize,
    /// The scene's object tracks (`tracks.rs`).
    pub(super) tracks: Vec<super::tracks::ObjectTrack>,
}

impl Rules {
    /// The depth an event caused now gets.
    pub(super) fn depth_now(&self) -> u8 {
        self.depth
    }

    pub(super) fn set_depth(&mut self, depth: u8) {
        self.depth = depth;
    }

    /// Starts timer `name` again from now (step `now`): it fires every
    /// `every` steps (once unless `repeat`). A timer of that name, the
    /// scene's too, is replaced; a new one goes after the others.
    pub(super) fn start_timer(&mut self, name: &str, every: u64, repeat: bool, now: u64) {
        let every = every.max(1);
        let clock = Clock { name: name.to_string(), every, repeat, next: Some(now + every) };
        match self.clocks.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name)) {
            Some(c) => *c = clock,
            None => self.clocks.push(clock),
        }
    }

    /// Stops timer `name` (a one-shot that fired is stopped already); false if there is none so called.
    pub(super) fn stop_timer(&mut self, name: &str) -> bool {
        match self.clocks.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name)) {
            Some(c) => {
                c.next = None;
                true
            }
            None => false,
        }
    }

    /// Steps until timer `name` fires next from step `now` (`None`: not running).
    pub(super) fn timer_left(&self, name: &str, now: u64) -> Option<u64> {
        let c = self.clocks.iter().find(|c| c.name.eq_ignore_ascii_case(name))?;
        c.next.map(|n| n.saturating_sub(now))
    }

    /// Timer `name`'s property for `get_timer` at step `now` (`None`: no timer so called).
    pub(super) fn timer_get(&self, name: &str, prop: &str, now: u64) -> Option<crate::script::Value> {
        use crate::script::Value as V;
        let c = self.clocks.iter().find(|c| c.name.eq_ignore_ascii_case(name))?;
        let seconds = |steps: u64| V::Num(steps as f64 / crate::control::STEPS_PER_SECOND as f64);
        Some(match prop {
            "left" => c.next.map_or(V::Nil, |n| seconds(n.saturating_sub(now))),
            "running" => V::Bool(c.next.is_some()),
            "every" => seconds(c.every),
            _ => V::Bool(c.repeat),
        })
    }

    /// Changes timer `name`'s property for `set_timer` at step `now`.
    pub(super) fn timer_set(
        &mut self,
        name: &str,
        prop: &str,
        value: &crate::script::Value,
        now: u64,
    ) -> Result<(), String> {
        use crate::script::Value as V;
        let c = self.clocks.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name));
        let c = c.ok_or_else(|| format!("there is no timer called {name} (start_timer makes one)"))?;
        let steps = |n: f64| match n > 0.0 && n <= crate::control::command::MAX_TIMER as f64 {
            true => Ok(((n * crate::control::STEPS_PER_SECOND as f64).round() as u64).max(1)),
            false => Err(format!("a timer's {prop} takes more than 0 and at most 3600 seconds, not {n}")),
        };
        match (prop, value) {
            ("left", V::Nil) => c.next = None,
            ("left", V::Num(n)) => c.next = Some(now + steps(*n)?),
            ("every", V::Num(n)) => c.every = steps(*n)?,
            ("repeat", V::Bool(b)) => c.repeat = *b,
            ("left", _) => return Err(format!("a timer's left takes seconds or nil, not a {}", value.ty().name())),
            _ => return Err(format!("a timer's {prop} takes a {}", if prop == "repeat" { "bool" } else { "number" })),
        }
        Ok(())
    }

    /// Every timer's name, the scene's first.
    pub(super) fn timer_names(&self) -> Vec<String> {
        self.clocks.iter().map(|c| c.name.clone()).collect()
    }

    pub(super) fn new(timers: &[Timer], scene: Vec<Rule>, listening: bool) -> Rules {
        let clocks = timers
            .iter()
            .map(|t| Clock { name: t.name.clone(), every: t.steps(), repeat: t.repeat, next: Some(t.steps()) })
            .collect();
        Rules { clocks, scene, listening, ..Rules::default() }
    }
}

impl Game {
    /// Makes the world record its events (for [`Game::events`]) and run its
    /// rules even without `on` lines; a listener turns this on too.
    pub fn listen(&mut self) {
        self.rules.listening = true;
    }

    /// Hears every event from now on, after the scene's rules (see [`Listener`]).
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
        self.emit_with(kind, about, other, Args::default());
    }

    /// [`Game::emit`] with values for the handlers (a script's `emit`).
    pub(super) fn emit_with(&mut self, kind: EventKind, about: Option<ObjectId>, other: Option<ObjectId>, args: Args) {
        if !self.rules.listening || self.rules.overflowed {
            return;
        }
        let event = WorldEvent { kind, about, other, depth: self.rules.depth, args };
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
        if self.steps == self.born() + 1 {
            self.emit(EventKind::Start, None, None);
            self.arrival_events();
        }
        if self.waits_for("step") {
            self.emit(EventKind::Step, None, None);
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
            self.run_scripts(&event);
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

    /// [`Game::end_rules`] for a drain after the step (a switch's `leaving`):
    /// its events join the step's instead of replacing them.
    pub(super) fn end_more_rules(&mut self) {
        let (mut fired, mut text) = (std::mem::take(&mut self.rules.fired), std::mem::take(&mut self.rules.fired_text));
        self.end_rules();
        fired.append(&mut self.rules.fired);
        text.append(&mut self.rules.fired_text);
        (self.rules.fired, self.rules.fired_text) = (fired, text);
    }

    /// The last step's events as text, named while their objects were there
    /// ("touched door", "timer drop", "finished at door", "event open").
    pub fn event_lines(&self) -> &[String] {
        &self.rules.fired_text
    }

    /// Runs the rules `event` wakes (see the module notes for whose).
    fn wake(&mut self, event: &WorldEvent) {
        let custom = matches!(event.kind, EventKind::Custom(_));
        if !custom && self.rules.line_events & super::events::bit(event.kind.name()) == 0 {
            return; // no line waits for it
        }
        let matches = |r: &Rule| wakes(&r.when, &event.kind);
        let mut runs: Vec<(Option<ObjectId>, Rule)> = Vec::new();
        match event.about {
            Some(id) => {
                let Some(t) = self.get(id) else { return };
                runs.extend(t.rules.iter().filter(|r| matches(r)).map(|r| (Some(id), r.clone())));
            }
            None => {
                runs.extend(self.rules.scene.iter().filter(|r| matches(r)).map(|r| (None, r.clone())));
                for (id, t) in self.things().filter(|(_, t)| !t.template) {
                    runs.extend(t.rules.iter().filter(|r| matches(r)).map(|r| (Some(id), r.clone())));
                }
            }
        }
        for (this, rule) in runs {
            let owner = this.and_then(|id| self.get(id)).map_or("scene".to_string(), |t| t.name.clone());
            self.rules.report.push(Event::Rule(format!("{owner} on {}: {}", rule.when, rule.command)));
            if let Err(e) = self.run_in(&rule.command, this, event.other) {
                self.rules.report.push(Event::Error(format!("{owner} on {}: {} ({e})", rule.when, rule.command)));
            }
        }
    }

    /// The object `name` names (`self`, `other` or an object's name, any
    /// case), for a command whose self is `this` and other `other`.
    pub(super) fn target(
        &self,
        name: &str,
        this: Option<ObjectId>,
        other: Option<ObjectId>,
    ) -> Result<ObjectId, String> {
        let alive = |id: Option<ObjectId>, what: &str| {
            id.filter(|&id| self.get(id).is_some()).ok_or_else(|| format!("{what} is not there"))
        };
        if name.eq_ignore_ascii_case("self") {
            alive(this, "self")
        } else if name.eq_ignore_ascii_case("other") {
            alive(other, "other")
        } else {
            self.find(name).ok_or_else(|| format!("there is no '{name}'"))
        }
    }

    /// Carries out `command` (a rule's, or one touching `this` runs) whose
    /// self is `this` and other `other`; camera commands go to the cameras.
    pub fn run_in(&mut self, command: &Command, this: Option<ObjectId>, other: Option<ObjectId>) -> Result<(), String> {
        // A command between steps (a bind, the UI, a play line) sees and changes the
        // plain values, as the step's rules do; the noise goes back on after the next step.
        self.noise_off();
        let time = self.rules.time;
        match command {
            Command::PlayTrack(name) | Command::StopTrack(name)
                if self.run_object_track(name, matches!(command, Command::PlayTrack(_))) =>
            {
                Ok(())
            }
            Command::Set { .. } | Command::Add { .. } | Command::PlayTrack(_) | Command::StopTrack(_) => {
                let steps = self.steps;
                // An add from an object (an impulse) is felt by distance first (`noise.rs`).
                let command = &self.felt(command)?;
                match self.cameras.as_mut() {
                    Some(cameras) => cameras.run(command, steps),
                    None => Err(format!("this world has no cameras, so it can't '{command}'")),
                }
            }
            Command::SetObject { name, prop, value, seconds, ease } => {
                let id = self.target(name, this, other)?;
                self.set_property(id, *prop, value.clone(), *seconds, *ease)
            }
            Command::AddObject { name, prop, amount } => {
                let id = self.target(name, this, other)?;
                self.add_property(id, *prop, *amount)
            }
            Command::SetScene { prop, value, seconds, ease } => self.set_scene(*prop, value.clone(), *seconds, *ease),
            Command::AddScene { prop, amount } => self.add_scene(*prop, *amount),
            Command::SetPlayer { .. } | Command::AddPlayer { .. } => {
                self.player_asks.push(command.clone());
                Ok(())
            }
            Command::Bind(b) => {
                // The same line again (a script binding every step) adds nothing.
                if !self.binds.list.contains(b) {
                    if self.binds.list.len() >= super::binds::MAX_BINDINGS {
                        return Err(format!("a scene keeps at most {} bindings", super::binds::MAX_BINDINGS));
                    }
                    self.binds.list.push((**b).clone());
                }
                Ok(())
            }
            Command::Unbind(u) => {
                self.unbind(*u);
                Ok(())
            }
            Command::SetNoise { .. } | Command::AddNoise { .. } => self.run_noise(command),
            Command::Spawn { template, at } => {
                let piece = crate::scene_file::parse_piece::is_piece(template);
                let source = if piece { None } else { Some(self.target(template, this, other)?) };
                let point = match at {
                    None => None,
                    Some(Place::Point([x, y, z])) => Some(crate::math::Vec3::new(*x, *y, *z)),
                    Some(Place::Object(t)) => {
                        let id = self.target(t, this, other)?;
                        Some(self.get(id).map_or(crate::math::Vec3::ZERO, |t| t.place_at(time)))
                    }
                };
                match source {
                    Some(source) => self.spawn_copy(source, point, this).map(|_| ()),
                    None => self.spawn_piece(template, point, this).map(|_| ()),
                }
            }
            Command::Destroy(t) => {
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
            Command::UseCamera(name) => self.use_camera(name),
            Command::Emit(name) => {
                self.emit(EventKind::Custom(name.clone()), None, this);
                Ok(())
            }
            Command::LoadScene(name) => self.ask_scene(name),
            Command::RestartScene => self.ask_restart(),
            Command::SetValue { name, text } => {
                let value = match text.trim().parse::<f64>() {
                    Ok(n) if n.is_finite() && !text.trim().is_empty() => crate::script::Value::Num(n),
                    _ => crate::script::Value::text(text),
                };
                self.set_value(name, value)
            }
            Command::StartTimer { name, seconds, repeat } => {
                let known = self.rules.clocks.iter().any(|c| c.name.eq_ignore_ascii_case(name));
                if !known && self.rules.clocks.len() >= MAX_TIMERS {
                    // A stopped timer's place is free (it reads as not running either way).
                    match self.rules.clocks.iter().position(|c| c.next.is_none()) {
                        Some(i) => {
                            self.rules.clocks.remove(i);
                        }
                        None => return Err(format!("a scene keeps at most {MAX_TIMERS} running timers")),
                    }
                }
                let every = (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64;
                self.rules.start_timer(name, every, *repeat, self.steps);
                Ok(())
            }
            Command::StopTimer(name) => {
                self.rules.stop_timer(name);
                Ok(())
            }
            Command::PlaySound(_) | Command::StopSound { .. } | Command::SetBus { .. } | Command::AddBus { .. } => {
                self.run_sound(command, this, other)
            }
        }
    }

    /// Seconds until timer `name` fires next (`None`: it isn't running).
    pub fn timer_left(&self, name: &str) -> Option<f64> {
        let steps = self.rules.timer_left(name, self.steps)?;
        Some(steps as f64 / crate::control::STEPS_PER_SECOND as f64)
    }

    /// The names of objects commands may move, hide or remove (for `play`'s
    /// motion check, which leaves them out of the still world): every object
    /// with `on` lines or object commands, everything attached, and every
    /// object a rule, touch command or binding names.
    pub fn moved_by_rules(&self) -> Vec<String> {
        let mut names = Vec::new();
        let scene_rules = self.rules.scene.iter().map(|r| (None, &r.command));
        let rules = self.things().flat_map(|(_, t)| t.rules.iter().map(move |r| (Some(t), &r.command)));
        let touch = self.things().flat_map(|(_, t)| t.commands.iter().map(move |c| (Some(t), c)));
        let binds = self.binds.list.iter().filter_map(|b| match &b.action {
            crate::control::bind::BindAction::Command(c) => Some((None, c)),
            _ => None,
        });
        for (owner, command) in scene_rules.chain(rules).chain(touch).chain(binds) {
            // A camera's target or look-at object only gets looked at; the scene's properties move nothing.
            if matches!(
                command,
                Command::Set { .. }
                    | Command::Add { .. }
                    | Command::SetScene { .. }
                    | Command::AddScene { .. }
                    | Command::SetNoise { .. }
                    | Command::AddNoise { .. }
            ) {
                continue;
            }
            names.extend(owner.map(|t| t.name.clone()));
            let named = command.objects().into_iter();
            names.extend(
                named.filter(|n| !n.eq_ignore_ascii_case("self") && !n.eq_ignore_ascii_case("other")).map(String::from),
            );
        }
        names.extend(self.things().filter(|(_, t)| t.link.is_some()).map(|(_, t)| t.name.clone()));
        // An object a noise block drives moves too.
        names.extend(self.noises.iter().filter_map(|n| match &n.rig.target {
            crate::control::noise_command::NoiseTarget::Object(name, _) => Some(name.clone()),
            _ => None,
        }));
        names
    }

    /// An event as text: "touched door", "timer drop", "finished at door".
    pub fn event_text(&self, e: &WorldEvent) -> String {
        let name = |id: Option<ObjectId>| id.and_then(|id| self.get(id)).map_or("?".to_string(), |t| t.name.clone());
        let what = match &e.kind {
            EventKind::Start => return "start".into(),
            EventKind::Step => return "step".into(),
            EventKind::Hit(_) => return format!("hit {} {}", name(e.about), name(e.other)),
            EventKind::Timer(n) => return format!("timer {n}"),
            EventKind::Custom(n) => return format!("event {n}"),
            EventKind::Leaving(to) => return format!("leaving to {to}"),
            EventKind::SceneLoaded(from) => return format!("scene_loaded from {from}"),
            EventKind::SaveLoaded(v) => return format!("save_loaded version {v}"),
            EventKind::Respawned(why) => return format!("respawned {why}"),
            EventKind::TrackFinished(t) => return format!("track_finished {t}"),
            EventKind::ClipFinished(c) => return format!("clip_finished {c} {}", name(e.about)),
            EventKind::SceneFinished(p) => return format!("scene_finished {}", p.name()),
            EventKind::Ui | EventKind::ValueChanged => {
                let mut out = e.kind.name().to_string();
                for v in &e.args.0 {
                    out.push(' ');
                    crate::script::value::show(v, &mut |_| String::new(), &[], &mut out);
                }
                return out;
            }
            EventKind::Touched => "touched",
            EventKind::Left => "left",
            EventKind::Collected => "collected",
            EventKind::Spawned => "spawned",
            EventKind::Destroyed => "destroyed",
            EventKind::Finished(p) => return format!("finished {} {}", p.name(), name(e.about)),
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
        | (When::Destroyed, EventKind::Destroyed)
        | (When::Hit, EventKind::Hit(_))
        | (When::Step, EventKind::Step)
        | (When::Leaving, EventKind::Leaving(_))
        | (When::SceneLoaded, EventKind::SceneLoaded(_))
        | (When::SaveLoaded, EventKind::SaveLoaded(_))
        | (When::Respawned, EventKind::Respawned(_)) => true,
        (When::Finished(p), EventKind::Finished(q)) => p.map_or(true, |p| p == *q),
        (When::SceneFinished(p), EventKind::SceneFinished(q)) => p.map_or(true, |p| p == *q),
        (When::TrackFinished(a), EventKind::TrackFinished(b)) | (When::ClipFinished(a), EventKind::ClipFinished(b)) => {
            a.as_ref().map_or(true, |a| a.eq_ignore_ascii_case(b))
        }
        (When::Timer(a), EventKind::Timer(b)) | (When::Event(a), EventKind::Custom(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}
