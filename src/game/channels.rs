//! Channels: every value that changes over time, in one list. A channel is
//! keyed by what it moves ([`Target`]: an object's property, the scene's
//! property, a clip's weight or speed) and gets its value from a source:
//! a ramp (a `set` with seconds, `set_scene`/`set_clip` with seconds, a
//! script's `set_T` with seconds) or a playing track's curve. One key has
//! one channel: a newer one takes the key over from where the value is
//! now (a `set` with seconds during a track takes that property from the
//! track; `play-track` takes its properties back). One ease list
//! (`control::command::Ease`) shapes every ramp and every track key.
//!
//! A value is worked out from (start step, length, from, to, ease) or from
//! the track's clock every time, never added up step by step, so it ends
//! exactly on its value and a replay gives the same bits. A ramp made in
//! step S first changes the value in step S+1 and ends in step S+N; a
//! track's channel ends with its track (not a looping one). Every channel
//! that ends sends its kind's `finished`: `finished` about the object (an
//! object's property), `scene_finished` (the scene's, while something
//! handles it); a clip's blend ends quietly, as it always did. A ramp stays
//! one step past its end so frames up to then still show it.
//!
//! Frames between two steps (the window draws them) show object values at
//! the fraction of the step they are at ([`Game::blend_frame`]), as
//! spinning and sliding objects already do. Only the drawn scene changes
//! there; the world itself changes only in the step. Channels move in key
//! order: objects by slot and property, then the scene's, then clips.

use super::props::{mix, row, ObjectValue, Value};
use super::rules::EventKind;
use super::{Game, ObjectId};
pub use crate::control::command::Ease;
use crate::control::command::SceneValue;

/// What a channel moves. Ordered: the order channels move in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// An object's property (by slot).
    Object(u32, ObjectValue),
    /// The scene's own property.
    Scene(SceneValue),
    /// Clip number `clip` of the object in slot `.0`: its weight (0) or speed (1).
    Clip(u32, u16, u8),
}

/// Where a channel's value comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// From `from` (its value in step `start`) to `to` over `steps` steps.
    Ramp { start: u64, steps: u64, from: Value, to: Value, ease: Ease },
    /// Curve `curve` of track `track` (an index into the scene's tracks);
    /// `key`: the key a switch or name was last put from (`u32::MAX`: none yet).
    Track { track: u16, curve: u16, key: u32 },
}

/// One value on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub target: Target,
    /// The object it moves (the scene's: none), to know it is still that one.
    pub owner: Option<ObjectId>,
    pub source: Source,
}

impl Source {
    /// A ramp's value at step `step` plus `fraction` of the next one.
    fn ramp_at(&self, step: u64, fraction: f32) -> Option<Value> {
        let Source::Ramp { start, steps, from, to, ease } = self else { return None };
        let done = (step as f32 - *start as f32 + fraction) / *steps as f32;
        let t = if step >= start + steps { 1.0 } else { ease.apply(done) };
        mix(from, to, t)
    }
}

impl Game {
    /// Ends the channel moving `target`, if any (its value stays where it is).
    pub(super) fn end_channel(&mut self, target: Target) {
        if let Ok(i) = self.rules.channels.binary_search_by_key(&target, |c| c.target) {
            self.rules.channels.remove(i);
        }
    }

    /// Puts `channel` in, replacing the one moving the same thing.
    pub(super) fn put_channel(&mut self, channel: Channel) {
        match self.rules.channels.binary_search_by_key(&channel.target, |c| c.target) {
            Ok(i) => self.rules.channels[i] = channel,
            Err(i) => self.rules.channels.insert(i, channel),
        }
    }

