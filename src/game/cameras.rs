//! The cameras of a scene with `camera` lines: which one is live, where it
//! is after each step, and the switches between them. Runs once per step
//! after the world's step ([`super::advance`]), from step state only (the
//! player, the world, the step before), so a replay of the same inputs
//! gives the same views; frames between two steps blend [`Cameras::before`]
//! and [`Cameras::now`].
//!
//! Each step: a switch asked for (a trigger, a UI action, a script's
//! `use-camera`) makes that camera live, blending from where the view is
//! now over the scene's blend time (0 cuts) and applying its pitch and
//! look limits to the player. Then the live camera places itself
//! ([`super::view::Pose`]): its pivot follows the target (critically damped
//! by `smooth`), and a sphere of radius `collide` is swept from the pivot
//! to where it wants to be against the solid objects in its `collides-with`
//! layers (the walking body's exact sweeps). A wall closer than the
//! camera pulls it in at once and holds it there `hold` seconds; then it
//! moves back out over `ease-out` seconds. Being sent back to the start
//! cuts.
//!
//! # How cameras work
//!
//! A scene without `camera` lines is seen from the player's eyes, exactly as
//! before (no cameras, no body; `tests/fly.rs` and the walk pins hold). With
//! them (`scenes/camera.scene`; the lines: `lumel help scene`), the player
//! still moves as always and `Player::camera` stays the eyes (walking,
//! touches, the motion check and traces use it); the view is the live
//! camera's (`Game::view`), placed here after every step (also while paused)
//! from step state only.
//!
//! - **Which one**: the highest priority (ties: first in the file) at the
//!   start; a switch (`trigger camera NAME`, the UI action `camera NAME`, a
//!   script's `use-camera NAME`, `Game::use_camera`) makes another live at
//!   the next camera step. A blend goes from the view as it was, over
//!   `blend FROM TO SECONDS` (the most specific rule; default 0.5 s), eased,
//!   in orbit space (`view.rs`: pivot, yaw, pitch, distance, shoulder, fov);
//!   0 cuts. While blending, the swing is swept from its pivot and kept on
//!   the pivot's side of walls (into a room through its door, not through
//!   the wall).
//! - **Modes**: first-person (the eyes), orbit (behind the target's feet +
//!   `height`, turned by the player's yaw and pitch), top-down (an orbit at
//!   its own fixed pitch), fixed (`at`, looking at a point or an object's
//!   centre). First-person and orbit set the player's look limits
//!   (`Player::pitch_limits`; the default, ±1.5, changes nothing) and an
//!   optional start pitch on going live.
//! - **Walls**: a ball of `collide` radius swept from the pivot to the wanted
//!   spot (`collision::sweep` against `Solids`, skipping objects in no layer
//!   of its `collides-with` and the target itself): in at once, held `hold` s, out at full
//!   length per `ease-out` s.
//! - **Following**: `smooth` is a critically damped follow of the pivot, a
//!   half-life per axis of the view (right, up, back); `smooth-lead` aims it
//!   ahead by the goal's speed (Holden's goal velocity), `lag-max` caps the
//!   trail, `smooth-turn` makes yaw and pitch trail where they should face
//!   (`view::Follow`; the building blocks' list: `control/rig_value.rs`).
//! - **Framing and shake**: screen composition turns the view after walls
//!   (`compose.rs`). Shake is no camera feature: a `noise` block on a
//!   camera's `rotate` (or `offset`, `fov`) goes on after the blends and
//!   tracks, before the camera places itself (`noise.rs`; an `add ... from
//!   OBJECT` impulse is felt by distance there).
//! - **Yaw**: a live camera the player turns keeps the player's yaw within
//!   its `yaw` limits and recentres it (`yaw_hold.rs`), before it places itself.
//! - **Body**: the player's body (`body.rs`, a ball stretched to the walking
//!   capsule, the scene's last object, never solid) is hidden while the view
//!   is within `fade-near` of it: hiding is exact on both renderers, a fade
//!   would need blending neither has.
//! - **Frames**: the window blends [`Cameras::before`] and `now` between
//!   steps; the mouse's own turn shows whole at once (`mouse_look.rs`). A
//!   kill or a fall cuts.
//! - **Mouse**: raw counts (WM_INPUT; pixels until they arrive) times the
//!   scene's `mouse-sensitivity` and `mouse-invert-x`/`-y` values (started
//!   by its `mouse` line; scripts and `set scene` change them), or the UI's
//!   `sensitivity N` / `invert-y on|off` actions (kept by the `Session`),
//!   slowed by the live camera's `fov-scale` as it zooms ([`Cameras::zoom_turn`]).
//!   Recordings store the resulting turns, so replays need no mouse settings.
//!
//! What agents read: `shot`/`inspect --scene L --camera NAME`, `inspect`'s
//! `live_camera`, the trace's `live_camera`/`view`, the camera `expect`
//! lines (`lumel help play`), and `tests/camera_speed.rs` (ignored: the
//! camera's cost a step).
//!
//! # How to add cameras to a scene (scene files only, no code)
//!
//! 1. Above the first object: `camera NAME` blocks with `mode` and what that
//!    mode uses (`check` warns `unused_camera_line` for the rest), `blend`
//!    lines, a `mouse` line if the default sensitivity doesn't suit.
//! 2. Switches: a part `trigger camera NAME` on a mat (`solid off`), a UI
//!    button `press camera NAME`, or `use-camera NAME` in a script.
//! 3. `check` until 0 errors; `shot out.png --scene L --camera NAME` (and
//!    `--gpu`) for each camera and look; a play script with `expect camera`,
//!    `expect camera-distance`, `expect target-visible` proves the switches.

