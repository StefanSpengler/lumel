//! The world's API for rules and code (a script host is written on top of
//! it without touching the step): find an object, read and set any property
//! (now or over time), spawn, destroy, attach and detach, send an event,
//! and read the last step's events (`rules.rs`). Everything here goes
//! through the property table (`props.rs`), so a property set in code does
//! exactly what the same `set object` line does.
//!
//! IDs ([`ObjectId`]) stay valid while the object lives and never find
//! another one after it is gone. Changes made between steps take effect at
//! once, as if a rule had made them at the last step's time.

use super::props::{row, Effect, Now, ObjectValue, Value};
use super::rules::{EventKind, NOT_DRAWN};
use super::{Ease, Event, Game, ObjectId, Thing};
use crate::control::Player;
use crate::math::Vec3;

/// Something going at the end of the step: what, who asked, its event's
/// depth, and whether a command asked (then the step's events say so).
type Doomed = (ObjectId, Option<ObjectId>, u8, bool);

impl Thing {
    /// Where it is at `time` (its slide's place, or where it was put).
    pub fn place_at(&self, time: f32) -> Vec3 {
        self.object.as_ref().map_or(self.at, |o| o.position_at(time))
    }
}

impl Game {
    /// Property `prop` of `id` now.
    pub fn property(&self, id: ObjectId, prop: ObjectValue) -> Result<Value, String> {
        self.property_now(id, prop)
    }

    pub(super) fn property_now(&self, id: ObjectId, prop: ObjectValue) -> Result<Value, String> {
        self.property_at(id, prop, self.rules.time)
    }

    /// [`Game::property`] at animation time `time` (where movers and spinners are then).
    pub fn property_at(&self, id: ObjectId, prop: ObjectValue, time: f32) -> Result<Value, String> {
        let t = self.get(id).ok_or("that object is gone")?;
        let parent = t.link.as_ref().and_then(|l| self.get(l.parent)).map(|p| p.name.as_str());
        let body = self.body_state(id.index);
        let name = prop.name();
        let light = self.light_of(id.index);
        let particles = self.particles_of(id.index);
        let walker = self.walk_now(id.index);
        let layers = &self.scene.layers;
        let now = Now { time, parent, body, tags: &self.tags, slot: id.index, light, particles, walker, layers };
        let walking = [ObjectValue::Walk, ObjectValue::Grounded, ObjectValue::Ground, ObjectValue::Blocked];
        (row(prop).get)(t, &now).ok_or_else(|| match row(prop).set {
            _ if prop.is_particle() => {
                format!("'{}' gives no particles (give it a particles on line), so it has no {name}", t.name)
            }
            _ if walking.contains(&prop) => {
                format!("'{}' is not a walker (give it a walker line), so it has no {name}", t.name)
            }
            super::props::Setter::Body => {
                format!("'{}' is not a physics body (give it a body line), so it has no {name}", t.name)
            }
            super::props::Setter::Light(_) => {
                format!("'{}' gives no light (give it a light point or light spot line), so it has no {name}", t.name)
            }
            _ if prop == ObjectValue::Asleep => {
                format!("'{}' is not a physics body, so it is never asleep", t.name)
            }
            _ => format!("'{}' has no shape, so it has no {name}", t.name),
        })
    }

    /// Whether the world has rules, timers or a listener (then `inspect` lists its properties).
    pub fn has_rules(&self) -> bool {
        self.rules.listening || !self.rules.clocks.is_empty()
    }

    /// The scene's timers: name and the step each fires next (`None`: a one-shot that has fired).
    pub fn timers(&self) -> Vec<(&str, Option<u64>)> {
        self.rules.clocks.iter().map(|c| (c.name.as_str(), c.next)).collect()
    }

    /// Sets property `prop` of `id` to `value`, at once (`seconds` 0) or
    /// blending there over `seconds` with `ease`; checks the value's type and range.
    pub fn set_property(
        &mut self,
        id: ObjectId,
        prop: ObjectValue,
        value: Value,
        seconds: f32,
        ease: Ease,
    ) -> Result<(), String> {
        if !prop.settable() {
            return Err(format!("{} is read-only", prop.name()));
        }
        if let Some(what) = prop.check(&value) {
            return Err(what);
        }
        let most = crate::control::command::MAX_SECONDS;
        if !(0.0..=most).contains(&seconds) {
            return Err(format!("{seconds} is not a time (use 0 to {most} seconds)"));
        }
        // Tags need the game's tag names, and never blend (`tags.rs`).
        if let (ObjectValue::Tags, Value::Name(words)) = (prop, &value) {
            return self.set_tags(id, words);
        }
        // So do layers (`layers.rs`).
        if let (true, Value::Name(words)) = (crate::control::object_value::takes_layers(prop), &value) {
            return self.set_layers(id, prop, words);
        }
        self.tween(id, prop, value, seconds, ease)
    }

