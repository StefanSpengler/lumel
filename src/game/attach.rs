//! Attached objects: a child keeps its place, turn and size relative to its
//! parent, so it moves, turns and scales with it. Attaching keeps where the
//! child is in the world; detaching leaves it there. Once per step, after
//! the rules, every child's world place is worked out from its parent's,
//! parents first (`Rules::linked` holds that order), at the step's time, so
//! a child follows a mover or a spinner too; frames between steps do the
//! same at their own time ([`Game::blend_frame`]). Only children that may
//! have moved are worked out again ([`LinkState`]): the rest would get the
//! same numbers, so a still world of thousands of parts costs next to nothing. A child's own mover stops
//! when it is attached (its slide is in world space); its own spin goes on.
//! Scale passes down along each axis, which is exact unless a parent is
//! both turned and stretched (then the child is not skewed, as it would be
//! with matrices).
//!
//! A child can ride one of its parent's bones instead ([`Game::attach_to`]):
//! the parent's frame is then its bone's place in the model's pose of the
//! step (`anim.rs`; the rest pose while it plays no clip), so a sword in a
//! hand swings with the arm. A light attached to a bone shines from where
//! the parent object is, not the bone (`lights.rs` reads the link alone).
//!
//! Destroying a parent destroys what is attached to it, children after
//! their parent, each with its own `destroyed` event: an attached object is
//! usually a part of its parent (a lamp on a cart, a wheel), and leaving it
//! floating where the parent was is rarely wanted. To keep one, detach it
//! first.
//!
//! Something a rule moves (a `set`, a tween, a parent) moves in the world's
//! step, after the walking body's own move: a walking player standing on it
//! is carried with it then ([`Game::carry_rider`]), as movers carry it.

use super::{Game, ObjectId, Thing};
use crate::control::Player;
use crate::math::{Mat4, Vec3};
use crate::scene::Object;

type M3 = [[f32; 3]; 3];

/// A child's place relative to its parent (or to one of its parent's bones).
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub parent: ObjectId,
    at: Vec3,
    turn: M3,
    scale: Vec3,
    /// The parent's bone it rides (`anim.rs`), whose pose of the step moves it.
    pub bone: Option<u16>,
}

/// What one attached object needs to be placed again. A child is placed
/// again when its parent or itself was moved since the last placing (a
/// parent placed this step counts: its children follow, down the links in
/// order), when its place changes with time, or when a frame moved its drawn
/// copy. Otherwise placing it would give the same numbers, so it is left
/// alone and a still world of many parts costs next to nothing.
#[derive(Clone, Copy, Debug)]
pub(super) struct LinkState {
    parent: u32,
    /// The parent's bone it rides, if any.
    bone: Option<u16>,
    /// Its place changes with time: the parent spins or slides (a mover, a
    /// physics body, a walker), it rides a bone, or it spins itself.
    moves: bool,
    /// A frame between steps moved its drawn copy.
    drawn_moved: bool,
}

/// A bone's place in its model (a node's global matrix) as a link from the object.
fn bone_link(parent: ObjectId, m: &Mat4) -> Link {
    let column = |c: usize| Vec3::new(m.m[0][c], m.m[1][c], m.m[2][c]);
    let scale = Vec3::new(column(0).length(), column(1).length(), column(2).length());
    let unit = |c: usize, s: f32| if s > 0.0 { column(c) * (1.0 / s) } else { column(c) };
    let (x, y, z) = (unit(0, scale.x), unit(1, scale.y), unit(2, scale.z));
    let turn = [[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]];
    Link { parent, at: column(3), turn, scale, bone: None }
}

impl Link {
    /// A point at the child's centre and a direction `aim` in the child's
    /// turn, in the parent's frame (the parent's model matrix and turn take
    /// them to the world): where an attached light rides (`lights.rs`).
    pub fn in_parent(&self, aim: Vec3) -> (Vec3, Vec3) {
        (self.at, apply(&self.turn, aim))
    }
}

/// The turn of Euler angles `r` (Z, then X, then Y, as `Object::model_matrix`).
fn turn(r: Vec3) -> M3 {
    let m = Mat4::rotation_y(r.y) * Mat4::rotation_x(r.x) * Mat4::rotation_z(r.z);
    [0, 1, 2].map(|i| [m.m[i][0], m.m[i][1], m.m[i][2]])
}

