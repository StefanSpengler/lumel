//! Objects that give light: any object (with a shape or without) can have
//! a light part (`light point|spot` and the lines after it), which the game
//! keeps by slot, like tags, so a plain object costs nothing more. Its
//! properties (`light`, `shine`, `light-color`, `brightness`, `range`,
//! `aim`, `cone`, `light-shadows`) are rows of the one property table, so
//! `set`, tweens, tracks, scripts, `inspect` and `expect` all reach them.
//!
//! After every step (and every change between steps) [`Game::sync_lights`]
//! writes the drawn scene's lights: each shining light of a live, non-template
//! object, in slot order. A light rides the drawn object it belongs to (or
//! the drawn object it is attached to), so the renderers move and turn it
//! with that object at each frame's own time; a light with no drawn object
//! to ride stands where its object is at the step. Its aim is in its
//! object's own turn. Light numbers change once a step (60 times a second)
//! and are not blended between steps.

use super::{Game, Thing};
use crate::control::command::Value;
use crate::math::Vec3;
use crate::scene::{Light, LightKind};
use crate::scene_file::Property;

/// An object's light: what it shines like, and whether it shines now.
#[derive(Clone, Debug, PartialEq)]
pub struct LightPart {
    /// Its own place is unused here: it is where its object is.
    pub light: Light,
    pub shine: bool,
}

impl LightPart {
    pub fn new(kind: LightKind) -> LightPart {
        LightPart { light: Light { kind, ..Light::point(Vec3::ZERO) }, shine: true }
    }

    /// The light an object's scene-file lines give it, if it has a `light point|spot` line.
    pub fn from_lines(parts: &[Property]) -> Option<LightPart> {
        let kind = parts.iter().find_map(|p| match p {
            Property::Light { prop: crate::control::command::ObjectValue::Light, value: Value::Name(k) } => kind_of(k),
            _ => None,
        })?;
        let mut part = LightPart::new(kind);
        for p in parts {
            if let Property::Light { prop, value } = p {
                let mut some = Some(part.clone());
                if let super::props::Setter::Light(set) = super::props::row(*prop).set {
                    set(&mut some, value);
                }
                part = some.unwrap_or(part);
            }
        }
        Some(part)
    }
}

/// The kind a `light` word names (`none`: no light).
pub fn kind_of(word: &str) -> Option<LightKind> {
    match word {
        "point" => Some(LightKind::Point),
        "spot" => Some(LightKind::Spot),
        _ => None,
    }
}

impl Game {
    /// Gives each slot of a new world the light its lines describe.
    pub(super) fn load_lights(&mut self, parts: Vec<Option<LightPart>>) {
        self.lights = parts.into_iter().enumerate().filter_map(|(slot, p)| Some((slot as u32, p?))).collect();
        self.sync_lights();
    }

    /// The light part of `slot`, if it has one.
    pub(super) fn light_of(&self, slot: u32) -> Option<&LightPart> {
        let i = self.lights.binary_search_by_key(&slot, |l| l.0).ok()?;
        Some(&self.lights[i].1)
    }

    /// Sets (or with `None` takes away) the light part of `slot`.
    pub(super) fn set_light(&mut self, slot: u32, part: Option<LightPart>) {
        match (self.lights.binary_search_by_key(&slot, |l| l.0), part) {
            (Ok(i), Some(p)) => self.lights[i].1 = p,
            (Ok(i), None) => {
                self.lights.remove(i);
            }
            (Err(i), Some(p)) => self.lights.insert(i, (slot, p)),
            (Err(_), None) => {}
        }
    }

    /// Writes the drawn scene's lights from the light parts (see the module doc).
    pub(super) fn sync_lights(&mut self) {
        if self.lights.is_empty() && self.scene.lights.is_empty() {
            return;
        }
        let time = self.rules.time;
        let mut lights = std::mem::take(&mut self.scene.lights);
        lights.clear();
        for (slot, part) in &self.lights {
            let Some(t) = self.slots[*slot as usize].thing.as_ref() else { continue };
            if t.template || !part.shine {
                continue;
            }
            let mut light = Light { name: t.name.as_str().into(), ..part.light.clone() };
            (light.on, light.at, light.aim) = self.ride(*slot, t, part.light.aim, time);
            lights.push(light);
        }
        self.scene.lights = lights;
    }

    /// Where a light of `slot` is: the drawn object it rides and its place
    /// and aim in that object's frame, or (`None`) in the world at `time`.
    fn ride(&self, slot: u32, t: &Thing, aim: Vec3, time: f32) -> (Option<u32>, Vec3, Vec3) {
        let drawn = |slot: u32| self.drawn.get(slot as usize).copied().filter(|&i| i != super::rules::NOT_DRAWN);
        if let Some(i) = drawn(slot) {
            return (Some(i), Vec3::ZERO, aim);
        }
        if let Some(link) = t.link.as_deref() {
            if let Some(i) = drawn(link.parent.index).filter(|_| self.get(link.parent).is_some()) {
                let (at, aim) = link.in_parent(aim);
                return (Some(i), at, aim);
            }
        }
        let aim = match &t.object {
            Some(o) => o.turn_matrix(time).transform(crate::math::Vec4::new(aim.x, aim.y, aim.z, 0.0)).xyz(),
            None => aim,
        };
        (None, t.place_at(time), aim)
    }
}