    /// Adds `amount` to number property `prop` of `id` now, each number kept in its range.
    pub fn add_property(&mut self, id: ObjectId, prop: ObjectValue, amount: [f32; 4]) -> Result<(), String> {
        if !prop.settable() || !prop.blends() {
            return Err(format!("{} is not a number property commands can change", prop.name()));
        }
        let now = self.property_now(id, prop)?;
        self.tween(id, prop, super::props::added(prop, &now, &amount), 0.0, Ease::Linear)
    }

    /// Sets `prop` of `id` now and updates what depends on it.
    pub(super) fn put(&mut self, id: ObjectId, prop: ObjectValue, value: &Value) -> Result<(), String> {
        let time = self.rules.time;
        self.property_now(id, prop)?; // alive, and has it
        let at = match prop {
            ObjectValue::Size => self.property_now(id, ObjectValue::At).ok().map(|v| super::prop_table::vec3(&v)),
            _ => None,
        };
        self.note_change(super::channels::Target::Object(id.index, prop));
        let p = row(prop);
        let thing = self.get_mut(id).expect("checked above");
        p.apply(thing, value, time);
        let linked = thing.link.is_some();
        // A physics body moves itself each step: put the body there (or make
        // it that size where it is), not just its object.
        match prop {
            ObjectValue::At => self.teleport(id.index, Some(super::prop_table::vec3(value)), None),
            ObjectValue::Size => self.teleport(id.index, at, None),
            ObjectValue::Turn => self.teleport(id.index, None, Some(super::prop_table::radians(value))),
            ObjectValue::Velocity
            | ObjectValue::Mass
            | ObjectValue::Bounce
            | ObjectValue::Friction
            | ObjectValue::MaxSpeed
            | ObjectValue::PushOutSpeed => self.set_body(id.index, prop, value),
            ObjectValue::Walk => self.set_walk(id.index, super::prop_table::vec3(value)),
            _ => {}
        }
        if let super::props::Setter::Light(set) = p.set {
            let mut part = self.light_of(id.index).cloned();
            set(&mut part, value);
            self.set_light(id.index, part);
        }
        if let super::props::Setter::Particles(set) = p.set {
            self.change_particles(id.index, set, value);
        }
        match p.effect {
            Effect::Looks => self.refresh(id.index),
            Effect::Place | Effect::Solid => {
                if linked && p.effect == Effect::Place {
                    self.relink(id);
                }
                self.moved(id.index);
            }
            Effect::Touch => self.reactivate(id.index),
            Effect::Drawn => self.dirty = true,
            Effect::None => {}
        }
        self.sync_lights(); // a light's own numbers, or where its object is now
        Ok(())
    }

    /// Copies a slot's object into the drawn scene again (nothing if it isn't drawn).
    pub(super) fn refresh(&mut self, slot: u32) {
        let i = self.drawn.get(slot as usize).copied().unwrap_or(NOT_DRAWN);
        if self.dirty || i == NOT_DRAWN {
            return;
        }
        let Some(o) = self.slots[slot as usize].thing.as_ref().and_then(|t| t.object.as_ref()) else { return };
        let drawn = &mut self.scene.objects[i as usize];
        (drawn.position, drawn.rotation, drawn.scale, drawn.spin) = (o.position, o.rotation, o.scale, o.spin);
        drawn.material.clone_from(&o.material);
        (drawn.casts_shadow, drawn.layers) = (o.casts_shadow, o.layers);
        (drawn.opacity, drawn.shadow_opacity, drawn.order) = (o.opacity, o.shadow_opacity, o.order);
        drawn.slide.clone_from(&o.slide);
        self.scene.follow_parts(i as usize);
    }

    /// A slot moved, turned or changed size or solidness: its solid's reach and its drawn object.
    pub(super) fn moved(&mut self, slot: u32) {
        self.shift(slot);
        if let Some(reach) = self.slots[slot as usize].thing.as_ref().and_then(|t| t.reach()) {
            self.solids.add(slot, reach);
        }
        self.walker_moved(slot);
        self.query_changed(slot);
        self.refresh(slot);
    }

    /// Puts a slot in the step's active list, or takes it out, as its touch parts now say.
    pub(super) fn reactivate(&mut self, slot: u32) {
        let active = self.slots[slot as usize].thing.as_ref().is_some_and(|t| t.active());
        match (self.active.binary_search(&slot), active) {
            (Err(at), true) => self.active.insert(at, slot),
            (Ok(at), false) => {
                self.active.remove(at);
            }
            _ => {}
        }
    }

    /// A copy of `source` (a template or any live object) at `at` (else
    /// where the source is), named "SOURCE #N" (its own count, from 1); it
    /// sends `spawned` with `cause` as its other. Spawned now, into the slot
    /// freed last, if any.
    pub fn spawn_copy(
        &mut self,
        source: ObjectId,
        at: Option<Vec3>,
        cause: Option<ObjectId>,
    ) -> Result<ObjectId, String> {
        let s = self.get_mut(source).ok_or("the object to copy is gone")?;
        s.copies += 1;
        let name = format!("{} #{}", s.name, s.copies);
        self.copy_as(source, at, cause, name)
    }