fn mul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn transposed(a: &M3) -> M3 {
    [0, 1, 2].map(|i| [a[0][i], a[1][i], a[2][i]])
}

fn apply(a: &M3, v: Vec3) -> Vec3 {
    let row = |r: [f32; 3]| r[0] * v.x + r[1] * v.y + r[2] * v.z;
    Vec3::new(row(a[0]), row(a[1]), row(a[2]))
}

/// The Euler angles of a turn (the inverse of [`turn`]).
fn angles(m: &M3) -> Vec3 {
    let x = (-m[1][2]).clamp(-1.0, 1.0).asin();
    if m[1][2].abs() < 0.999_999 {
        Vec3::new(x, m[0][2].atan2(m[2][2]), m[1][0].atan2(m[1][1]))
    } else {
        // Looking straight up or down: Y and Z turn about the same axis; put it all in Y.
        Vec3::new(x, (-m[2][0]).atan2(m[0][0]), 0.0)
    }
}

/// Where something is, how it is turned and its size, in the world.
#[derive(Clone, Copy)]
struct Pose {
    at: Vec3,
    turn: M3,
    scale: Vec3,
}

impl Pose {
    fn of_object(o: &Object, time: f32) -> Pose {
        Pose { at: o.position_at(time), turn: turn(o.rotation + o.spin * time), scale: o.scale }
    }

    fn of(t: &Thing, time: f32) -> Pose {
        match &t.object {
            Some(o) => Pose::of_object(o, time),
            None => Pose { at: t.at, turn: turn(Vec3::ZERO), scale: Vec3::ONE },
        }
    }

    /// `child`'s place relative to this pose.
    fn link(&self, parent: ObjectId, child: &Pose) -> Link {
        let back = transposed(&self.turn);
        // An axis scaled to nothing (a bone keyed to scale 0) can't be undone: that axis is kept as is.
        let undo = |s: f32| if s != 0.0 { 1.0 / s } else { 1.0 };
        let inverse = Vec3::new(undo(self.scale.x), undo(self.scale.y), undo(self.scale.z));
        let at = apply(&back, child.at - self.at) * inverse;
        let scale = child.scale * inverse;
        Link { parent, at, turn: mul(&back, &child.turn), scale, bone: None }
    }

    /// Where a child with `link` is.
    fn child(&self, link: &Link) -> Pose {
        Pose {
            at: self.at + apply(&self.turn, link.at * self.scale),
            turn: mul(&self.turn, &link.turn),
            scale: self.scale * link.scale,
        }
    }

    /// Puts `o` there at `time` (its own spin goes on from there).
    fn place(&self, o: &mut Object, time: f32) {
        o.position = self.at;
        o.rotation = angles(&self.turn) - o.spin * time;
        o.scale = self.scale;
    }
}

/// Where a child is in the world, from its parent's place there and its own
/// place in the parent's frame, as an attached child keeps it (scale passes
/// down along each axis): how a scene file's `parent` lines place objects.
/// A place is (where, turn in radians as `Object::rotation`, size).
pub fn child_place(parent: (Vec3, Vec3, Vec3), local: (Vec3, Vec3, Vec3)) -> (Vec3, Vec3, Vec3) {
    let frame = Pose { at: parent.0, turn: turn(parent.1), scale: parent.2 };
    let none = ObjectId { index: 0, generation: 0 };
    let link = Link { parent: none, at: local.0, turn: turn(local.1), scale: local.2, bone: None };
    let pose = frame.child(&link);
    (pose.at, angles(&pose.turn), pose.scale)
}

