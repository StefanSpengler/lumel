//! The running world: the objects of a level (or a built-in world) in slots
//! with index+generation IDs, the parts that make them act, and the score.
//! The world changes in one place only, its step (`step.rs`), which runs
//! once per fixed step right after `Player::advance` while the clock runs
//! (see [`advance`]). Renderers only read [`Game::scene`], which the step
//! rebuilds when objects come, go or start and stop moving. Spin and slides
//! are functions of the clock, so a frame between two steps is an
//! in-between picture of the same state.

mod step;
#[cfg(test)]
mod tests;

pub use step::{advance, Event};

use crate::camera::Camera;
use crate::level::{Action, Built, Level, Property};
use crate::math::{Aabb, Vec3};
use crate::scene::{Object, Scene};
use std::path::Path;

/// Radius of the player's touch sphere around the camera, in metres.
pub const TOUCH_RADIUS: f32 = 0.4;

/// Names one object for as long as it lives: once it is removed, its ID
/// finds nothing, even after a new object takes its slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectId {
    index: u32,
    generation: u32,
}

/// One object in the running world.
#[derive(Clone, Debug)]
pub struct Thing {
    pub name: String,
    /// Where it was put (a spawner puts its copies here).
    pub at: Vec3,
    /// What it draws as; `None` without a shape (not drawn, can't be touched).
    pub object: Option<Object>,
    pub collectible: bool,
    pub kill: bool,
    /// What touching it does to other objects, in file order.
    pub triggers: Vec<(Action, String)>,
    pub spawner: Option<Spawner>,
    /// Not in the world: not drawn, not touched; spawners copy it.
    pub template: bool,
    /// The box around its mesh before it is placed.
    local_box: Option<Aabb>,
    /// The touch sphere was inside its box at the last step.
    touching: bool,
}

/// A spawner part: a copy of `template` every `every` steps while fewer than `max` of its copies are alive.
#[derive(Clone, Debug)]
pub struct Spawner {
    pub every: u64,
    pub max: u32,
    pub template: String,
    /// Copies made so far (names them "TEMPLATE #N").
    made: u32,
    alive: Vec<ObjectId>,
}

impl Thing {
    fn new(name: String, at: Vec3, object: Option<Object>, parts: &[Property], scene: &Scene) -> Thing {
        let local_box = object.as_ref().and_then(|o| scene.mesh(o.mesh).bounds());
        let mut thing = Thing {
            name,
            at,
            object,
            collectible: false,
            kill: false,
            triggers: Vec::new(),
            spawner: None,
            template: false,
            local_box,
            touching: false,
        };
        for part in parts {
            match part {
                Property::Collectible => thing.collectible = true,
                Property::Kill => thing.kill = true,
                Property::Template => thing.template = true,
                Property::Trigger { action, target } => thing.triggers.push((*action, target.clone())),
                Property::Spawner { seconds, max, template } => {
                    let every = ((seconds * crate::control::STEPS_PER_SECOND as f32).round() as u64).max(1);
                    thing.spawner =
                        Some(Spawner { every, max: *max, template: template.clone(), made: 0, alive: vec![] });
                }
                _ => {}
            }
        }
        thing
    }

    /// Whether touching it does something (and it can be touched at all).
    pub fn touchable(&self) -> bool {
        !self.template && self.local_box.is_some() && (self.collectible || self.kill || !self.triggers.is_empty())
    }

    /// Whether the step has anything to do with it (touches or spawns).
    fn active(&self) -> bool {
        self.touchable() || (!self.template && self.spawner.is_some())
    }

    /// Whether the touch sphere around `point` reaches its box at `time`.
    fn touches(&self, point: Vec3, time: f32) -> bool {
        let (Some(local), Some(object)) = (self.local_box, &self.object) else { return false };
        // Far from it: no need to place the box (turning it costs sines and cosines).
        // The placed box stays inside a cube of half-size `reach` around its
        // position, so nothing further than reach * sqrt(3) can touch it.
        let corner = Vec3::new(
            local.min.x.abs().max(local.max.x.abs()),
            local.min.y.abs().max(local.max.y.abs()),
            local.min.z.abs().max(local.max.z.abs()),
        );
        let s = object.scale;
        let reach = corner.length() * s.x.abs().max(s.y.abs()).max(s.z.abs());
        if (object.position_at(time) - point).length() > reach * 3f32.sqrt() + TOUCH_RADIUS {
            return false;
        }
        let b = local.transformed(&object.model_matrix(time));
        (b.closest_point(point) - point).length() <= TOUCH_RADIUS
    }
}

struct Slot {
    generation: u32,
    thing: Option<Thing>,
}

/// The running world. See the module doc.
pub struct Game {
    /// What the renderers draw: every live object with a shape that is not a template, in slot order.
    scene: Scene,
    slots: Vec<Slot>,
    /// Empty slots, reused last-freed first.
    free: Vec<u32>,
    /// The slots the step looks at (touchable things and spawners), in slot
    /// order, so a big world of plain objects costs the step nothing.
    active: Vec<u32>,
    /// Every name an object has had since the start, lowercase (for `expect gone`).
    names: std::collections::HashSet<String>,
    start: Camera,
    score: u32,
    /// World steps since the start (spawner timers count these).
    steps: u64,
    /// The touch state was set from where the player started.
    begun: bool,
    /// The scene needs rebuilding.
    dirty: bool,
}

impl Game {
    /// The world of a level; model paths are relative to `dir`.
    pub fn from_level(level: &Level, dir: &Path) -> Result<Game, String> {
        let (scene, built) = level.build_objects(dir)?;
        let things =
            built.into_iter().map(|Built { name, at, object, parts }| Thing::new(name, at, object, &parts, &scene));
        let things: Vec<Thing> = things.collect();
        Ok(Game::new(scene, things, level.start_camera()))
    }

