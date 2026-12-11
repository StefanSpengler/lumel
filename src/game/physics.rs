//! The game's side of physics bodies (`crate::physics` does the maths): it
//! makes a body of every object with a `body` line (and of every copy a
//! spawner makes of one), steps them after the world's removals and copies,
//! and writes each moved body's pose back into its object as a one-step
//! slide that also turns (`Slide::turn`), from where the step began to where
//! it ended, over that step's animation times. So a frame between two steps
//! draws an in-between pose, the same way spinners and movers do, and both
//! renderers draw it from the same numbers. A world without bodies has no
//! physics at all (`Game::physics` is `None`).
//!
//! Bodies are solid to the walking player as their shape now (outside the
//! still solids' tree, `Solids::set_bodies`). A body carries what stands on
//! it by its last step's move (`Ground::carry`); the player pushes bodies
//! with the velocity it wanted, capped by the scene's `push`. Every pair
//! (body and body, body and solid, the player and a body) collides only
//! if their layers and masks meet (`layers.rs`).

use super::{Game, ObjectId, Thing};
use crate::collision::{carry, Carry, CollideAs, Shape};
use crate::control::command::{ObjectValue, Value};
use crate::control::{Mode, Player, STEP};
use crate::math::{Aabb, Vec3};
use crate::physics::{Desc, Form, Part, Pusher, Quat, State, Statics, World, DEFAULT_BOUNCE, DEFAULT_FRICTION};
use crate::scene::{Object, Slide};
use crate::scene_file::Property;

/// The world's bodies and what the game keeps about them.
pub(super) struct Bodies {
    world: World,
    /// The animation time of the last physics step (frames blend from it).
    last: Option<f32>,
    /// Slots of the bodies the last step moved, ascending.
    moved: Vec<u32>,
    /// Solid slots that move by themselves (spin or slide), ascending.
    movers: Vec<u32>,
}

/// [`Game::carry_on`] from the parts it reads (so a walker's step can ask it on any thread).
pub(super) fn carry_in(
    slots: &[super::Slot],
    physics: Option<&Bodies>,
    slot: u32,
    point: Vec3,
    from: f32,
    to: f32,
) -> Carry {
    let Some(object) = slots.get(slot as usize).and_then(|s| s.thing.as_ref()?.object.as_ref()) else {
        return Carry::default();
    };
    match physics {
        Some(b) if b.world.is_body(slot) => match (&object.slide, b.moved.binary_search(&slot)) {
            (Some(s), Ok(_)) => {
                let since = s.since.unwrap_or(0.0);
                carry(object, point, since, since + s.seconds)
            }
            _ => Carry::default(),
        },
        _ => carry(object, point, from, to),
    }
}

/// Two objects that started touching in the last step (see [`Game::hits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The lower ID first; the normal points from `a` to `b`.
    pub a: ObjectId,
    pub b: ObjectId,
    pub point: Vec3,
    pub normal: Vec3,
    /// Newton seconds over the step.
    pub impulse: f32,
}

/// `part` with one more physics line, or `None` if `line` is not one.
pub(super) fn with_line(part: Option<Part>, line: &Property) -> Option<Part> {
    let mut p = part.unwrap_or_default();
    match line {
        Property::Body => p.body = true,
        Property::Mass(m) => p.mass = Some(*m),
        Property::Bounce(b) => p.bounce = *b,
        Property::Friction(f) => p.friction = *f,
        Property::Collide { prop: ObjectValue::MaxSpeed, value } => p.max_speed = super::prop_table::first(value),
        Property::Collide { prop: ObjectValue::PushOutSpeed, value } => {
            p.push_out_speed = super::prop_table::first(value)
        }
        _ => return None,
    }
    Some(p)
}

impl Thing {
    /// Whether it is a physics body (`body` line).
    pub fn is_body(&self) -> bool {
        self.physics.is_some_and(|p| p.body)
    }

    /// What its body is made of, from its object as placed now.
    fn body_desc(&self) -> Option<Desc> {
        let (Some(part), Some(local), Some(object)) = (self.physics.filter(|p| p.body), self.local_box, &self.object)
        else {
            return None;
        };
        let s = object.scale;
        let turn = Quat::from_euler(object.rotation);
        let form = match self.solid {
            Some(CollideAs::Sphere) => Form::Ball(local.max.y.max(-local.min.y) * s.x.abs()),
            _ => Form::Box(local.size() * 0.5 * Vec3::new(s.x.abs(), s.y.abs(), s.z.abs())),
        };
        let center = object.position + turn.rotate(self.body_offset());
        Some(Desc { form, center, turn, velocity: Vec3::ZERO, spin: object.spin, part, filter: self.filter() })
    }

