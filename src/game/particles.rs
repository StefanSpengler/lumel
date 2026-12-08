//! Objects that give particles: any object (with a shape or without) can
//! have a particle part (`particles on|off` and the `particle-...` lines),
//! kept by slot like a light, so a plain object costs nothing more. Its
//! properties are rows of the one property table (`particle_props.rs`), so
//! `set`, `add`, tweens, tracks, scripts, `inspect` and `expect` reach
//! them; `particles burst` fires a burst from a rule or a script.
//!
//! The parts live in the drawn scene itself (`Scene::particles`, a
//! [`Swarm`] each, in slot order), with `Game::particle_slots` saying whose
//! each is, so the step moves particles in place and the renderers read
//! them as they are. Each step, after the objects have moved
//! (`Game::step_particles`), every swarm of a live object takes its
//! object's place and turn at the step's time and steps once; a
//! template's swarm doesn't run and isn't drawn, a hidden object's runs
//! but isn't drawn. A swarm in local space rides its drawn object at each
//! frame's own time. Removing an object takes its particles with it; a
//! copy (`spawn`, scripts) gets the same settings and no particles yet.

use super::{Game, Thing};
use crate::control::command::{ObjectValue, Value};
use crate::math::Mat4;
use crate::particles::{Emitter, Swarm};
use crate::scene_file::Property;

/// The particle part an object's scene-file lines give it, if it has a
/// `particles` line (`on`: with its start burst waiting; `burst`: off, one burst waiting).
pub fn from_lines(parts: &[Property]) -> Option<Swarm> {
    let line = |p: &Property| match p {
        Property::Particle { prop, value } => Some((*prop, value.clone())),
        _ => None,
    };
    let lines: Vec<(ObjectValue, Value)> = parts.iter().filter_map(line).collect();
    let on = lines.iter().find_map(|(p, v)| match (p, v) {
        (ObjectValue::Particles, Value::Name(w)) => Some(w.as_str()),
        _ => None,
    })?;
    if on == "none" {
        return None;
    }
    let mut part = Some(Swarm::new("", Emitter { on: false, ..Emitter::default() }));
    for (prop, value) in lines.iter().filter(|(p, _)| *p != ObjectValue::Particles) {
        if let super::props::Setter::Particles(set) = super::props::row(*prop).set {
            set(&mut part, value);
        }
    }
    let emitter = part?.emitter;
    let mut swarm = Swarm::new("", Emitter { on: on == "on", ..emitter });
    if on == "burst" {
        swarm.burst();
    }
    Some(swarm)
}

impl Game {
    /// Gives each slot of a new world the particle part its lines describe.
    pub(super) fn load_particles(&mut self, parts: Vec<Option<Swarm>>) {
        self.particle_slots.clear();
        self.scene.particles.clear();
        for (slot, swarm) in parts.into_iter().enumerate() {
            if let Some(mut s) = swarm {
                s.name = self.slots[slot].thing.as_ref().map_or("", |t| t.name.as_str()).into();
                self.particle_slots.push(slot as u32);
                self.scene.particles.push(s);
            }
        }
    }

    /// The particle part of `slot`, if it has one.
    pub(super) fn particles_of(&self, slot: u32) -> Option<&Swarm> {
        let i = self.particle_slots.binary_search(&slot).ok()?;
        Some(&self.scene.particles[i])
    }

    /// Sets (or with `None` takes away) the particle part of `slot`.
    pub(super) fn set_particles(&mut self, slot: u32, part: Option<Swarm>) {
        match (self.particle_slots.binary_search(&slot), part) {
            (Ok(i), Some(p)) => self.scene.particles[i] = p,
            (Ok(i), None) => {
                self.particle_slots.remove(i);
                self.scene.particles.remove(i);
            }
            (Err(i), Some(mut p)) => {
                p.name = self.slots[slot as usize].thing.as_ref().map_or("", |t| t.name.as_str()).into();
                self.particle_slots.insert(i, slot);
                self.scene.particles.insert(i, p);
            }
            (Err(_), None) => {}
        }
    }

    /// Applies a particle row's setter to `slot`'s part in place (its live
    /// particles are not copied), making or removing the part as it says.
    pub(super) fn change_particles(&mut self, slot: u32, set: fn(&mut Option<Swarm>, &Value), value: &Value) {
        let Ok(i) = self.particle_slots.binary_search(&slot) else {
            let mut part = None;
            set(&mut part, value);
            return self.set_particles(slot, part);
        };
        let placeholder = Swarm::new("", Emitter::default());
        let mut part = Some(std::mem::replace(&mut self.scene.particles[i], placeholder));
        set(&mut part, value);
        self.set_particles(slot, part);
    }

    /// A copy's particle part: `source`'s settings, no particles yet.
    pub(super) fn copy_particles(&mut self, source: u32, copy: u32) {
        let Some(s) = self.particles_of(source) else { return };
        let fresh = Swarm::new("", s.emitter);
        self.set_particles(copy, Some(fresh));
    }

    /// Steps every swarm once at the step's `time` (see the module doc).
    pub(super) fn step_particles(&mut self, time: f32) {
        let dt = crate::control::STEP;
        for (swarm, &slot) in self.scene.particles.iter_mut().zip(&self.particle_slots) {
            let Some(t) = self.slots[slot as usize].thing.as_ref() else { continue };
            swarm.hidden = t.template || t.hidden;
            if t.template {
                continue;
            }
            if *swarm.name != *t.name {
                swarm.name = t.name.as_str().into();
            }
            let drawn = self.drawn.get(slot as usize).copied().filter(|&i| i != super::rules::NOT_DRAWN);
            swarm.ride = drawn;
            (swarm.layers, swarm.order) = t.object.as_ref().map_or((0, 0.0), |o| (o.layers, o.order));
            swarm.step(frame_of(t, time), time, dt);
        }
    }
}

/// An object's frame at `time`: where it is and how it is turned (no size).
fn frame_of(t: &Thing, time: f32) -> Mat4 {
    match &t.object {
        Some(o) => Mat4::translation(o.position_at(time)) * o.turn_matrix(time),
        None => Mat4::translation(t.place_at(time)),
    }
}