    /// [`Game::spawn_copy`] called `name` (a spawned piece's part, `pieces.rs`).
    pub(super) fn copy_as(
        &mut self,
        source: ObjectId,
        at: Option<Vec3>,
        cause: Option<ObjectId>,
        name: String,
    ) -> Result<ObjectId, String> {
        let mut copy = self.get(source).ok_or("the object to copy is gone")?.clone();
        copy.name = name;
        let shift = at.map_or(Vec3::ZERO, |p| p - copy.at);
        copy.at += shift;
        if let Some(o) = copy.object.as_mut() {
            o.position += shift;
            if let Some(slide) = o.slide.as_mut() {
                slide.to += shift;
            }
        }
        (copy.template, copy.touching, copy.link, copy.copies) = (false, false, None, 0);
        super::anim::unshare(&mut copy);
        if let Some(spawner) = copy.spawner.as_mut() {
            (spawner.made, spawner.alive) = (0, Vec::new());
        }
        self.rules.report.push(Event::Spawned(copy.name.clone()));
        let tags = self.tags.set_of(source.index);
        let light = self.light_of(source.index).cloned();
        let id = self.spawn(copy);
        self.retag(id, tags);
        self.set_light(id.index, light);
        self.copy_particles(source.index, id.index);
        self.emit(EventKind::Spawned, Some(id), cause);
        Ok(id)
    }

    /// Destroys `id` (and what is attached to it) at the end of this step,
    /// or of the next one between steps; false if it is gone already.
    pub fn destroy(&mut self, id: ObjectId) -> bool {
        self.destroy_by(id, None)
    }

    /// [`Game::destroy`], asked for by `cause` (the `other` of its `destroyed` event).
    pub(super) fn destroy_by(&mut self, id: ObjectId, cause: Option<ObjectId>) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        if self.rules.queued_removals.insert((id.index, id.generation)) {
            let depth = self.rules.depth_now();
            self.rules.doomed.push((id, cause, depth));
        }
        true
    }

    /// The end of the step's removals: `first` (collected and triggered
    /// removals, in order), then every destroy asked for, in rounds: each
    /// round adds what is attached to them, sends `destroyed` while they
    /// are still there, drains, then removes them.
    pub(super) fn remove_doomed(&mut self, first: Vec<ObjectId>, player: &mut Player) {
        let mut batch: Vec<Doomed> = first.into_iter().map(|id| (id, None, 0, false)).collect();
        loop {
            self.rules.queued_removals.clear();
            batch.extend(std::mem::take(&mut self.rules.doomed).into_iter().map(|(id, c, d)| (id, c, d, true)));
            if batch.is_empty() {
                return;
            }
            batch = self.with_children(batch);
            if self.rules.listening {
                for &(id, cause, depth, _) in &batch {
                    self.rules.set_depth(depth);
                    if self.get(id).is_some() {
                        self.emit(EventKind::Destroyed, Some(id), cause);
                    }
                }
                self.rules.set_depth(0);
                self.drain();
            }
            let mut unlinked = false;
            let mut removed = Vec::new();
            for (id, _, _, said) in std::mem::take(&mut batch) {
                let Some(t) = self.get(id) else { continue };
                unlinked |= t.link.is_some();
                if said {
                    let name = t.name.clone();
                    self.rules.report.push(Event::Destroyed(name));
                }
                // The ID is this slot's thing now: what the body stood on is gone,
                // and the slot may hold something else from the next copy on.
                if !self.remove_slot(id) {
                    continue;
                }
                removed.push(id.index);
                if player.walker.standing_on == Some(id.index) {
                    (player.walker.standing_on, player.walker.on_ground) = (None, false);
                }
            }
            self.physics_removed_batch(&removed);
            if unlinked {
                self.order_links();
            }
        }
    }

    /// `batch` with everything attached to its objects after them (parents first), each once.
    fn with_children(&self, batch: Vec<Doomed>) -> Vec<Doomed> {
        let mut out: Vec<Doomed> = Vec::with_capacity(batch.len());
        let mut positions = std::collections::HashMap::with_capacity(batch.len());
        let key = |id: ObjectId| (id.index, id.generation);
        for item in batch {
            positions.entry(key(item.0)).or_insert_with(|| {
                out.push(item);
                out.len() - 1
            });
        }
        // Linked slots are parents first, so one pass finds grandchildren too.
        for &slot in &self.rules.linked {
            let Some(t) = self.slots[slot as usize].thing.as_ref() else { continue };
            let id = ObjectId { index: slot, generation: self.slots[slot as usize].generation };
            let parent = t.link.as_ref().expect("linked").parent;
            if let Some(&i) = positions.get(&key(parent)) {
                let (_, cause, depth, said) = out[i];
                positions.entry(key(id)).or_insert_with(|| {
                    out.push((id, cause, depth, said));
                    out.len() - 1
                });
            }
        }
        out
    }
}
