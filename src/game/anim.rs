//! Objects that play clips (`crate::anim`): an object whose shape is a
//! moving glTF model and that has `clip` lines, or that a script gave a clip
//! value, carries an [`Animated`] part: its clips' player and, once it has
//! been posed, its own copy of the model's meshes. In the step (after the
//! rules, before physics and attached objects, `step.rs`) every such object
//! advances its clips by one step and, if its clips changed since its last
//! pose, is skinned into its copy (`Scene::pose_mesh`). An object whose
//! clips all weigh 0 shows the rest pose. A removed object's copy is kept
//! for the next object of the same model, so spawning and destroying
//! moving objects doesn't grow the scene's meshes. Clip values by name are
//! in `clip_values.rs`; bones (where they are, attaching to them) here.

use super::{Game, ObjectId, Thing};
use crate::anim::{ClipState, Player};
use crate::math::{Mat4, Vec3};
use crate::scene::{MeshId, Scene};

/// An object's clips and the meshes it poses.
#[derive(Debug, PartialEq)]
pub struct Animated {
    pub player: Player,
    /// The model's carrier this object was made from.
    source: MeshId,
    /// Its own copy of the model (`Scene::copy_model`), once posed.
    own: Option<MeshId>,
    /// The clips as they were at its last pose (`None`: never posed).
    posed: Option<Vec<ClipState>>,
}

/// A copy (a spawned object) plays the same clips on meshes of its own.
impl Clone for Animated {
    fn clone(&self) -> Self {
        Animated { player: self.player.clone(), source: self.source, own: None, posed: None }
    }
}

/// A copy of a posed object starts on the model's own meshes, never on the
/// original's copy (its pose gets meshes of its own when it first plays).
pub(super) fn unshare(copy: &mut Thing) {
    if let (Some(a), Some(o)) = (copy.anim.as_deref(), copy.object.as_mut()) {
        o.mesh = a.source;
    }
}

/// The game's moving objects: whether there are any, and spare mesh copies.
#[derive(Default)]
pub struct Anims {
    /// Some object has had clips (the step has work).
    pub any: bool,
    /// Copies left by removed objects: (the model's carrier, the copy).
    spare: Vec<(MeshId, MeshId)>,
}

/// The `clip` lines of an object as its first [`Animated`], if its mesh is a moving model.
pub fn from_lines(
    object: Option<&crate::scene::Object>,
    lines: &[crate::scene_file::Property],
    scene: &Scene,
) -> Option<Box<Animated>> {
    let mesh = object?.mesh;
    let rig = &scene.rig_of(mesh)?.rig;
    let mut player = Player::new(rig);
    let mut any = false;
    for line in lines {
        let crate::scene_file::Property::Clip(c) = line else { continue };
        let Some(i) = rig.clip(&c.name) else { continue }; // `check` reports unknown clips
        let state = &mut player.clips[i];
        (state.weight, state.speed, state.time, state.looping) = (c.weight, c.speed, c.time, c.looping);
        any = true;
    }
    any.then(|| Box::new(Animated { player, source: mesh, own: None, posed: None }))
}

impl Game {
    /// Every moving object's step: its clips advance, and it is posed if they changed.
    pub(super) fn step_anims(&mut self) {
        if !self.anims.any {
            return;
        }
        let step = self.steps;
        let wants = self.rules.wants.clip_finished;
        let mut ended = Vec::new();
        for slot in 0..self.slots.len() {
            let generation = self.slots[slot].generation;
            let Some(t) = self.slots[slot].thing.as_mut().filter(|t| !t.template) else { continue };
            let Some(a) = t.anim.as_deref_mut() else { continue };
            if let Some(rigged) = self.scene.rig_of(a.source) {
                let before: Vec<f32> = if wants { a.player.clips.iter().map(|c| c.time).collect() } else { Vec::new() };
                a.player.advance(&rigged.rig, step, crate::control::STEP);
                // A clip that doesn't loop and just reached its end (backwards: its start).
                for (i, &was) in before.iter().enumerate() {
                    let (c, length) = (&a.player.clips[i], rigged.rig.clips[i].length);
                    let end = if c.speed < 0.0 { 0.0 } else { length };
                    if !c.looping && c.weight > 0.0 && c.speed != 0.0 && was != end && c.time == end {
                        let id = ObjectId { index: slot as u32, generation };
                        ended.push((id, rigged.rig.clips[i].name.clone()));
                    }
                }
            }
        }
        for (id, clip) in ended {
            self.emit(super::rules::EventKind::ClipFinished(clip), Some(id), None);
        }
        self.pose_all();
    }

