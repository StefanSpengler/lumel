//! The cameras of a level with `camera` lines: which one is live, where it
//! is after each step, and the switches between them. Runs once per step
//! after the world's step ([`super::advance`]), from step state only (the
//! player, the world, the step before), so a replay of the same inputs
//! gives the same views; frames between two steps blend [`Cameras::before`]
//! and [`Cameras::now`].
//!
//! Each step: a switch asked for (a trigger, a UI action, a script's
//! `use-camera`) makes that camera live, blending from where the view is
//! now over the level's blend time (0 cuts) and applying its pitch and
//! look limits to the player. Then the live camera places itself
//! ([`super::view::Pose`]): its pivot follows the target (critically damped
//! by `smooth`), and a sphere of radius `collide` is swept from the pivot
//! to where it wants to be against the solid objects that are not
//! `see-through` (the walking body's exact sweeps). A wall closer than the
//! camera pulls it in at once and holds it there `hold` seconds; then it
//! moves back out over `ease-out` seconds. Being sent back to the start
//! cuts.

use super::view::{ease, Follow, Pose};
use super::{Game, ObjectId};
use crate::collision::{sweep, Capsule, Ground, EYE_HEIGHT};
use crate::control::{Player, MAX_PITCH, STEP, STEPS_PER_SECOND};
use crate::level::{CameraMode, CameraSetup, Look, Rig};
use crate::math::Vec3;

/// The cameras and the view they give. See the module doc.
#[derive(Clone, Debug)]
pub struct Cameras {
    setup: CameraSetup,
    states: Vec<RigState>,
    live: usize,
    blend: Option<Blending>,
    /// A switch asked for since the last step.
    asked: Option<usize>,
    /// The view after the step before the last one.
    pub before: Pose,
    /// The view after the last step.
    pub now: Pose,
    begun: bool,
}

/// A switch in progress: from where the view was when it began.
#[derive(Clone, Copy, Debug)]
struct Blending {
    from: Pose,
    steps: u32,
    done: u32,
}

/// What one camera keeps from step to step.
#[derive(Clone, Copy, Debug)]
struct RigState {
    /// Its pivot (or look point), following the target.
    follow: Follow,
    /// How far out from the pivot it is now (a wall may have pulled it in).
    reach: f32,
    /// Steps left to hold a pull-in.
    hold: u32,
    /// Starts afresh at the next step (it just went live, or the player was sent back).
    fresh: bool,
    /// The object it follows or looks at, found once.
    object: Option<ObjectId>,
}

/// The live camera, for `inspect` and play's `expect` lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub name: String,
    pub mode: CameraMode,
    pub position: Vec3,
    /// The point it turns around or looks at.
    pub target: Vec3,
    /// Vertical, radians.
    pub fov: f32,
    /// How far from the target it wants to be, and is.
    pub wanted: f32,
    pub distance: f32,
    /// How far a switch has blended, 0 to 1 (1: no switch going on).
    pub blend: f32,
    /// Nothing solid and not see-through is between the camera and the target.
    pub target_visible: bool,
    /// The player's body is hidden (the camera is within `fade-near` of it).
    pub body_hidden: bool,
}

/// The ball swept for a blend towards a camera that doesn't collide itself
/// (a fixed one): the orbit's default, which covers the near plane.
const BLEND_COLLIDE: f32 = 0.2;

fn steps(seconds: f32) -> u32 {
    (seconds * STEPS_PER_SECOND as f32).round() as u32
}

impl Cameras {
    pub fn new(setup: CameraSetup) -> Cameras {
        let fresh = RigState { follow: Follow::new(Vec3::ZERO), reach: 0.0, hold: 0, fresh: true, object: None };
        let pose = Pose { pivot: Vec3::ZERO, yaw: 0.0, pitch: 0.0, distance: 0.0, shoulder: 0.0, fov: 1.0 };
        Cameras {
            states: vec![fresh; setup.rigs.len()],
            setup,
            live: 0,
            blend: None,
            asked: None,
            before: pose,
            now: pose,
            begun: false,
        }
    }

    /// Makes the camera called `name` live at the next step; false if there is none.
    pub fn ask(&mut self, name: &str) -> bool {
        self.asked = self.setup.find(name);
        self.asked.is_some()
    }

    pub fn live(&self) -> &Rig {
        &self.setup.rigs[self.live]
    }

    pub fn setup(&self) -> &CameraSetup {
        &self.setup
    }

    /// Whether the mouse turns the view right now (the live camera follows
    /// turns and no switch is blending): frames may then show turns not yet stepped.
    pub fn turns_with_mouse(&self) -> bool {
        self.live().mode.follows_turns() && self.blend.is_none()
    }