impl Game {
    /// Hangs each `(child, parent)` from its parent where both are now, as
    /// [`Game::attach`] does, ordering the links once at the end (a scene's
    /// `parent` lines, a spawned piece). Templates, physics bodies and
    /// walkers are left alone: a parent only placed them at the start.
    pub(super) fn link_all(&mut self, pairs: &[(ObjectId, ObjectId)]) {
        let time = self.rules.time;
        for &(child, parent) in pairs {
            let (Some(c), Some(p)) = (self.get(child), self.get(parent)) else { continue };
            let moves_itself = self.is_body(child.index) || c.walker > 0;
            if c.template || p.template || moves_itself || self.hangs_from(parent, child) {
                continue;
            }
            let Some(frame) = self.frame(parent, None, time) else { continue };
            let thing = self.get_mut(child).expect("checked above");
            if let Some(o) = thing.object.as_mut() {
                o.position = o.position_at(time);
                o.slide = None;
            }
            thing.link = Some(Box::new(frame.link(parent, &Pose::of(thing, time))));
            self.shift(child.index);
        }
        self.order_links();
        self.sync_lights();
    }

    /// Attaches `child` to `parent`, keeping where the child is.
    pub fn attach(&mut self, child: ObjectId, parent: ObjectId) -> Result<(), String> {
        self.attach_to(child, parent, None)
    }

    /// Attaches `child` to `parent`'s bone called `bone` (any case; `None`:
    /// to the object itself), keeping where the child is: from then on it
    /// rides the bone through every pose (`anim.rs`).
    pub fn attach_to(&mut self, child: ObjectId, parent: ObjectId, bone: Option<&str>) -> Result<(), String> {
        let bone = match bone {
            Some(name) => Some(self.bone_index(parent, name)? as u16),
            None => None,
        };
        self.attach_at(child, parent, bone)
    }

    /// Whether `id` is `above` or hangs from it, through any number of links.
    fn hangs_from(&self, id: ObjectId, above: ObjectId) -> bool {
        let mut up = Some(id);
        while let Some(id) = up {
            if id == above {
                return true;
            }
            up = self.get(id).and_then(|t| t.link.as_ref()).map(|l| l.parent);
        }
        false
    }

    /// Where `parent` (or its bone `bone`) is at `time`.
    fn frame(&self, parent: ObjectId, bone: Option<u16>, time: f32) -> Option<Pose> {
        let pose = Pose::of(self.get(parent)?, time);
        match bone {
            None => Some(pose),
            Some(b) => Some(pose.child(&bone_link(parent, &self.bone_matrix(parent, b as usize)?))),
        }
    }

    fn attach_at(&mut self, child: ObjectId, parent: ObjectId, bone: Option<u16>) -> Result<(), String> {
        let time = self.rules.time;
        let (Some(c), Some(p)) = (self.get(child), self.get(parent)) else {
            return Err("attach needs two live objects".into());
        };
        if c.template || p.template {
            return Err(format!("'{}' or '{}' is a template, which is not in the world", c.name, p.name));
        }
        if self.is_body(child.index) {
            return Err(format!(
                "'{}' is a physics body, which moves by itself, so it can't hang from anything",
                c.name
            ));
        }
        if self.hangs_from(parent, child) {
            return Err(format!("'{}' can't be attached to itself or to what hangs from it", c.name));
        }
        let parent_pose = self.frame(parent, bone, time).expect("a live parent, and its bone checked");
        let thing = self.get_mut(child).expect("checked above");
        if let Some(o) = thing.object.as_mut() {
            o.position = o.position_at(time);
            o.slide = None;
        }
        let link = Link { bone, ..parent_pose.link(parent, &Pose::of(thing, time)) };
        thing.link = Some(Box::new(link));
        self.shift(child.index); // a new link: placed at the next step, whatever it hung from before
        self.order_links();
        self.refresh(child.index);
        self.sync_lights(); // a light without a shape now rides its parent
        Ok(())
    }

    /// Detaches `child`, which stays where it is; nothing if it isn't attached.
    pub fn detach(&mut self, child: ObjectId) -> Result<(), String> {
        let thing = self.get_mut(child).ok_or("detach needs a live object")?;
        if thing.link.take().is_some() {
            self.order_links();
            self.sync_lights();
        }
        Ok(())
    }

    /// Works out again where an attached `child` is relative to its parent
    /// (after a rule moved, turned or sized the child itself).
    pub(super) fn relink(&mut self, child: ObjectId) {
        let time = self.rules.time;
        let Some((parent, bone)) = self.get(child).and_then(|t| t.link.as_ref()).map(|l| (l.parent, l.bone)) else {
            return;
        };
        let Some(p) = self.frame(parent, bone, time) else { return };
        let thing = self.get_mut(child).expect("linked above");
        let link = Link { bone, ..p.link(parent, &Pose::of(thing, time)) };
        thing.link = Some(Box::new(link));
        self.shift(child.index);
    }

