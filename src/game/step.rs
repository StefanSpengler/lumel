//! One world step, the only place the world changes. In this order:
//! 0. (before) the scene's input bindings fire (`binds`);
//! 1. (before) the player gets the scene's `player-*` values and any
//!    `set player` asked for (`player.rs`), then moves (`Player::advance_on`,
//!    a walking body against the solid objects its layers meet,
//!    `layers.rs`); a walking body that fell
//!    below `player-fall-limit` starts again;
//! 2. rules: the scripts' budget refills, `start` (first step), `step`
//!    (while a script handles it), due timers, then tweens move and object
//!    tracks play (`rules.rs`, `tweens.rs`, `tracks.rs`);
//! 3. touches: every object whose box the player's touch sphere (walking:
//!    the body grown by `BODY_TOUCH`; both grown by its `touch-reach`, and
//!    only if its `touched-by` has the player's layer) entered
//!    this step (outside at the last step, inside now), in slot order, with
//!    positions at this step's time (and `left` for those it left);
//! 4. their effects, object by object in that order: collect (score +1, the
//!    object is removed), each trigger (start or stop its slide from this
//!    step, remove the named object, or ask for the named camera), each
//!    command (`set`, `add`, `play-track`, `stop-track`: `Game::run`), kill (queued);
//! 5. spawners whose timer is due (every N steps from the start) make a copy
//!    of their template if fewer than their maximum are alive;
//! 6. the rules' drain (each event's `on` lines, the scripts' handlers,
//!    then the listener);
//! 7. removals and destroys (each sends `destroyed` first, then a drain),
//!    then the copies (`spawned`, a drain, removals again), then walkers
//!    move (`walkers.rs`), then physics
//!    bodies move (`physics.rs`, the walking player pushing) and send `hit`
//!    when something wants it (a drain and removals again), then attached
//!    objects follow their parents and a rider is carried, then a queued
//!    kill sends the player to the start, then the step's `set player`
//!    commands move it (`player.rs`), then the walk map is made again
//!    where a blocker moved (`walkmap.rs`); last, particles step where their
//!    objects now are (`particles.rs`);
//! 8. (after) the cameras place the view (`cameras`), while paused too.
//!
//! An object removed this step still had its touch counted. Triggering a
//! missing or removed object does nothing. A removed template makes its
//! spawners stop. Touching again needs leaving the box first. A scene
//! without rules does exactly what it did before rules existed: no events
//! are made, and steps 2, 6 and the rule parts of 7 do nothing.

use super::rules::EventKind;
use super::{Game, ObjectId, Thing};
use crate::control::{Input, Mode, Player, Walker};
use crate::render::RenderSettings;
use crate::scene_file::Action;

/// Something that happened in a step.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Collected(String),
    Triggered {
        by: String,
        action: Action,
        target: String,
    },
    /// Sent back to the start by this object.
    Killed(String),
    Spawned(String),
    /// The walking body fell out of the world and starts again.
    Fell,
    /// Touching `by` ran a command (as text: "set camera follow fov 40 0.5").
    Ran {
        by: String,
        command: String,
    },
    /// A destroy or remove command (or its parent's) removed it.
    Destroyed(String),
    /// A rule ran: "OBJECT on EVENT: COMMAND" ("scene" for the scene's own lines).
    Rule(String),
    /// A rule's command could not be done, or too many events: what and why.
    Error(String),
    /// A script's `print` line.
    Log(String),
    /// A script stopped with an error: "FILE:LINE: what (in FUNCTION)".
    ScriptError(String),
    /// Another scene replaced this one: "FROM -> TO" (`switch.rs`).
    Scene(String),
    /// A save was written or loaded: "saved SLOT", "loaded SLOT (version N): NAME=VALUE..." (`saving.rs`).
    Save(String),
}

impl Event {
    /// The player went back to the start (killed, or fell out of the world).
    pub fn sends_back(&self) -> bool {
        matches!(self, Event::Killed(_) | Event::Fell)
    }
}

impl std::fmt::Display for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Event::Collected(name) => write!(f, "collected {name}"),
            Event::Triggered { by, action, target } => write!(f, "{by} triggered {} {target}", action.name()),
            Event::Killed(by) => write!(f, "killed by {by}"),
            Event::Spawned(name) => write!(f, "spawned {name}"),
            Event::Fell => write!(f, "fell out of the world"),
            Event::Ran { by, command } => write!(f, "{by} ran {command}"),
            Event::Destroyed(name) => write!(f, "destroyed {name}"),
            Event::Rule(rule) => write!(f, "rule {rule}"),
            Event::Error(what) => write!(f, "rule error: {what}"),
            Event::Log(line) => write!(f, "log {line}"),
            Event::ScriptError(what) => write!(f, "script error: {what}"),
            Event::Scene(what) => write!(f, "scene {what}"),
            Event::Save(what) => write!(f, "{what}"),
        }
    }
}