    /// The first view: the camera asked for, else the highest priority (the
    /// first in the file of equals), placed without smoothing or blending.
    pub(super) fn begin(&mut self, game: &Game, player: &mut Player) {
        let best = (0..self.setup.rigs.len()).fold(0, |best, i| {
            if self.setup.rigs[i].priority > self.setup.rigs[best].priority {
                i
            } else {
                best
            }
        });
        self.live = self.asked.take().unwrap_or(best);
        self.go_live(player);
        self.now = self.place(game, player);
        self.before = self.now;
        self.begun = true;
    }

    /// Whether the first view is placed ([`Cameras::before`] and [`Cameras::now`] hold views).
    pub fn begun(&self) -> bool {
        self.begun
    }

    /// One step, after the world's. `sent_back`: the player went back to the start (a cut).
    pub(super) fn step(&mut self, game: &Game, player: &mut Player, sent_back: bool) {
        self.before = self.now;
        let mut cut = sent_back;
        if sent_back {
            self.blend = None;
            self.states.iter_mut().for_each(|s| s.fresh = true);
        }
        if let Some(next) = self.asked.take().filter(|&n| n != self.live) {
            let seconds = self.setup.blend_seconds(&self.live().name, &self.setup.rigs[next].name);
            let steps = steps(seconds);
            // Sent back in the same step: no swing from where the player was.
            self.blend = (steps > 0 && !sent_back).then_some(Blending { from: self.now, steps, done: 0 });
            cut |= steps == 0;
            self.live = next;
            self.go_live(player);
        } else if sent_back {
            // Back at the start, as it began: its start pitch again.
            self.go_live(player);
        }
        let to = self.place(game, player);
        self.now = match &mut self.blend {
            Some(b) if b.done + 1 >= b.steps => {
                self.blend = None;
                to
            }
            Some(b) => {
                b.done += 1;
                let pose = Pose::blend(&b.from, &to, ease(b.done as f32 / b.steps as f32));
                // Both ends see their pivots; the swing between may pass behind
                // a wall (into a room): keep it on the pivot's side.
                let (rig, own) = (&self.setup.rigs[self.live], self.states[self.live].object.map(|id| id.index));
                let radius = if rig.collide > 0.0 { rig.collide } else { BLEND_COLLIDE };
                pose.pulled(clear(game, pose.pivot, pose.offset(), radius, player.time(), own))
            }
            None => to,
        };
        if cut {
            self.before = self.now;
        }
    }

    /// The live camera starts afresh. One the player's pitch turns (first
    /// person, orbit) sets its limits and its start pitch; the others leave
    /// the pitch alone (a top-down camera keeps its own) with the widest limits.
    fn go_live(&mut self, player: &mut Player) {
        self.states[self.live].fresh = true;
        let rig = &self.setup.rigs[self.live];
        if !matches!(rig.mode, CameraMode::FirstPerson | CameraMode::Orbit) {
            player.pitch_limits = [-MAX_PITCH, MAX_PITCH];
            return;
        }
        player.pitch_limits = rig.pitch_limits;
        let pitch = rig.pitch.unwrap_or(player.camera.pitch);
        player.camera.pitch = pitch.clamp(rig.pitch_limits[0], rig.pitch_limits[1]);
    }

    /// Where the live camera puts itself this step (and its state moves on).
    fn place(&mut self, game: &Game, player: &Player) -> Pose {
        let (rig, st) = (&self.setup.rigs[self.live], &mut self.states[self.live]);
        let time = player.time();
        let eyes = player.camera;
        let follow = |goal: Vec3, st: &mut RigState| {
            if st.fresh {
                st.follow = Follow::new(goal);
            } else {
                st.follow.toward(goal, rig.smooth, STEP);
            }
            st.follow.at
        };
        let wanted = match rig.mode {
            CameraMode::FirstPerson => {
                let (pivot, yaw, pitch) = (eyes.position, eyes.yaw, eyes.pitch);
                Pose { pivot, yaw, pitch, distance: 0.0, shoulder: 0.0, fov: rig.fov }
            }
            CameraMode::Orbit | CameraMode::TopDown => {
                let feet = match &rig.target {
                    None => eyes.position - Vec3::new(0.0, EYE_HEIGHT, 0.0),
                    Some(name) => box_of(game, name, &mut st.object, time).map_or(eyes.position, |b| {
                        Vec3::new((b.min.x + b.max.x) * 0.5, b.min.y, (b.min.z + b.max.z) * 0.5)
                    }),
                };
                let pivot = follow(feet + Vec3::new(0.0, rig.height, 0.0), st);
                let pitch = if rig.mode == CameraMode::TopDown { rig.pitch_limits[0] } else { eyes.pitch };
                let (distance, shoulder) = (rig.distance, rig.shoulder);
                Pose { pivot, yaw: eyes.yaw, pitch, distance, shoulder, fov: rig.fov }
            }
            CameraMode::Fixed => {
                let look = match &rig.look {
                    Look::Point(p) => *p,
                    Look::Object(name) => box_of(game, name, &mut st.object, time).map_or(rig.at, |b| b.center()),
                };
                Pose::looking(rig.at, follow(look, st), rig.fov)
            }
        };
        let pose = pull_in(st, rig, wanted, game, time);
        st.fresh = false;
        pose
    }