    /// From its object's position to its body's centre, before turning.
    fn body_offset(&self) -> Vec3 {
        match (self.solid, self.local_box, &self.object) {
            (Some(CollideAs::Sphere), ..) | (_, None, _) | (_, _, None) => Vec3::ZERO,
            (_, Some(local), Some(object)) => local.center() * object.scale,
        }
    }
}

/// Puts `object` on the move from pose `from` to `to` (centres of mass and
/// turns) over `seconds` from animation time `since`; `offset` is from its
/// position to its centre. Keeps the slide's box when it has one.
fn place(object: &mut Object, offset: Vec3, from: (Vec3, Quat), to: (Vec3, Quat), since: f32, seconds: f32) {
    object.position = from.0 - from.1.rotate(offset);
    (object.rotation, object.spin) = (Vec3::ZERO, Vec3::ZERO);
    let slide = Slide {
        to: to.0 - to.1.rotate(offset),
        seconds,
        repeat: false,
        done: 0.0,
        since: Some(since),
        turn: Some([from.1.to_array(), to.1.to_array()]),
    };
    match &mut object.slide {
        Some(s) => **s = slide,
        None => object.slide = Some(Box::new(slide)),
    }
}

impl Game {
    /// Makes the world's bodies, if any object (or template) is one.
    pub(super) fn start_physics(&mut self) {
        if !self.slots.iter().any(|s| s.thing.as_ref().is_some_and(Thing::is_body)) {
            return;
        }
        let mut bodies = Bodies { world: World::new(), last: None, moved: Vec::new(), movers: Vec::new() };
        for (slot, s) in self.slots.iter_mut().enumerate() {
            match s.thing.as_mut() {
                Some(t) if !t.template => add(&mut bodies, slot as u32, t),
                _ => {}
            }
        }
        self.physics = Some(Box::new(bodies));
        self.update_body_boxes(false);
    }

    /// Sets what pulls the bodies and how hard the walking player pushes them.
    pub(super) fn set_physics(&mut self, gravity: Vec3, push: f32) {
        if let Some(b) = &mut self.physics {
            (b.world.gravity, b.world.push) = (gravity, push);
        }
    }

    /// A new object in `slot` (a spawned copy): a body joins the world; a
    /// new solid wakes the bodies sleeping where it appeared.
    pub(super) fn physics_spawned(&mut self, slot: u32, reach: Option<Aabb>) {
        let Some(bodies) = self.physics.as_mut() else { return };
        let thing = self.slots[slot as usize].thing.as_mut().expect("just spawned");
        add(bodies, slot, thing);
        if let Some(reach) = reach {
            bodies.world.wake_where(&reach);
        }
        self.update_body_boxes(false);
    }

    /// Whether the object in `slot` is a physics body.
    pub(super) fn is_body(&self, slot: u32) -> bool {
        self.physics.as_ref().is_some_and(|b| b.world.is_body(slot))
    }

    /// A command put the body in `slot` at `at`, turned it to `turn`
    /// (radians) or sized it: the body jumps there with its object's size,
    /// standing still and awake (what it touched wakes too). Nothing if
    /// `slot` is not a body.
    pub(super) fn teleport(&mut self, slot: u32, at: Option<Vec3>, turn: Option<Vec3>) {
        let Some(bodies) = self.physics.as_mut() else { return };
        let Some(st) = bodies.world.state(slot) else { return };
        let thing = self.slots[slot as usize].thing.as_mut().expect("bodies are live objects");
        let offset = thing.body_offset();
        let Some(mut d) = thing.body_desc() else { return };
        d.turn = turn.map_or(st.turn, Quat::from_euler);
        d.center = at.unwrap_or(st.center - st.turn.rotate(offset)) + d.turn.rotate(offset);
        (d.velocity, d.spin) = (Vec3::ZERO, Vec3::ZERO);
        bodies.world.add(slot, &d);
        let object = thing.object.as_mut().expect("a body has an object");
        place(object, offset, (d.center, d.turn), (d.center, d.turn), 0.0, 1.0);
        self.update_body_boxes(false);
    }

    /// A command set a physics property of the object in `slot` (its `Thing`
    /// already holds bounce and friction): the body takes it, awake.
    pub(super) fn set_body(&mut self, slot: u32, prop: crate::control::command::ObjectValue, value: &Value) {
        use crate::control::command::ObjectValue as P;
        let thing = self.slots[slot as usize].thing.as_mut().expect("a live object");
        if prop == P::Mass {
            thing.physics.get_or_insert_with(Default::default).mass = Some(super::prop_table::first(value));
        }
        let part = thing.physics.unwrap_or_default();
        let Some(bodies) = self.physics.as_mut() else { return };
        match prop {
            P::Velocity => bodies.world.set_velocity(slot, super::prop_table::vec3(value)),
            _ => bodies.world.set_part(slot, part),
        }
    }