use super::target::{anchor, box_of, turned};
use super::view::{short_turn, Follow, Pose};
use super::{Game, ObjectId};
use crate::collision::{sweep, Capsule, Ground};
use crate::control::{Player, MAX_PITCH, STEP, STEPS_PER_SECOND};
use crate::math::Vec3;
use crate::scene::{Layers, ALL_LAYERS};
use crate::scene_file::{BlendCurve, CameraMode, CameraSetup, Look, Rig};

/// The cameras and the view they give. See the module doc.
#[derive(Clone, Debug)]
pub struct Cameras {
    pub(super) setup: CameraSetup,
    pub(super) states: Vec<RigState>,
    /// Properties being set over time and tracks playing (`camera_set`).
    pub(super) moves: super::camera_set::Moves,
    live: usize,
    blend: Option<Blending>,
    /// A switch asked for since the last step.
    asked: Option<usize>,
    /// The view after the step before the last one.
    pub before: Pose,
    /// The view after the last step.
    pub now: Pose,
    begun: bool,
    /// The other cameras drawn every frame (`show on`), placed each step (`panes.rs`).
    pub(super) shown: Vec<super::panes::Shown>,
    /// The player's yaw as the live camera's limits and recentring left it (`yaw_hold.rs`).
    pub(super) rest: Option<super::yaw_hold::YawRest>,
    /// Noise put on camera properties this step: camera, property, its own value, what it showed (`noise.rs`).
    pub(super) noise: Vec<(
        usize,
        crate::control::command::CameraValue,
        crate::control::command::Numbers,
        crate::control::command::Numbers,
    )>,
}

/// A switch in progress: from where the view was when it began.
#[derive(Clone, Copy, Debug)]
struct Blending {
    from: Pose,
    steps: u32,
    done: u32,
    curve: BlendCurve,
}

/// What one camera keeps from step to step.
#[derive(Clone, Copy, Debug)]
pub(super) struct RigState {
    /// Its pivot (or look point), following the target.
    follow: Follow,
    /// How far out from the pivot it is now (a wall may have pulled it in).
    reach: f32,
    /// Steps left to hold a pull-in.
    hold: u32,
    /// Starts afresh at the next step (it just went live, or the player was sent back).
    pub(super) fresh: bool,
    /// The object it follows or looks at, found once.
    pub(super) object: Option<ObjectId>,
    /// The object a camera riding on its target looks at, found once.
    pub(super) looked: Option<ObjectId>,
    /// Its yaw (x) and pitch (y) trailing where it should face, while `smooth-turn` is on.
    turn: Option<Follow>,
    /// The composed view's yaw and pitch (`compose.rs`), while it composes.
    aim: Option<[f32; 2]>,
    /// Its group's objects, found once (`group.rs`).
    members: [Option<ObjectId>; super::group::KEPT],
    /// While `lookahead` is on: the goal at the step before and how far ahead it aims now.
    ahead: Option<(Vec3, Vec3)>,
    /// The object it stays inside (`confine`), found once.
    confined: Option<ObjectId>,
    /// Steps the way to the camera has been blocked in a row (`occlude-time`).
    blocked: u32,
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
    /// Nothing solid in its `collides-with` layers is between the camera and the target.
    pub target_visible: bool,
    /// The player's body is hidden (the camera is within `fade-near` of it).
    pub body_hidden: bool,
    /// In a scene using the camera building blocks: their values now.
    pub blocks: Option<Blocks>,
}