    /// Poses every object whose clips changed since its last pose: each
    /// one's palette in slot order, then every part's vertices at once, on
    /// several threads (`Scene::pose_meshes`: the same vertices).
    fn pose_all(&mut self) {
        // Its part meshes, their skins and the palette, per object to pose.
        type ToPose = (Vec<MeshId>, std::sync::Arc<[crate::gltf::Skin]>, Vec<Mat4>);
        let mut posed: Vec<ToPose> = Vec::new();
        for slot in 0..self.slots.len() {
            let Some(t) = self.slots[slot].thing.as_mut().filter(|t| !t.template) else { continue };
            let (Some(a), Some(object)) = (t.anim.as_deref_mut(), t.object.as_mut()) else { continue };
            let Some(rigged) = self.scene.rig_of(a.source).cloned() else { continue };
            if a.posed.as_ref() == Some(&a.player.clips) || (a.posed.is_none() && !a.player.playing()) {
                continue;
            }
            let own = match a.own {
                Some(own) => own,
                None => {
                    let at = self.anims.spare.iter().position(|(m, _)| *m == a.source);
                    let own = match at {
                        Some(i) => self.anims.spare.swap_remove(i).1,
                        None => self.scene.copy_model(a.source),
                    };
                    a.own = Some(own);
                    object.mesh = own;
                    self.dirty = true; // drawn with its own meshes from now on
                    own
                }
            };
            let palette = a.player.pose(&rigged.rig);
            posed.push((self.scene.parts_of(own).to_vec(), rigged.skins, palette));
            a.posed = Some(a.player.clips.clone());
        }
        let poses: Vec<_> = posed
            .iter()
            .flat_map(|(parts, skins, palette)| {
                let skinned = parts.iter().zip(skins.iter());
                skinned.map(move |(&part, skin)| (part, move |v: &mut [crate::mesh::Vertex]| skin.place(palette, v)))
            })
            .collect();
        let jobs: Vec<(MeshId, crate::scene::Pose)> = poses.iter().map(|(part, pose)| (*part, pose as _)).collect();
        self.scene.pose_meshes(&jobs);
    }

    /// Poses every object with clips as its clips stand `time` seconds after
    /// the start, without a step (`shot` and `inspect` at `--time`, as spin
    /// and movers are functions of the time). Nothing else in the world moves.
    pub fn pose_clips_at(&mut self, time: f32) {
        if !self.anims.any || time <= 0.0 {
            return;
        }
        for slot in 0..self.slots.len() {
            let Some(a) = self.slots[slot].thing.as_mut().and_then(|t| t.anim.as_deref_mut()) else { continue };
            if let Some(rigged) = self.scene.rig_of(a.source) {
                a.player.advance(&rigged.rig.clone(), 0, time);
            }
            a.posed = Some(Vec::new()); // never equal to its clips: posed by the next lines
        }
        let steps = std::mem::replace(&mut self.steps, 0);
        self.pose_all();
        self.steps = steps;
        self.sync();
        self.scene.follow_all_parts();
    }

    /// Keeps a removed object's mesh copy for the next object of its model.
    pub(super) fn keep_spare(&mut self, gone: &Thing) {
        if let Some((a, own)) = gone.anim.as_deref().and_then(|a| Some((a, a.own?))) {
            self.anims.spare.push((a.source, own));
        }
    }