/// One fixed step for the window and `play`: the player moves, then, if the
/// clock ran (not paused), the world takes its step, then the cameras (if
/// the scene has any; paused too, so the view still turns). Returns what happened.
pub fn advance(player: &mut Player, game: &mut Game, input: &Input, settings: &mut RenderSettings) -> Vec<Event> {
    if !game.begun {
        game.begin(player);
    }
    game.bind_step(input, false);
    game.note_input(input, player.paused);
    // Without a UI (`ui::advance` takes them first when there is one), UI actions do nothing.
    game.take_ui_actions();
    game.drive_player(player);
    if let Some(on) = game.take_antialias() {
        settings.antialias = on; // a scene's `antialias` line, or set from a menu or a script
    }
    let walked = player.advance_on(input, settings, &super::layers::PlayerGround(game));
    game.touched = walked.touched;
    game.wanted = walked.wanted;
    // The clock ran unless paused (its f32 time may not show a step at late times).
    let events = if player.paused { Vec::new() } else { game.step(player) };
    // A camera track that ends here is heard at the next step's start (only while a script listens).
    let ends = game.rules.wants.track_finished && game.cameras.is_some();
    let before: Vec<String> = match (ends, &game.cameras) {
        (true, Some(c)) => c.tracks_playing().into_iter().map(str::to_string).collect(),
        _ => Vec::new(),
    };
    game.step_cameras(player, events.iter().any(Event::sends_back) || game.player_sent);
    if let (false, Some(c)) = (before.is_empty(), &game.cameras) {
        let after = c.tracks_playing();
        let ended: Vec<String> = before.into_iter().filter(|t| !after.contains(&t.as_str())).collect();
        for name in ended {
            game.emit(EventKind::TrackFinished(name), None, None);
        }
    }
    events
}

impl Game {
    /// Sets what the player is inside of where it starts, so that only
    /// entering counts as a touch, and places the first camera.
    pub(super) fn begin(&mut self, player: &mut Player) {
        let time = player.time();
        self.rules.time = time;
        for &index in &self.active {
            if let Some(t) = self.slots[index as usize].thing.as_mut().filter(|t| t.touchable()) {
                t.touching = t.touched_by(player, time);
            }
        }
        self.begun = true;
        if self.cameras.as_ref().is_some_and(|c| !c.begun()) {
            self.step_cameras(player, false);
        }
    }