    /// A ramp of `target` from `from` to `to` over `seconds` (whole steps)
    /// from now, ending the channel moving it; false when it takes no steps
    /// (the caller sets the value now).
    fn ramp(
        &mut self,
        target: Target,
        owner: Option<ObjectId>,
        from: Value,
        to: Value,
        seconds: f32,
        ease: Ease,
    ) -> bool {
        self.end_channel(target);
        let steps = (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64;
        if steps == 0 {
            return false;
        }
        self.put_channel(Channel { target, owner, source: Source::Ramp { start: self.steps, steps, from, to, ease } });
        true
    }

    /// Sets property `prop` of `id` to `to` over `seconds` (rounded to whole
    /// steps; 0 sets it now), taking over from a channel already moving it.
    pub(super) fn tween(
        &mut self,
        id: ObjectId,
        prop: ObjectValue,
        to: Value,
        seconds: f32,
        ease: Ease,
    ) -> Result<(), String> {
        let target = Target::Object(id.index, prop);
        let steps = (seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64;
        if steps > 0 && !prop.blends() {
            return Err(format!("{} is on or off, so it can't change over time", prop.name()));
        }
        let from = if steps > 0 { self.property_now(id, prop)? } else { Value::Switch(false) };
        if !self.ramp(target, Some(id), from, to.clone(), seconds, ease) {
            return self.put(id, prop, &to);
        }
        Ok(())
    }

    /// The scene's property `p` to `to` over `seconds` from its value now (0: the caller sets it).
    pub(super) fn scene_ramp(&mut self, p: SceneValue, from: Value, to: Value, seconds: f32, ease: Ease) -> bool {
        self.ramp(Target::Scene(p), None, from, to, seconds, ease)
    }

    /// Clip `clip`'s weight (`which` 0) or speed (1) on `id` from `from` to `to` over `seconds`.
    pub(super) fn clip_ramp(
        &mut self,
        (id, clip, which): (ObjectId, usize, u8),
        (from, to): (f32, f32),
        seconds: f32,
        ease: Ease,
    ) -> bool {
        let (a, b) = (Value::numbers(&[from]), Value::numbers(&[to]));
        self.ramp(Target::Clip(id.index, clip as u16, which), Some(id), a, b, seconds, ease)
    }

    /// Moves every channel to this step, in key order: each puts its value,
    /// those that end now send their `finished`, ramps that ended last step
    /// and channels whose object is gone are dropped.
    pub(super) fn advance_channels(&mut self) {
        self.bind_tracks();
        if self.rules.channels.is_empty() {
            return;
        }
        let now = self.steps;
        let mut channels = std::mem::take(&mut self.rules.channels);
        channels.retain_mut(|c| self.move_channel(c, now));
        // Nothing starts a channel while they move (values go in, events wait in the queue).
        debug_assert!(self.rules.channels.is_empty());
        self.rules.channels = channels;
    }

    /// One channel's step; false when it is done.
    fn move_channel(&mut self, c: &mut Channel, now: u64) -> bool {
        if c.owner.is_some_and(|id| self.get(id).is_none()) {
            return false;
        }
        let (value, ends, kept) = match &mut c.source {
            Source::Ramp { start, steps, .. } if now > *start + *steps => {
                if let Target::Object(slot, _) = c.target {
                    self.refresh(slot); // frames may have left an in-between value in the scene
                }
                return false;
            }
            Source::Ramp { start, steps, .. } => {
                let ends = now == *start + *steps;
                (c.source.ramp_at(now, 0.0).expect("ramps blend numbers"), ends, true)
            }
            Source::Track { track, curve, key } => {
                let t = &self.rules.tracks[*track as usize];
                let Some(start) = t.start else { return false };
                let (seconds, ended) = t.seconds(start, now as f32);
                let curve = &t.rig.curves[*curve as usize];
                let value = if matches!(curve.keys[0].1, Value::Numbers(_)) {
                    curve.value_at(seconds)
                } else {
                    // A switch or a name goes in when its key comes, not every step.
                    let at = curve.key_at(seconds) as u32;
                    if std::mem::replace(key, at) == at && !ended {
                        return true;
                    }
                    curve.keys[at as usize].1.clone()
                };
                (value, ended, !ended)
            }
        };
        let owner = c.owner;
        match c.target {
            Target::Object(_, p) => {
                let id = owner.expect("an object's channel has its object");
                // An object that lost the property (no shape) skips it.
                if self.apply(id, p, &value).is_ok() && ends {
                    self.emit(EventKind::Finished(p), Some(id), None);
                }
            }
            Target::Scene(p) => {
                self.put_scene(p, &value);
                if ends && self.waits_for("scene_finished") {
                    self.emit(EventKind::SceneFinished(p), None, None);
                }
            }
            Target::Clip(_, clip, which) => {
                let id = owner.expect("a clip's channel has its object");
                let Value::Numbers(n) = value else { return false };
                self.note_change(c.target);
                if let Ok((a, _)) = self.player_of(id) {
                    if let Some(state) = a.player.clips.get_mut(clip as usize) {
                        *(if which == 0 { &mut state.weight } else { &mut state.speed }) = n[0];
                    }
                }
            }
        }
        kept
    }

    /// Puts a channel's `value` into `prop` of `id`: as `set` at once does
    /// (tags and layers through their own tables).
    pub(super) fn apply(&mut self, id: ObjectId, prop: ObjectValue, value: &Value) -> Result<(), String> {
        match (prop, value) {
            (ObjectValue::Tags, Value::Name(words)) => self.set_tags(id, words),
            (p, Value::Name(words)) if crate::control::object_value::takes_layers(p) => self.set_layers(id, p, words),
            _ => self.put(id, prop, value),
        }
    }

    /// The running channels, in key order (what moves, and from where).
    pub fn channels(&self) -> &[Channel] {
        &self.rules.channels
    }

    /// The slots whose objects a channel moves now (for frames between steps).
    pub(super) fn moving_slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.rules.channels.iter().filter_map(|c| match c.target {
            Target::Object(slot, _) => Some(slot),
            _ => None,
        })
    }

    /// Shows what a frame `blend` of the way from the last step to the next
    /// sees (0 = the last step, 1 = the next): object channels at that
    /// fraction, and attached objects following their parents at `time`, the
    /// frame's animation time. Only the drawn scene changes; nothing happens
    /// without channels or attached objects.
    pub fn blend_frame(&mut self, blend: f32, time: f32) {
        if self.rules.channels.is_empty() && self.rules.linked.is_empty() || self.dirty {
            return;
        }
        let blend = blend.clamp(0.0, 1.0);
        let last = self.steps.saturating_sub(1);
        for c in &self.rules.channels {
            let Target::Object(slot, p) = c.target else { continue };
            let Some(look) = row(p).blend else { continue };
            let Some(&i) = self.drawn.get(slot as usize) else { continue };
            let value = match &c.source {
                Source::Ramp { .. } => c.source.ramp_at(last, blend),
                Source::Track { track, curve, .. } => {
                    let t = &self.rules.tracks[*track as usize];
                    t.start.map(|start| t.rig.curves[*curve as usize].value_at(t.seconds(start, last as f32 + blend).0))
                }
            };
            let (Some(value), true) = (value, i != super::rules::NOT_DRAWN) else { continue };
            if let Some(o) = self.scene.objects.get_mut(i as usize) {
                look(o, &value, time);
            }
        }
        self.place_children_drawn(time);
        self.scene.follow_all_parts();
    }
}