    /// Every attached slot, parents before children (then by slot).
    pub(super) fn order_links(&mut self) {
        let mut linked: Vec<(usize, u32)> = Vec::new();
        for (id, t) in self.things() {
            if t.link.is_some() {
                let mut depth = 0;
                let mut up = t.link.as_ref().map(|l| l.parent);
                while let Some(p) = up.and_then(|p| self.get(p)) {
                    depth += 1;
                    up = p.link.as_ref().map(|l| l.parent);
                }
                linked.push((depth, id.index));
            }
        }
        linked.sort_unstable();
        // Each keeps what it knew if it hangs where it did (same parent, same
        // bone); one new here is placed by every frame and step until a step
        // has placed it once. A link made again in place is shifted where it
        // is made (attach, link_all), so it is placed at the next step either way.
        let before: std::collections::HashMap<u32, LinkState> =
            self.rules.linked.iter().copied().zip(self.rules.link_state.iter().copied()).collect();
        let mut state = Vec::with_capacity(linked.len());
        for &(_, slot) in &linked {
            let link = self.slots[slot as usize].thing.as_ref().and_then(|t| t.link.as_deref()).expect("linked");
            let (parent, bone) = (link.parent.index, link.bone);
            match before.get(&slot).filter(|s| s.parent == parent && s.bone == bone) {
                Some(&s) => state.push(s),
                None => state.push(LinkState { parent, bone, moves: true, drawn_moved: false }),
            }
        }
        self.rules.linked = linked.into_iter().map(|(_, slot)| slot).collect();
        self.rules.link_state = state;
    }

    /// Makes the next step and frame place every attached object, as all were
    /// placed before only what moved was: what the tests compare with.
    #[cfg(test)]
    pub(super) fn place_all_next(&mut self) {
        for s in &mut self.rules.link_state {
            s.moves = true;
        }
    }

    /// Marks `slot` as maybe moved: what hangs from it is placed again at the
    /// next step ([`LinkState`]).
    pub(super) fn shift(&mut self, slot: u32) {
        let r = &mut self.rules;
        let i = slot as usize;
        if r.shifted.len() <= i {
            r.shifted.resize(i + 1, false);
        }
        if !r.shifted[i] {
            r.shifted[i] = true;
            r.shifted_list.push(slot);
        }
    }

    /// Moves every attached object to where its parent has it now, parents
    /// first: those whose parent or self moved, or whose place changes with
    /// time ([`LinkState`]).
    pub(super) fn place_children(&mut self) {
        let time = self.rules.time;
        for i in 0..self.rules.linked.len() {
            let slot = self.rules.linked[i];
            let state = self.rules.link_state[i];
            let shifted = |s: u32| self.rules.shifted.get(s as usize).copied().unwrap_or(false);
            if !(state.moves || state.drawn_moved || shifted(state.parent) || shifted(slot)) {
                continue;
            }
            let Some(child) = self.slots[slot as usize].thing.as_ref() else { continue };
            let link = child.link.as_deref().expect("linked slots have a link").clone();
            let Some(parent) = self.frame(link.parent, link.bone, time) else { continue };
            let pose = parent.child(&link);
            let parent_moves = self.get(link.parent).and_then(|p| p.object.as_ref()).is_some_and(|o| o.moves());
            let thing = self.slots[slot as usize].thing.as_mut().expect("checked above");
            thing.at = pose.at;
            let mut spins = false;
            if let Some(o) = thing.object.as_mut() {
                pose.place(o, time);
                spins = o.spin != Vec3::ZERO; // its rotation is written for the time
            }
            let moves = parent_moves || link.bone.is_some() || spins;
            self.rules.link_state[i] = LinkState { moves, drawn_moved: false, ..state };
            self.moved(slot);
        }
        for slot in std::mem::take(&mut self.rules.shifted_list) {
            self.rules.shifted[slot as usize] = false;
        }
    }