    /// The body in `slot` now, if it is one.
    pub(super) fn body_state(&self, slot: u32) -> Option<State> {
        self.physics.as_ref()?.world.state(slot)
    }

    /// Gives the body `id` an impulse (newton seconds), waking it.
    pub fn impulse(&mut self, id: ObjectId, impulse: Vec3) -> Result<(), String> {
        let t = self.get(id).ok_or("that object is gone")?;
        if !self.is_body(id.index) {
            return Err(format!("'{}' is not a physics body (give it a body line), so it can't be pushed", t.name));
        }
        if !(impulse.x.is_finite() && impulse.y.is_finite() && impulse.z.is_finite()) {
            return Err("an impulse needs finite numbers".into());
        }
        self.physics.as_mut().expect("a body").world.impulse(id.index, impulse);
        Ok(())
    }

    /// The object in `slot` (with its solid's box `area` now) changed its
    /// layers or mask: its body takes them, and bodies around it wake (a
    /// sleeping body keeps its contacts until it wakes).
    pub(super) fn physics_filter(&mut self, slot: u32, filter: crate::collision::Filter, area: Option<Aabb>) {
        let Some(b) = self.physics.as_mut() else { return };
        b.world.set_filter(slot, filter);
        if let Some(a) = area {
            b.world.wake_where(&Aabb::new(a.min - Vec3::splat(0.05), a.max + Vec3::splat(0.05)));
        }
    }

    /// The object in `slot` is gone (what it touched wakes up).
    pub(super) fn physics_removed_batch(&mut self, slots: &[u32]) {
        if let [slot] = slots {
            return self.physics_removed(*slot);
        }
        let Some(b) = self.physics.as_mut() else { return };
        let gone: std::collections::HashSet<_> = slots.iter().copied().collect();
        b.movers.retain(|s| !gone.contains(s));
        b.moved.retain(|s| !gone.contains(s));
        if b.world.forget_many(&gone) {
            self.update_body_boxes(false);
        }
    }

    pub(super) fn physics_removed(&mut self, slot: u32) {
        let Some(b) = self.physics.as_mut() else { return };
        let body = b.world.is_body(slot);
        b.world.forget(slot);
        b.movers.retain(|&s| s != slot);
        b.moved.retain(|&s| s != slot);
        if body {
            self.update_body_boxes(false);
        }
    }

    /// The bodies' step at animation time `time`, the walking `player` pushing.
    pub(super) fn step_physics(&mut self, player: &Player, time: f32) {
        let Some(mut bodies) = self.physics.take() else { return };
        let since = bodies.last.unwrap_or(time - STEP);
        let pusher = (player.mode == Mode::Walk).then(|| {
            let velocity = Vec3::new(self.wanted.x, player.walker.motion.velocity.y, self.wanted.z);
            Pusher { capsule: player.body(), velocity, filter: super::layers::PLAYER }
        });
        let around = Around { game: self, time, since, movers: &bodies.movers };
        bodies.world.step(STEP, &around, pusher);
        bodies.moved.clear();
        let seconds = (time - since).max(f32::MIN_POSITIVE);
        for st in bodies.world.moved() {
            bodies.moved.push(st.slot);
            self.shift(st.slot);
            let slot = st.slot as usize;
            let thing = self.slots[slot].thing.as_mut().expect("bodies are live objects");
            let offset = thing.body_offset();
            let Some(object) = thing.object.as_mut() else { continue };
            place(object, offset, st.before, (st.center, st.turn), since, seconds);
            match self.drawn.get(slot).filter(|_| !self.dirty) {
                Some(&i) if i != u32::MAX => {
                    let drawn = &mut self.scene.objects[i as usize];
                    place(drawn, offset, st.before, (st.center, st.turn), since, seconds);
                }
                _ => {}
            }
        }
        bodies.last = Some(time);
        let moved = !bodies.moved.is_empty();
        self.physics = Some(bodies);
        if moved {
            self.update_body_boxes(true);
        }
    }

    /// Tells the walking body's broadphase where the solid bodies are now.
    fn update_body_boxes(&mut self, step: bool) {
        let Some(b) = &self.physics else { return };
        let mut list = self.solids.take_bodies();
        for st in b.world.states() {
            let thing = self.slots[st.slot as usize].thing.as_ref().expect("bodies are live objects");
            if let Some(shape) = thing.shape(f32::INFINITY) {
                list.push((st.slot, shape.bounds()));
            }
        }
        self.solids.set_bodies(list);
        if let Some(index) = self.queries.as_mut() {
            if step && b.moved.len() <= 128 {
                for &slot in &b.moved {
                    index.changed(slot, true);
                }
            } else {
                index.bodies_moved();
            }
        }
    }

    /// How the object in `slot` carries `point` from `from` to `to`: a body
    /// by its last step's move (nothing if it didn't move), anything else by its spin and slide.
    pub(super) fn carry_on(&self, slot: u32, point: Vec3, from: f32, to: f32) -> Carry {
        carry_in(&self.slots, self.physics.as_deref(), slot, point, from, to)
    }