    /// A world from a built scene (objects with no parts); `start` is where a kill sends the player.
    pub fn from_scene(mut scene: Scene, start: Camera) -> Game {
        let objects = std::mem::take(&mut scene.objects);
        let things: Vec<Thing> =
            objects.into_iter().map(|o| Thing::new(o.name.to_string(), o.position, Some(o), &[], &scene)).collect();
        Game::new(scene, things, start)
    }

    fn new(scene: Scene, things: Vec<Thing>, start: Camera) -> Game {
        let active = (0..things.len() as u32).filter(|&i| things[i as usize].active()).collect();
        let names = things.iter().map(|t| t.name.to_ascii_lowercase()).collect();
        let slots = things.into_iter().map(|t| Slot { generation: 0, thing: Some(t) }).collect();
        let (free, score, steps) = (Vec::new(), 0, 0);
        let mut game = Game { scene, slots, free, active, names, start, score, steps, begun: false, dirty: true };
        game.sync();
        game
    }

    /// What to draw now.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn score(&self) -> u32 {
        self.score
    }

    /// World steps since the start.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Where the player starts, and where a kill sends it back to.
    pub fn start_camera(&self) -> Camera {
        self.start
    }

    /// Whether anything in the world can be collected (then the score is worth showing).
    pub fn keeps_score(&self) -> bool {
        self.things().any(|(_, t)| t.collectible)
    }

    /// The live object `id` names, if it is still alive.
    pub fn get(&self, id: ObjectId) -> Option<&Thing> {
        let slot = self.slots.get(id.index as usize)?;
        slot.thing.as_ref().filter(|_| slot.generation == id.generation)
    }

    fn get_mut(&mut self, id: ObjectId) -> Option<&mut Thing> {
        let slot = self.slots.get_mut(id.index as usize)?;
        slot.thing.as_mut().filter(|_| slot.generation == id.generation)
    }

    /// Every live object, in slot order.
    pub fn things(&self) -> impl Iterator<Item = (ObjectId, &Thing)> {
        self.slots.iter().enumerate().filter_map(|(i, slot)| {
            slot.thing.as_ref().map(|t| (ObjectId { index: i as u32, generation: slot.generation }, t))
        })
    }

    /// The first live object called `name` (any case), templates included.
    pub fn find(&self, name: &str) -> Option<ObjectId> {
        self.things().find(|(_, t)| t.name.eq_ignore_ascii_case(name)).map(|(id, _)| id)
    }

    /// Whether an object called `name` (any case) was ever in this world, alive now or not.
    pub fn ever_had(&self, name: &str) -> bool {
        self.names.contains(&name.to_ascii_lowercase())
    }

    /// Adds an object, in the last freed slot if there is one.
    pub fn spawn(&mut self, thing: Thing) -> ObjectId {
        self.dirty = true;
        self.names.insert(thing.name.to_ascii_lowercase());
        let active = thing.active();
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.thing = Some(thing);
                ObjectId { index, generation: slot.generation }
            }
            None => {
                self.slots.push(Slot { generation: 0, thing: Some(thing) });
                ObjectId { index: self.slots.len() as u32 - 1, generation: 0 }
            }
        };
        if active {
            if let Err(at) = self.active.binary_search(&id.index) {
                self.active.insert(at, id.index);
            }
        }
        id
    }

    /// The live things the step looks at, in slot order.
    fn active_ids(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.active.iter().map(|&index| ObjectId { index, generation: self.slots[index as usize].generation })
    }

    /// Removes the object `id` names; false if it was gone already.
    pub fn remove(&mut self, id: ObjectId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        let slot = &mut self.slots[id.index as usize];
        (slot.thing, slot.generation) = (None, slot.generation + 1);
        self.free.push(id.index);
        if let Ok(at) = self.active.binary_search(&id.index) {
            self.active.remove(at);
        }
        self.dirty = true;
        true
    }

    /// Rebuilds the scene from the slots if anything changed.
    fn sync(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.scene.objects.clear();
        for thing in self.slots.iter().filter_map(|s| s.thing.as_ref()).filter(|t| !t.template) {
            if let Some(object) = &thing.object {
                // Reports and --frame know it by its own name (a copy's, not its template's).
                let mut object = object.clone();
                object.name = thing.name.as_str().into();
                self.scene.objects.push(object);
            }
        }
    }

    /// The scene without what the player is meant to touch or what moves
    /// or goes out of the way (touch parts, slides, what a trigger removes):
    /// the still things the camera should not fly through, for the motion check.
    pub fn still_scene(&self) -> Scene {
        let mut scene = self.scene.clone();
        scene.objects.clear();
        let removed: Vec<&str> = (self.things().flat_map(|(_, t)| &t.triggers))
            .filter(|(action, _)| *action == Action::Remove)
            .map(|(_, target)| target.as_str())
            .collect();
        let removable = |name: &str| removed.iter().any(|r| r.eq_ignore_ascii_case(name));
        for (_, t) in self.things().filter(|(_, t)| !t.template && !t.touchable() && !removable(&t.name)) {
            if let Some(object) = t.object.as_ref().filter(|o| o.slide.is_none()) {
                scene.objects.push(object.clone());
            }
        }
        scene
    }

    /// The state in short text, one live object a line, for comparing two runs.
    pub fn summary(&self) -> String {
        let mut out = format!("steps {} score {}\n", self.steps, self.score);
        for (id, t) in self.things() {
            let slide = t.object.as_ref().and_then(|o| o.slide.as_deref().copied());
            out += &format!("{id:?} {} {:?} {:?} touching {}\n", t.name, t.at, slide, t.touching);
        }
        out
    }
}