    /// The live camera now, for `inspect` and `expect` lines.
    pub fn report(&self, game: &Game, player: &Player) -> Report {
        let rig = self.live();
        let camera = self.now.camera();
        let wanted = Pose { distance: rig.distance, shoulder: rig.shoulder, ..self.now }.offset().length();
        let to_target = self.now.pivot - camera.position;
        // The target's own box doesn't hide it.
        let own = self.states[self.live].object.map(|id| id.index);
        let visible =
            to_target.length() < 1e-4 || clear(game, camera.position, to_target, 0.0, player.time(), own) >= 1.0;
        Report {
            name: rig.name.clone(),
            mode: rig.mode,
            position: camera.position,
            target: self.now.pivot,
            fov: self.now.fov,
            wanted: if rig.mode == CameraMode::Fixed { self.now.distance } else { wanted },
            distance: self.now.offset().length(),
            blend: self.blend.map_or(1.0, |b| b.done as f32 / b.steps as f32),
            target_visible: visible,
            body_hidden: self.hides_body(player),
        }
    }

    /// Whether the view is within the live camera's `fade-near` of the player's body.
    pub(super) fn hides_body(&self, player: &Player) -> bool {
        let body = Capsule::body(player.camera.position);
        let p = self.now.camera().position;
        let along = body.b - body.a;
        let t = ((p - body.a).dot(along) / along.dot(along)).clamp(0.0, 1.0);
        (p - (body.a + along * t)).length() - body.radius < self.live().fade_near
    }
}

/// The box of the object called `name` at `time`, found once and kept in `id`.
fn box_of(game: &Game, name: &str, id: &mut Option<ObjectId>, time: f32) -> Option<crate::math::Aabb> {
    if !matches!(*id, Some(alive) if game.get(alive).is_some()) {
        *id = game.find(name);
    }
    let thing = game.get((*id)?)?;
    Some(thing.local_box?.transformed(&thing.object.as_ref()?.model_matrix(time)))
}

/// Pulls `wanted` in for walls (see the module doc), keeping the state in `st`.
fn pull_in(st: &mut RigState, rig: &Rig, wanted: Pose, game: &Game, time: f32) -> Pose {
    let offset = wanted.offset();
    let len = offset.length();
    if rig.collide <= 0.0 || len <= 0.0 {
        st.reach = len;
        return wanted;
    }
    // The object it follows never pulls it in (the pivot may be inside it).
    let own = st.object.map(|id| id.index);
    let free = len * clear(game, wanted.pivot, offset, rig.collide, time, own);
    if st.fresh || free < st.reach {
        (st.reach, st.hold) = (free, steps(rig.hold));
    } else if st.hold > 0 {
        st.hold -= 1;
    } else if rig.ease_out > 0.0 {
        st.reach = (st.reach + len * STEP / rig.ease_out).min(free);
    } else {
        st.reach = free;
    }
    wanted.pulled((st.reach / len).min(1.0))
}

/// How far (0 to 1) a ball of `radius` gets moving from `from` by `motion`
/// before it touches a solid object that is not see-through (not `skip`, a slot).
fn clear(game: &Game, from: Vec3, motion: Vec3, radius: f32, time: f32, skip: Option<u32>) -> f32 {
    if motion == Vec3::ZERO {
        return 1.0;
    }
    let ball = Capsule { a: from, b: from, radius };
    let shape = |slot: u32| {
        let thing = game.slots.get(slot as usize)?.thing.as_ref()?;
        (!thing.see_through && Some(slot) != skip).then(|| game.shape(slot, time)).flatten()
    };
    let near = game.solids().near(&ball.swept_bounds(motion), &shape);
    near.iter().filter_map(|(_, s)| sweep(&ball, motion, s)).fold(1.0, |first, hit| first.min(hit.time))
}