    /// [`Game::place_children`] for the drawn scene only, at a frame's
    /// `time`: those whose place changes with time, and those whose own or
    /// parent's drawn copy this frame moved (a tween, a track, or placed here).
    pub(super) fn place_children_drawn(&mut self, time: f32) {
        let mut moving = vec![false; self.slots.len()];
        for t in &self.rules.tweens {
            moving[t.id.index as usize] = true;
        }
        for id in self.tracked_objects() {
            moving[id.index as usize] = true;
        }
        for i in 0..self.rules.linked.len() {
            let (slot, state) = (self.rules.linked[i], self.rules.link_state[i]);
            // A tweened or tracked child is put back on its parent too, as every frame did.
            if !(state.moves || moving[state.parent as usize] || moving[slot as usize]) {
                continue;
            }
            let Some(link) = self.slots[slot as usize].thing.as_ref().and_then(|t| t.link.as_deref()) else { continue };
            let drawn = |slot: u32| self.drawn.get(slot as usize).copied().filter(|&i| i != super::rules::NOT_DRAWN);
            let (Some(c), Some(p)) = (drawn(slot), drawn(link.parent.index)) else { continue };
            let mut frame = Pose::of_object(&self.scene.objects[p as usize], time);
            if let Some(m) = link.bone.and_then(|b| self.bone_matrix(link.parent, b as usize)) {
                frame = frame.child(&bone_link(link.parent, &m));
            }
            let pose = frame.child(link);
            pose.place(&mut self.scene.objects[c as usize], time);
            moving[slot as usize] = true;
            self.rules.link_state[i].drawn_moved = true;
        }
    }

    /// Where the object a walking player stands on is now, if rules or
    /// attachments could move it this step (see [`Game::carry_rider`]).
    pub(super) fn rider(&self, player: &Player) -> Option<(u32, Object)> {
        if !self.rules.listening && self.rules.tweens.is_empty() && self.rules.linked.is_empty() {
            return None;
        }
        let slot = player.walker.standing_on.filter(|_| player.mode == crate::control::Mode::Walk)?;
        Some((slot, self.slots.get(slot as usize)?.thing.as_ref()?.object.clone()?))
    }

    /// Carries a walking player standing on what `ride` was (from [`Game::rider`])
    /// as the step moved, turned it: the eyes keep their place on it.
    pub(super) fn carry_rider(&mut self, ride: Option<(u32, Object)>, player: &mut Player) {
        let Some((slot, was)) = ride else { return };
        if player.walker.standing_on != Some(slot) {
            return; // it went, or the player left it
        }
        let Some(now) = self.slots[slot as usize].thing.as_ref().and_then(|t| t.object.as_ref()) else { return };
        if (was.position, was.rotation, was.slide.as_ref().map(|s| s.to))
            == (now.position, now.rotation, now.slide.as_ref().map(|s| s.to))
        {
            return;
        }
        let time = self.rules.time;
        let (from, to) = (Pose::of_object(&was, time), Pose::of_object(now, time));
        let local = apply(&transposed(&from.turn), player.camera.position - from.at);
        player.camera.position = to.at + apply(&to.turn, local);
        let yaw = (now.rotation.y - was.rotation.y) + (now.spin.y - was.spin.y) * time;
        player.camera.yaw += yaw;
        // A timed turn under way rides along: the platform's turn is not the player's.
        if let Some(b) = self.turn_blend.as_mut() {
            b.carry(yaw);
        }
    }
}

#[test]
fn a_bone_scaled_to_nothing_on_one_axis_still_links_to_finite_numbers() {
    let mut m = Mat4::IDENTITY;
    (m.m[0][1], m.m[1][1], m.m[2][1]) = (0.0, 0.0, 0.0); // its y squashed flat (a hidden part)
    let parent = ObjectId { index: 0, generation: 0 };
    let frame = Pose { at: Vec3::ZERO, turn: turn(Vec3::ZERO), scale: Vec3::ONE }.child(&bone_link(parent, &m));
    let rod = Pose { at: Vec3::new(0.2, 0.5, 0.1), turn: turn(Vec3::ZERO), scale: Vec3::ONE };
    let link = frame.link(parent, &rod);
    assert!([link.at, link.scale].iter().all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite()), "{link:?}");
}