    /// The world's step at the player's clock. Use [`advance`], which also
    /// moves the player and skips the step while the clock is paused.
    pub fn step(&mut self, player: &mut Player) -> Vec<Event> {
        if !self.begun {
            self.begin(player);
        }
        self.steps += 1;
        self.tell_saves();
        self.scene.env.step = self.steps;
        self.clear_asks();
        // Marks last one step: the scripts draw this step's anew.
        self.scene.marks.clear();
        // The step sees and changes properties without their noise (`noise.rs`).
        self.noise_off();
        let mut fell = Vec::new();
        // A walking body that fell out of the world starts again.
        if player.mode == Mode::Walk && player.body().bounds().min.y < player.feel.fall_limit {
            player.camera = self.start;
            player.walker = Walker::default();
            fell.push(Event::Fell);
            self.respawned = Some("fell");
        }
        let time = player.time();
        let feet = if player.mode == Mode::Walk { player.feel.eye_height } else { 0.0 };
        self.player_at = player.camera.position - crate::math::Vec3::new(0.0, feet, 0.0);
        self.player_turn = [player.camera.yaw, player.camera.pitch];
        // Rules (`rules.rs`): start, timers and tweens come first.
        let ride = self.rider(player);
        self.refill_scripts();
        self.begin_rules(time);
        if let Some(why) = self.respawned.take() {
            self.emit(EventKind::Respawned(why.into()), None, None);
        }
        self.advance_tweens();
        self.advance_scene_ramps();
        let tracks = self.tracks_playing();
        if tracks {
            self.play_tracks();
        }
        let mut changed = Vec::new();
        for &index in &self.active {
            let slot = &mut self.slots[index as usize];
            let Some(t) = slot.thing.as_mut().filter(|t| t.touchable()) else { continue };
            let inside = t.touched_by(player, time);
            if inside != t.touching {
                changed.push((ObjectId { index, generation: slot.generation }, inside));
            }
            t.touching = inside;
        }

        let (mut events, mut removals, mut kill) = (fell, Vec::new(), false);
        for (id, entered) in changed {
            if !entered {
                self.emit(EventKind::Left, Some(id), None);
                continue;
            }
            self.emit(EventKind::Touched, Some(id), None);
            let t = self.get(id).expect("touched objects are removed only below");
            let (name, collectible, killer, triggers) = (t.name.clone(), t.collectible, t.kill, t.triggers.clone());
            let commands = t.commands.clone();
            if collectible {
                self.score += 1;
                removals.push(id);
                events.push(Event::Collected(name.clone()));
                self.emit(EventKind::Collected, Some(id), None);
            }
            for (action, target) in triggers {
                if action == Action::Camera {
                    if let Some(cameras) = &mut self.cameras {
                        cameras.ask(&target);
                    }
                } else if let Some(target_id) = self.find(&target) {
                    match action {
                        Action::Remove => removals.push(target_id),
                        Action::Camera => {} // above: it names a camera
                        Action::Start | Action::Stop => {
                            let thing = self.get_mut(target_id).expect("found above");
                            if let Some(slide) = thing.object.as_mut().and_then(|o| o.slide.as_mut()) {
                                match action {
                                    Action::Start => slide.start(time),
                                    _ => slide.stop(time),
                                }
                                self.dirty = true;
                            }
                        }
                    }
                }
                events.push(Event::Triggered { by: name.clone(), action, target });
            }
            for command in commands {
                // `check` makes sure what it names is there; a world without it ignores it.
                if self.run_in(&command, Some(id), None).is_ok() {
                    events.push(Event::Ran { by: name.clone(), command: command.to_string() });
                }
            }
            if killer {
                kill = true;
                events.push(Event::Killed(name.clone()));
            }
        }

        let copies = self.due_copies();
        self.drain();
        events.append(&mut self.rules.report);
        self.remove_doomed(removals, player);
        events.append(&mut self.rules.report);
        for (spawner, copy, tags) in copies {
            events.push(Event::Spawned(copy.name.clone()));
            let id = self.spawn(copy);
            self.retag(id, tags);
            self.emit(EventKind::Spawned, Some(id), Some(spawner));
            // Its copies still alive, and the new one (the list never outgrows what is alive).
            // A spawner removed this step made its copy already, but keeps no list.
            let Some(s) = self.get(spawner).and_then(|t| t.spawner.as_ref()) else { continue };
            let alive = s.alive.iter().copied().filter(|&c| self.get(c).is_some()).chain([id]).collect();
            self.spawner_mut(spawner).alive = alive;
        }
        // Without rules, nothing more to do unless a command destroyed, attached or started a blend.
        let r = &self.rules;
        let ruled = r.listening || !r.doomed.is_empty() || !r.linked.is_empty() || !r.tweens.is_empty() || tracks;
        if ruled {
            self.drain();
            self.remove_doomed(Vec::new(), player);
        }
        self.step_anims(); // clips advance and pose before what rides a bone is placed
        self.step_walkers(player, time);
        self.step_physics(player, time);
        if self.rules.wants_hits {
            self.emit_hits();
            self.drain();
            self.remove_doomed(Vec::new(), player);
        }
        if ruled {
            if !self.rules.linked.is_empty() {
                self.place_children();
            }
            self.carry_rider(ride, player);
            self.end_rules();
            events.append(&mut self.rules.report);
        }
        if ruled {
            // Rule errors join the scripts' for `inspect` and `expect no-errors`.
            for e in &events {
                if let Event::Error(what) = e {
                    self.keep_error(what.clone());
                }
            }
        }
        if kill {
            player.camera = self.start;
            // A walking body starts again too, standing still.
            player.walker = Walker::default();
            self.respawned = Some("killed");
        }
        if !self.player_asks.is_empty() {
            self.answer_player(player); // a rule's or a script's `set player`, in this step
        }
        self.follow_blockers();
        self.sync();
        self.scene.follow_all_parts(); // models' parts go where the step put them
        self.sync_lights();
        self.step_particles(time);
        self.settle_asks();
        events
    }

    /// The copies due this step: (the spawner, its copy, its template's
    /// tags), in slot order. A spawner whose template is gone makes nothing.
    fn due_copies(&mut self) -> Vec<(ObjectId, Thing, super::TagSet)> {
        let due: Vec<ObjectId> = self
            .active_ids()
            .filter(|&id| {
                let t = self.get(id).expect("the active list holds live things");
                // Counted from the scene's own start (a switch keeps the step count going).
                !t.template && t.spawner.as_ref().is_some_and(|s| (self.steps - self.born()) % s.every == 0)
            })
            .collect();
        let mut copies = Vec::new();
        for id in due {
            let thing = self.get(id).expect("listed above");
            let spawner = thing.spawner.as_ref().expect("listed above");
            let alive = spawner.alive.iter().filter(|&&copy| self.get(copy).is_some()).count();
            let Some(template_id) = self.find(&spawner.template) else { continue };
            let Some(template) = self.get(template_id) else { continue };
            if alive >= spawner.max as usize {
                continue;
            }
            let mut copy = template.clone();
            copy.name = format!("{} #{}", template.name, spawner.made + 1);
            let shift = thing.at - template.at;
            copy.at = thing.at;
            if let Some(object) = copy.object.as_mut() {
                object.position += shift;
                if let Some(slide) = object.slide.as_mut() {
                    slide.to += shift;
                }
            }
            (copy.template, copy.touching) = (false, false);
            self.spawner_mut(id).made += 1;
            copies.push((id, copy, self.tags.set_of(template_id.index)));
        }
        copies
    }

    fn spawner_mut(&mut self, id: ObjectId) -> &mut super::Spawner {
        self.get_mut(id).and_then(|t| t.spawner.as_mut()).expect("a live spawner")
    }
}