    /// The live object `id`'s rig and player, making the player if it has none yet.
    pub(super) fn player_of(
        &mut self,
        id: ObjectId,
    ) -> Result<(&mut Animated, std::sync::Arc<crate::gltf::Rig>), String> {
        let scene = &self.scene;
        let thing = self
            .slots
            .get_mut(id.index as usize)
            .and_then(|s| s.thing.as_mut().filter(|_| s.generation == id.generation));
        let thing = thing.ok_or("that object is gone")?;
        let name = thing.name.clone();
        let mesh = thing.object.as_ref().map(|o| o.mesh).ok_or(format!("'{name}' has no shape, so no clips"))?;
        let rigged = rig_for(scene, thing, mesh)
            .ok_or(format!("'{name}' has no clips: its shape is not a glTF model with animations or skins"))?;
        let rig = rigged.rig.clone();
        let source = thing.anim.as_ref().map_or(mesh, |a| a.source);
        let a = thing
            .anim
            .get_or_insert_with(|| Box::new(Animated { player: Player::new(&rig), source, own: None, posed: None }));
        self.anims.any = true;
        Ok((a, rig))
    }

    /// The names of `id`'s clips, in the file's order.
    pub fn clip_names(&self, id: ObjectId) -> Result<Vec<String>, String> {
        let rig = self.rig(id)?;
        Ok(rig.clips.iter().map(|c| c.name.clone()).collect())
    }

    /// The names of `id`'s bones (every node of its model), in the file's order.
    pub fn bone_names(&self, id: ObjectId) -> Result<Vec<String>, String> {
        let rig = self.rig(id)?;
        Ok(rig.nodes.iter().map(|n| n.name.clone()).collect())
    }

    pub(super) fn rig(&self, id: ObjectId) -> Result<std::sync::Arc<crate::gltf::Rig>, String> {
        let t = self.get(id).ok_or("that object is gone")?;
        let mesh =
            t.object.as_ref().map(|o| o.mesh).ok_or(format!("'{}' has no shape, so no clips or bones", t.name))?;
        rig_for(&self.scene, t, mesh).map(|r| r.rig.clone()).ok_or(format!(
            "'{}' has no clips or bones: its shape is not a glTF model with animations or skins",
            t.name
        ))
    }

    /// Bone `bone`'s place in object `id`'s model now: its pose at the last
    /// step, or its rest pose if the object has not played a clip.
    pub fn bone_matrix(&self, id: ObjectId, bone: usize) -> Option<Mat4> {
        let t = self.get(id)?;
        if let Some(m) = t.anim.as_ref().and_then(|a| a.player.globals.get(bone)) {
            return Some(*m);
        }
        let rig = self.rig(id).ok()?;
        rig.rest_globals().get(bone).copied()
    }

    /// The bone called `bone` on `id`, or an error naming the ones there are.
    pub fn bone_index(&self, id: ObjectId, bone: &str) -> Result<usize, String> {
        let rig = self.rig(id)?;
        rig.node(bone).ok_or_else(|| {
            let name = self.get(id).map(|t| t.name.as_str()).unwrap_or("");
            let names: Vec<&str> = rig.nodes.iter().map(|n| n.name.as_str()).collect();
            format!("'{name}' has no bone '{bone}'; it has: {}", names.join(", "))
        })
    }

    /// Where bone `bone` of `id` is in the world now.
    pub fn bone_at(&self, id: ObjectId, bone: &str) -> Result<Vec3, String> {
        let b = self.bone_index(id, bone)?;
        let t = self.get(id).ok_or("that object is gone")?;
        let o = t.object.as_ref().ok_or("it has no shape")?;
        let m = self.bone_matrix(id, b).ok_or("it has no bones")?;
        Ok(o.model_matrix(self.rules.time).transform_point(m.transform_point(Vec3::ZERO)))
    }
}

/// The rig of `thing`, whose drawn mesh is `mesh` (its own copy or the file's).
fn rig_for<'a>(scene: &'a Scene, thing: &Thing, mesh: MeshId) -> Option<&'a crate::scene::Rigged> {
    scene.rig_of(thing.anim.as_ref().map_or(mesh, |a| a.source))
}