/// The building blocks' values of the live camera (file units: metres, degrees).
#[derive(Clone, Debug, PartialEq)]
pub struct Blocks {
    /// Right, up, back from its target.
    pub offset: [f32; 3],
    /// Yaw, pitch, roll.
    pub rotate: [f32; 3],
    pub turn_with: bool,
    /// What it follows: `player` or an object's name.
    pub follows: String,
    /// The tracks playing, any camera's.
    pub tracks: Vec<String>,
}

/// The ball swept for a blend towards a camera that doesn't collide itself
/// (a fixed one): the orbit's default, which covers the near plane.
const BLEND_COLLIDE: f32 = 0.2;

fn steps(seconds: f32) -> u32 {
    (seconds * STEPS_PER_SECOND as f32).round() as u32
}

impl Cameras {
    pub fn new(setup: CameraSetup) -> Cameras {
        let fresh = RigState {
            follow: Follow::new(Vec3::ZERO),
            reach: 0.0,
            hold: 0,
            fresh: true,
            object: None,
            looked: None,
            turn: None,
            aim: None,
            members: [None; super::group::KEPT],
            ahead: None,
            confined: None,
            blocked: 0,
        };
        let pose = Pose::at(Vec3::ZERO, 0.0, 0.0, 1.0);
        Cameras {
            states: vec![fresh; setup.rigs.len()],
            moves: super::camera_set::Moves::new(&setup),
            setup,
            live: 0,
            blend: None,
            asked: None,
            before: pose,
            now: pose,
            begun: false,
            shown: Vec::new(),
            rest: None,
            noise: Vec::new(),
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

    /// The live camera's place in the setup's rigs.
    pub fn live_index(&self) -> usize {
        self.live
    }

    pub fn setup(&self) -> &CameraSetup {
        &self.setup
    }

    /// Whether the mouse turns the view right now (the live camera follows
    /// turns and no switch is blending): frames may then show turns not yet stepped.
    pub fn turns_with_mouse(&self) -> bool {
        // A view that trails its turn (smooth-turn) shows the stepped poses blended instead.
        // Held at a yaw limit, the mouse's turn ahead of the step would show past it.
        let held = self.rest.is_some_and(|r| r.held);
        self.live().mode.follows_turns() && self.blend.is_none() && self.live().tune.smooth_turn == 0.0 && !held
    }

    /// How much the mouse turns now against at the live camera's file fov:
    /// (tan(fov/2) / tan(file fov/2)) ^ fov-scale of the fov showing (1 with fov-scale 0).
    pub fn zoom_turn(&self) -> f32 {
        let t = &self.live().tune;
        if t.fov_scale == 0.0 {
            return 1.0;
        }
        let ratio = (self.now.fov as f64 * 0.5).tan() / (t.fov_base as f64 * 0.5).tan();
        ratio.powf(t.fov_scale as f64) as f32
    }

    /// The first view: the camera asked for, else the highest priority (the
    /// first in the file of equals), placed without smoothing or blending.
    pub(super) fn begin(&mut self, game: &Game, player: &mut Player) {
        self.animate(game.steps());
        self.noise_on(game);
        let best = (0..self.setup.rigs.len()).fold(0, |best, i| {
            if self.setup.rigs[i].priority > self.setup.rigs[best].priority {
                i
            } else {
                best
            }
        });
        self.live = self.asked.take().unwrap_or(best);
        self.go_live(player);
        self.hold_yaw(player);
        self.now = self.place(game, player);
        self.before = self.now;
        self.place_shown(game, player, true);
        self.begun = true;
    }

    /// Whether the first view is placed ([`Cameras::before`] and [`Cameras::now`] hold views).
    pub fn begun(&self) -> bool {
        self.begun
    }

    /// One step, after the world's. `sent_back`: the player went back to the start (a cut).
    pub(super) fn step(&mut self, game: &Game, player: &mut Player, sent_back: bool) {
        self.before = self.now;
        self.animate(game.steps());
        // Noise blocks on camera properties go on after the blends and tracks (`noise.rs`).
        self.noise_on(game);
        let mut cut = sent_back;
        if sent_back {
            self.blend = None;
            self.states.iter_mut().for_each(|s| s.fresh = true);
        }
        if let Some(next) = self.asked.take().filter(|&n| n != self.live) {
            let (seconds, curve) = self.setup.blend_rule(&self.live().name, &self.setup.rigs[next].name);
            let steps = if curve == BlendCurve::Cut { 0 } else { steps(seconds) };
            // Sent back in the same step: no swing from where the player was.
            self.blend = (steps > 0 && !sent_back).then_some(Blending { from: self.now, steps, done: 0, curve });
            cut |= steps == 0;
            self.live = next;
            self.go_live(player);
        } else if sent_back {
            // Back at the start, as it began: its start pitch again.
            self.go_live(player);
        }
        self.hold_yaw(player);
        let to = self.place(game, player);
        self.now = match &mut self.blend {
            Some(b) if b.done + 1 >= b.steps => {
                self.blend = None;
                to
            }
            Some(b) => {
                b.done += 1;
                let t = &self.setup.rigs[self.live].tune;
                let along = super::blend_curve::eased(b.curve, t.blend_exp, b.done as f32 / b.steps as f32);
                let pose = super::blend_curve::mix(t.blend_space, &b.from, &to, along);
                // Both ends see their pivots; the swing between may pass behind
                // a wall (into a room): keep it on the pivot's side.
                let (rig, own) = (&self.setup.rigs[self.live], self.states[self.live].object.map(|id| id.index));
                let radius = if rig.collide > 0.0 { rig.collide } else { BLEND_COLLIDE };
                pose.pulled(clear(game, pose.pivot, pose.offset(), radius, player.time(), own, mask(game, rig)))
            }
            None => to,
        };
        if cut {
            self.before = self.now;
        }
        self.place_shown(game, player, cut);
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
        self.start_yaw(player);
    }

    /// Where the live camera puts itself this step (and its state moves on).
    fn place(&mut self, game: &Game, player: &Player) -> Pose {
        self.place_rig(self.live, game, player)
    }

    /// Where camera `i` puts itself this step (and its state moves on).
    pub(super) fn place_rig(&mut self, i: usize, game: &Game, player: &Player) -> Pose {
        let ride = self.ride(i, game, player);
        let (rig, st) = (&self.setup.rigs[i], &mut self.states[i]);
        let time = player.time();
        let eyes = player.camera;
        // The axes of a per-axis smooth turn with the view: the player's yaw, or a riding camera's heading.
        let follow = |goal: Vec3, yaw: f32, st: &mut RigState| {
            let goal = look_ahead(st, goal, &rig.tune);
            if st.fresh {
                st.follow = Follow::new(goal);
            } else {
                st.follow.toward_axes(goal, rig.smooth, yaw, rig.tune.lead, STEP);
                st.follow.within(rig.tune.lag_max);
            }
            st.follow.at
        };
        let offset = Vec3::new(rig.shoulder, rig.height, rig.back);
        let group = super::group::framed(game, &rig.tune, &mut st.members, time);
        let t = &rig.tune;
        // The distance and fov keeping the group at its size, from `distance` (`group.rs`).
        let fit = |g: super::group::Framed, distance: f32| {
            super::group::fit(
                g.radius,
                t.framing_size,
                t.framing_adjust,
                (distance, rig.fov),
                t.dolly_range,
                t.fov_range,
            )
        };
        let mut wanted = match rig.mode {
            CameraMode::FirstPerson => {
                // Only when set, so eyes without an offset keep their exact bits.
                let at = if offset == Vec3::ZERO { eyes.position } else { eyes.position + turned(eyes.yaw, offset) };
                Pose::at(at, eyes.yaw, eyes.pitch, rig.fov)
            }
            CameraMode::Orbit | CameraMode::TopDown => {
                let feet = match &rig.target {
                    None => eyes.position - Vec3::new(0.0, player.feel.eye_height, 0.0),
                    Some(name) => box_of(game, name, &mut st.object, time).map_or(eyes.position, |b| {
                        Vec3::new((b.min.x + b.max.x) * 0.5, b.min.y, (b.min.z + b.max.z) * 0.5)
                    }),
                };
                let pitch = if rig.mode == CameraMode::TopDown { rig.pitch_limits[0] } else { eyes.pitch };
                let yaw = match (&rig.target, rig.turn_with) {
                    (Some(name), true) => eyes.yaw + anchor(game, player, Some(name), &mut st.object, time).heading,
                    _ => eyes.yaw,
                };
                // A group's centre stands in for the target's pivot.
                let pivot = follow(group.map_or(feet + Vec3::new(0.0, rig.height, 0.0), |g| g.centre), yaw, st);
                let (distance, fov) = group.map_or((rig.distance, rig.fov), |g| fit(g, rig.distance));
                let (shoulder, back) = (rig.shoulder, rig.back);
                Pose { distance, shoulder, back, ..Pose::at(pivot, yaw, pitch, fov) }
            }
            CameraMode::Fixed if rig.rides => {
                let a = anchor(game, player, rig.target.as_deref(), &mut st.object, time);
                let heading = if rig.turn_with { a.heading } else { 0.0 };
                let at = follow(a.feet + turned(heading, offset), heading, st);
                match &rig.look {
                    Look::Ahead => Pose::at(at, heading, 0.0, rig.fov),
                    Look::Point(p) => Pose::looking(at, *p, rig.fov),
                    Look::Object(name) => {
                        let seen = box_of(game, name, &mut st.looked, time)
                            .map_or(at + Vec3::new(0.0, 0.0, -1.0), |b| b.center());
                        Pose::looking(at, seen, rig.fov)
                    }
                }
            }
            CameraMode::Fixed => {
                let at = ride.map_or(rig.at, |(at, _)| at);
                let look = match (&rig.look, group) {
                    (_, Some(g)) => g.centre,
                    (Look::Point(p), _) => *p,
                    (Look::Object(name), _) => box_of(game, name, &mut st.object, time).map_or(at, |b| b.center()),
                    (Look::Ahead, _) => at + Vec3::new(0.0, 0.0, -1.0),
                };
                let seen = follow(look, 0.0, st);
                match group {
                    // Dollying moves it along the line to what it looks at.
                    Some(g) => {
                        let away = at - seen;
                        let (distance, fov) = fit(g, away.length());
                        let dolly = t.framing_adjust != crate::scene_file::FramingAdjust::Fov && away.length() > 0.0;
                        let at = if dolly { seen + away * (distance / away.length()) } else { at };
                        Pose::looking(at, seen, fov)
                    }
                    None => Pose::looking(at, seen, rig.fov),
                }
            }
        };
        if rig.tune.smooth_turn > 0.0 && rig.mode.follows_turns() {
            wanted = turn_lag(st, wanted, rig.tune.smooth_turn);
        } else {
            st.turn = None;
        }
        wanted.rotate = rig.rotate;
        if let Some((_, roll)) = ride.filter(|&(_, roll)| roll != 0.0) {
            wanted.rotate.z += roll;
        }
        let mut pose = pull_in(st, rig, wanted, game, time);
        if let Some(name) = &rig.tune.confine {
            if let Some(b) = box_of(game, name, &mut st.confined, time) {
                pose = confine(pose, b.min, b.max);
            }
        }
        if super::compose::composes(&rig.tune) && rig.mode != CameraMode::FirstPerson {
            pose = super::compose::frame(&mut st.aim, st.fresh, pose, rig);
        }
        st.fresh = false;
        pose
    }

    /// The live camera now, for `inspect` and `expect` lines.
    pub fn report(&self, game: &Game, player: &Player) -> Report {
        let rig = self.live();
        let camera = self.now.camera();
        let wanted =
            Pose { distance: rig.distance, shoulder: rig.shoulder, back: rig.back, ..self.now }.offset().length();
        let to_target = self.now.pivot - camera.position;
        // The target's own box doesn't hide it.
        let own = self.states[self.live].object.map(|id| id.index);
        let blocks = mask(game, rig);
        let visible = to_target.length() < 1e-4
            || clear(game, camera.position, to_target, 0.0, player.time(), own, blocks) >= 1.0;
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
            blocks: self.setup.blocks.then(|| Blocks {
                offset: [rig.shoulder, rig.height, rig.back],
                rotate: [rig.rotate.x.to_degrees(), rig.rotate.y.to_degrees(), rig.rotate.z.to_degrees()],
                turn_with: rig.turn_with,
                follows: rig.target.clone().unwrap_or_else(|| "player".into()),
                tracks: self.tracks_playing().into_iter().map(String::from).collect(),
            }),
        }
    }

    /// Whether the view is within the live camera's `fade-near` of the player's body.
    pub(super) fn hides_body(&self, player: &Player) -> bool {
        let body = player.body();
        let p = self.now.camera().position;
        let along = body.b - body.a;
        let t = ((p - body.a).dot(along) / along.dot(along)).clamp(0.0, 1.0);
        (p - (body.a + along * t)).length() - body.radius < self.live().fade_near
    }
}

/// `wanted` with its yaw and pitch trailing where they should be by a
/// critically damped follow of `half_life` (`smooth-turn`); the yaw takes the
/// short way round. Starts where it should be when the camera starts afresh.
fn turn_lag(st: &mut RigState, wanted: Pose, half_life: f32) -> Pose {
    let goal = |from: f32| Vec3::new(from + short_turn(from, wanted.yaw), wanted.pitch, 0.0);
    match &mut st.turn {
        Some(turn) if !st.fresh => turn.toward(goal(turn.at.x), half_life, STEP),
        _ => st.turn = Some(Follow::new(Vec3::new(wanted.yaw, wanted.pitch, 0.0))),
    }
    let at = st.turn.map_or(Vec3::ZERO, |t| t.at);
    Pose { yaw: at.x, pitch: at.y, ..wanted }
}

/// `goal` moved ahead by its velocity times `lookahead` seconds, that
/// velocity smoothed by a `lookahead-smooth` half-life (`st.ahead` keeps
/// the last goal and the lead). Off, the goal itself.
fn look_ahead(st: &mut RigState, goal: Vec3, t: &crate::scene_file::Tuning) -> Vec3 {
    if t.lookahead <= 0.0 {
        st.ahead = None;
        return goal;
    }
    let (last, lead) = match st.ahead {
        Some(a) if !st.fresh => a,
        _ => (goal, Vec3::ZERO),
    };
    let want = (goal - last) * (t.lookahead / STEP);
    let keep = if t.lookahead_smooth > 0.0 { 0.5f32.powf(STEP / t.lookahead_smooth) } else { 0.0 };
    let lead = want + (lead - want) * keep;
    st.ahead = Some((goal, lead));
    goal + lead
}

/// `pose` moved so its camera is inside the box `min`..`max`, facing the
/// same way (the pivot moves with it): a confined camera slides along the walls.
fn confine(pose: Pose, min: Vec3, max: Vec3) -> Pose {
    let at = pose.camera().position;
    let inside = at.max(min).min(max);
    if inside == at {
        return pose;
    }
    Pose { pivot: pose.pivot + (inside - at), ..pose }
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
    let mut free = len * clear(game, wanted.pivot, offset, rig.collide, time, own, mask(game, rig));
    // A block shorter than occlude-time keeps the camera where it is.
    if rig.tune.occlude_time > 0.0 {
        st.blocked = if free < len && !st.fresh { st.blocked.saturating_add(1) } else { 0 };
        if st.blocked > 0 && (st.blocked as f32) * STEP < rig.tune.occlude_time {
            free = free.max(st.reach).min(len);
        }
    }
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

/// The layers `rig`'s camera pulls in for (its `collides-with`), as bits.
fn mask(game: &Game, rig: &Rig) -> Layers {
    crate::scene_file::views::mask_bits(&game.scene.layers, &rig.tune.collides_with)
}

/// How far (0 to 1) a ball of `radius` gets moving from `from` by `motion`
/// before it touches a solid object in a layer of `mask` (not `skip`, a
/// slot). A question with only a mask, as rays and overlaps are (`queries.rs`).
fn clear(game: &Game, from: Vec3, motion: Vec3, radius: f32, time: f32, skip: Option<u32>, mask: Layers) -> f32 {
    if motion == Vec3::ZERO || mask == 0 {
        return 1.0;
    }
    let ball = Capsule { a: from, b: from, radius };
    let shape = |slot: u32| {
        let thing = game.slots.get(slot as usize)?.thing.as_ref()?;
        let meets = mask == ALL_LAYERS || thing.filter().layers & mask != 0;
        (meets && Some(slot) != skip).then(|| game.shape(slot, time)).flatten()
    };
    let near = game.solids().near(&ball.swept_bounds(motion), &shape);
    near.iter().filter_map(|(_, s)| sweep(&ball, motion, s)).fold(1.0, |first, hit| first.min(hit.time))
}
