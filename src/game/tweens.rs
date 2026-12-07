//! Tweens: a property blending from one value to another over whole steps.
//! A tween is worked out from (start step, length, from, to, ease) every
//! time, never added up step by step, so it ends exactly on its value and
//! a replay gives the same bits. One runs per property of an object: a new
//! one replaces it and starts from where the property is now. A tween made
//! in step S first changes the value in step S+1 and ends in step S+N,
//! where its `finished` event comes; it is dropped in the step after (so
//! frames up to then still show it).
//!
//! Frames between two steps (the window draws them) show the value at the
//! fraction of the step they are at ([`Game::blend_frame`]), as spinning
//! and sliding objects already do. Only the drawn scene changes there; the
//! world itself changes only in the step.

use super::props::{Value, PROPS};
use super::{Game, ObjectId};

/// How a tween moves from its start to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    /// The same speed all the way.
    Linear,
    /// Starts and ends gently (smoothstep).
    Smooth,
    /// Starts slowly (quadratic).
    In,
    /// Ends slowly (quadratic).
    Out,
}

impl Ease {
    pub const ALL: [Ease; 4] = [Ease::Linear, Ease::Smooth, Ease::In, Ease::Out];

    pub fn name(self) -> &'static str {
        ["linear", "smooth", "in", "out"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Ease> {
        Ease::ALL.into_iter().find(|e| e.name().eq_ignore_ascii_case(name))
    }

    /// How far along at `u` of the time (0 to 1; 0 and 1 map to themselves exactly).
    pub fn apply(self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Ease::Linear => u,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
            Ease::In => u * u,
            Ease::Out => 1.0 - (1.0 - u) * (1.0 - u),
        }
    }
}

/// A property of one object on its way to a value.
#[derive(Clone, Debug, PartialEq)]
pub struct Tween {
    pub id: ObjectId,
    /// Index into [`PROPS`].
    pub prop: usize,
    /// The step it was made in (its value then is `from`).
    pub start: u64,
    /// Steps it takes (at least 1).
    pub steps: u64,
    pub from: Value,
    pub to: Value,
    pub ease: Ease,
}

impl Tween {
    /// The step it ends in.
    pub fn end(&self) -> u64 {
        self.start + self.steps
    }

    /// Its value at step `step` plus `fraction` of the next one.
    pub fn at(&self, step: u64, fraction: f32) -> Value {
        let done = (step as f32 - self.start as f32 + fraction) / self.steps as f32;
        let t = if step >= self.end() { 1.0 } else { self.ease.apply(done) };
        Value::mix(&self.from, &self.to, t).expect("only blending properties get tweens")
    }
}

impl Game {
    /// Sets property `prop` of `id` to `to` over `seconds` (rounded to whole
    /// steps; 0 sets it now), replacing a tween already running on it.
    pub(super) fn tween(
        &mut self,
        id: ObjectId,
        prop: usize,
        to: Value,
        seconds: f32,
        ease: Ease,
    ) -> Result<(), String> {
        let at = self.rules.tweens.binary_search_by_key(&(id.index, prop), |t| (t.id.index, t.prop));
        if let Ok(i) = at {
            self.rules.tweens.remove(i);
        }
        let steps = (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64;
        if steps == 0 {
            return self.put(id, prop, &to);
        }
        if !PROPS[prop].kind.blends() {
            return Err(format!("{} is on or off, so it can't change over time", PROPS[prop].name));
        }
        let from = self.property_now(id, prop)?;
        let tween = Tween { id, prop, start: self.steps, steps, from, to, ease };
        let i = self.rules.tweens.partition_point(|t| (t.id.index, t.prop) < (id.index, prop));
        self.rules.tweens.insert(i, tween);
        Ok(())
    }

    /// Moves every tween to this step, in (slot, property) order; those that
    /// end now send `finished`, those that ended last step are dropped.
    pub(super) fn advance_tweens(&mut self) {
        if self.rules.tweens.is_empty() {
            return;
        }
        let mut tweens = std::mem::take(&mut self.rules.tweens);
        tweens.retain(|t| {
            if self.get(t.id).is_none() {
                return false;
            }
            if self.steps > t.end() {
                self.refresh(t.id.index); // frames may have left an in-between value in the scene
                return false;
            }
            let value = t.at(self.steps, 0.0);
            self.put(t.id, t.prop, &value).expect("a live object with this property");
            if self.steps == t.end() {
                self.emit(super::rules::EventKind::Finished(t.prop), Some(t.id), None);
            }
            true
        });
        self.rules.tweens = tweens;
    }

    /// Shows what a frame `blend` of the way from the last step to the next
    /// sees (0 = the last step, 1 = the next): running tweens at that
    /// fraction, and attached objects following their parents at `time`, the
    /// frame's animation time. Only the drawn scene changes; nothing happens
    /// without tweens or attached objects.
    pub fn blend_frame(&mut self, blend: f32, time: f32) {
        if self.rules.tweens.is_empty() && self.rules.linked.is_empty() || self.dirty {
            return;
        }
        let blend = blend.clamp(0.0, 1.0);
        for t in &self.rules.tweens {
            let Some(look) = PROPS[t.prop].blend else { continue };
            let Some(&i) = self.drawn.get(t.id.index as usize) else { continue };
            if let Some(o) = self.scene.objects.get_mut(i as usize).filter(|_| i != super::rules::NOT_DRAWN) {
                look(o, &t.at(self.steps.saturating_sub(1), blend), time);
            }
        }
        self.place_children_drawn(time);
    }
}