    /// The contacts that started pushing in the last step, sorted by (lower
    /// ID, higher ID), each with where, its normal (from the lower to the
    /// higher) and its impulse. Empty in a world without bodies.
    pub fn hits(&self) -> Vec<Hit> {
        let Some(b) = &self.physics else { return Vec::new() };
        let id = |slot: u32| ObjectId { index: slot, generation: self.slots[slot as usize].generation };
        b.world
            .hits()
            .iter()
            .map(|h| Hit { a: id(h.a), b: id(h.b), point: h.point, normal: h.normal, impulse: h.impulse })
            .collect()
    }

    /// Sends `hit` for each of [`Game::hits`], to both objects (the lower ID
    /// first), in the hits' order.
    pub(super) fn emit_hits(&mut self) {
        for h in self.hits() {
            self.emit(super::EventKind::Hit(h.impulse), Some(h.a), Some(h.b));
            self.emit(super::EventKind::Hit(h.impulse), Some(h.b), Some(h.a));
        }
    }

    /// Every body now, by slot: its object's ID and name, where its object
    /// is (its `at`), and its state.
    pub fn bodies(&self) -> Vec<(ObjectId, &str, Vec3, State)> {
        let Some(b) = &self.physics else { return Vec::new() };
        b.world
            .states()
            .map(|st| {
                let slot = &self.slots[st.slot as usize];
                let thing = slot.thing.as_ref().expect("bodies are live objects");
                let at = st.center - st.turn.rotate(thing.body_offset());
                (ObjectId { index: st.slot, generation: slot.generation }, thing.name.as_str(), at, st)
            })
            .collect()
    }

    /// A hash of every body's exact state (0 without bodies): equal for two equal runs.
    pub fn physics_hash(&self) -> u64 {
        self.physics.as_ref().map_or(0, |b| b.world.state_hash())
    }
}

/// Adds `t` in `slot` to `bodies`: a body, or a solid that moves by itself.
fn add(bodies: &mut Bodies, slot: u32, t: &mut Thing) {
    if let Some(d) = t.body_desc() {
        bodies.world.add(slot, &d);
        let offset = t.body_offset();
        let object = t.object.as_mut().expect("a body has an object");
        place(object, offset, (d.center, d.turn), (d.center, d.turn), 0.0, 1.0);
    } else if t.solid.is_some() && t.object.as_ref().is_some_and(Object::moves) {
        if let Err(at) = bodies.movers.binary_search(&slot) {
            bodies.movers.insert(at, slot);
        }
    }
}

/// The still and moving solids as the bodies see them, at this step's time.
pub(super) struct Around<'a> {
    pub(super) game: &'a Game,
    pub(super) time: f32,
    pub(super) since: f32,
    pub(super) movers: &'a [u32],
}

impl Around<'_> {
    fn thing(&self, slot: u32) -> Option<&Thing> {
        self.game.slots.get(slot as usize)?.thing.as_ref()
    }
}

impl Statics for Around<'_> {
    fn near(&self, area: &Aabb, out: &mut Vec<u32>) {
        self.game.solids.slots_near(area, false, out);
    }

    fn shape(&self, slot: u32) -> Option<Shape> {
        // A removed solid's slot stays in the tree; a body that took it
        // since is not a solid to the bodies (nor to itself).
        self.thing(slot).filter(|t| !t.is_body())?.shape(self.time)
    }

    fn filter(&self, slot: u32) -> crate::collision::Filter {
        self.thing(slot).map_or(crate::collision::Filter::DEFAULT, Thing::filter)
    }

    fn surface(&self, slot: u32) -> (f32, f32) {
        let part = self.thing(slot).and_then(|t| t.physics);
        part.map_or((DEFAULT_FRICTION, DEFAULT_BOUNCE), |p| (p.friction, p.bounce))
    }

    fn velocity(&self, slot: u32, point: Vec3) -> Vec3 {
        match self.thing(slot).and_then(|t| t.object.as_ref()) {
            // Where the point was a step ago, carried back.
            Some(o) if o.moves() => {
                let seconds = (self.time - self.since).max(f32::MIN_POSITIVE);
                carry(o, point, self.time, self.since).moved * (-1.0 / seconds)
            }
            _ => Vec3::ZERO,
        }
    }

    fn moving(&self, out: &mut Vec<Aabb>) {
        for &slot in self.movers {
            let Some(o) = self.thing(slot).and_then(|t| t.object.as_ref()) else { continue };
            if o.spin != Vec3::ZERO || o.position_at(self.since) != o.position_at(self.time) {
                out.extend(self.shape(slot).map(|s| s.bounds()));
            }
        }
    }
}
