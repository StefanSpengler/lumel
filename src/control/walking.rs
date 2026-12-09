//! Walk mode's body: the camera sits at the eyes of a capsule that
//! `walk::step` drives and the collision step moves through the world's
//! solid objects (carried by platforms, squeezed out, slid along walls,
//! up steps, onto the ground). Also the `mode` and `walk-state` header lines
//! of a script.
//!
//! The camera's position is the body's state: each step the capsule is
//! made from it, moved, and the camera moved by as much, so a replay that
//! starts from the same camera does exactly the same.
//!
//! # How walking works
//!
//! G switches between flying and walking (`Toggle::Mode`, `Player::set_mode`;
//! walking starts standing still where the camera is). `Player::advance`
//! turns the camera the same way in both, then flies (`fly`) or walks
//! ([`Walker::advance`]). The feel is pure maths in `walk.rs` (its notes):
//! `walk::step(settings, input, on_ground, motion)` gives the next `Motion`
//! (velocity, coyote and buffer steps left, jump held) and `travel`, this
//! step's move in metres. Direction is from the camera's yaw only.
//! `Walker::advance` then moves the capsule through the solids
//! (`collision::Body::walk`, against a `Ground`, the `Game`): carried by the
//! platform it stood on, pushed out if squeezed, `travel` across then
//! up/down with `step_up` and `slope_limit`, then a 0.05 m ground probe that
//! sets `on_ground` and `standing_on`, then, if it was on the ground and
//! isn't going up, the stick-to-floor snap (down by up to `step_up` plus the
//! sideways move times tan(`slope_limit`), never rolling down an edge);
//! landing zeroes the fall. A sweep hit stops a move only if the move goes
//! into the surface (`slide::INTO`): otherwise rounding pins the body to any
//! wall not lined up with the axes. Paused, the body does not move. A reload
//! or the removal of what it stands on clears `standing_on`.
//!
//! A scene's `player walk` is the default mode for scripts and recordings; a
//! script's `mode` line overrides it, so walking scripts in `scenes/` say
//! `mode walk`. Walking, touches use the body grown by 0.05 m instead of the
//! 0.4 m sphere, and falling below `player-fall-limit` (-50 m) starts again
//! (`Event::Fell`). A kill resets the walker at the start. The body's size and
//! every feel number are the scene's `player-*` properties ([`WalkSettings`]).
//!
//! In `play`, a run that walked adds `"mode"` (the mode at the end) after
//! `expects_failed`, and each walking frame of the trace adds `"velocity"`,
//! `"on_ground"`, `"standing_on"` (a name or null) and `"hit"` (names touched
//! while moving) after `"events"`; the motion check lets a walking body move
//! at its own speed and flags `through` when it ends up inside a solid (that
//! exact check replaces the camera-in-box flags for solid objects while
//! walking: a turned wall's box covers the floor beside it). Obby gaps: a
//! held jump clears 4.75 m walking and 7.94 m running (measured by bisecting
//! gaps with `play`). Flying runs print exactly what they always did
//! (`tests/fly.rs`). `tests/walk_budget.rs` holds one walking step on the
//! stress world under 20 us (its ignored `walk_step_times` prints the step
//! time on the stress world and the obby run, 15 runs each).

use super::walk::{self, Motion, WalkInput, WalkSettings};
use super::{Input, Key};
use crate::camera::Camera;
use crate::collision::{Body, Ground, Settings, Stepped};
use crate::math::Vec3;

/// How the player moves: flying (no gravity, Space and Q go up and down) or walking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Fly,
    Walk,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Fly => "fly",
            Mode::Walk => "walk",
        }
    }

    /// The mode with this name, ignoring case.
    pub fn from_name(name: &str) -> Option<Mode> {
        [Mode::Fly, Mode::Walk].into_iter().find(|m| m.name().eq_ignore_ascii_case(name))
    }

    /// The other mode (G).
    pub fn other(self) -> Mode {
        match self {
            Mode::Fly => Mode::Walk,
            Mode::Walk => Mode::Fly,
        }
    }
}

/// Largest speed (m/s) and distance (m) a `walk-state` line accepts.
const MAX_SPEED: f32 = 1000.0;
const MAX_DISTANCE: f32 = 1_000_000.0;
/// How far below the feet the ground is felt for, in metres.
pub const PROBE: f32 = 0.05;

/// The walking body's state between steps (its place is the camera's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Walker {
    pub motion: Motion,
    pub on_ground: bool,
    /// The slot of what it stands on.
    pub standing_on: Option<u32>,
    /// The velocity of what it stood on in the last step (kept on leaving it).
    pub platform_velocity: Vec3,
    /// The eye position of its last safe place (where a squeeze sends it
    /// back); `None` before its first step (where it starts counts).
    pub safe: Option<Vec3>,
}

impl Walker {
    /// Forgets everything about the world it walked in (what it stood on,
    /// that thing's speed, its last safe place), keeping its own motion: for a
    /// new world, whose slots mean other things.
    pub fn forget_world(&mut self) {
        (self.standing_on, self.platform_velocity, self.safe) = (None, Vec3::ZERO, None);
    }

    /// One step from animation time `from` to `to`: W A S D walk along the
    /// camera's turn, Shift runs, Space jumps; `ground` is what it walks on.
    pub fn advance(
        &mut self,
        camera: &mut Camera,
        input: &Input,
        feel: &WalkSettings,
        ground: &dyn Ground,
        times: (f32, f32),
    ) -> Stepped {
        let axis = |pos: Key, neg: Key| super::axis(input, pos, neg);
        let wanted = WalkInput {
            direction: walk::direction(camera.yaw, axis(Key::W, Key::S), axis(Key::D, Key::A)),
            run: input.is_held(Key::Shift),
            jump: input.is_held(Key::Space),
        };
        let step = walk::step(feel, &wanted, self.on_ground, self.motion);
        let mut body = Body {
            capsule: feel.body(camera.position),
            velocity: step.motion.velocity,
            standing_on: self.standing_on,
            safe: feel.body(self.safe.unwrap_or(camera.position)),
            platform_velocity: self.platform_velocity,
        };
        let start = body.capsule.a;
        let settings = Settings { step_height: feel.step_up, walkable: walk::walkable(feel.slope_limit), probe: PROBE };
        let stepped = body.walk(step.travel, step.motion.velocity, ground, times, &settings);
        camera.position += body.capsule.a - start;
        // A platform spinning one way turns the view the other way round the yaw.
        camera.rotate(-stepped.yaw, 0.0);
        self.motion = Motion { velocity: body.velocity, ..step.motion };
        (self.on_ground, self.standing_on) = (body.standing_on.is_some(), body.standing_on);
        self.platform_velocity = body.platform_velocity;
        if !stepped.squeezed || self.safe.is_none() {
            self.safe = Some(camera.position);
        }
        stepped
    }

    /// The `walk-state` line's words after the command: velocity x y z,
    /// ground|air, coyote steps, buffer steps, held|free, the slot stood on
    /// (or -), the platform's velocity x y z, the safe place x y z (or -).
    pub fn to_words(&self) -> String {
        let (m, v, p) = (self.motion, self.motion.velocity, self.platform_velocity);
        let ground = if self.on_ground { "ground" } else { "air" };
        let held = if m.jump_held { "held" } else { "free" };
        let on = self.standing_on.map_or("-".to_string(), |slot| slot.to_string());
        let safe = self.safe.map_or("-".to_string(), |s| format!("{} {} {}", s.x, s.y, s.z));
        format!("{} {} {} {ground} {} {} {held} {on} {} {} {} {safe}", v.x, v.y, v.z, m.coyote, m.buffer, p.x, p.y, p.z)
    }

    /// Reads [`Walker::to_words`] back to the very same state.
    pub fn from_words(words: &[&str]) -> Result<Walker, String> {
        let usage = "walk-state needs VX VY VZ ground|air COYOTE BUFFER held|free ON|- PX PY PZ SX SY SZ|-";
        let (&[x, y, z, ground, coyote, buffer, held, on, px, py, pz], safe) =
            (words.get(..11).unwrap_or(&[]), words.get(11..).unwrap_or(&[]))
        else {
            return Err(usage.into());
        };
        // Sane sizes only: an absurd speed would overflow the walk maths to infinity.
        let within = |s: &str, most: f32, what: &str| {
            let v = s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("{usage}, got '{s}'"))?;
            if v.abs() > most {
                return Err(format!("walk-state: a {what} of {s} is too large (at most {most})"));
            }
            Ok(v)
        };
        let speed = |s: &str| within(s, MAX_SPEED, "speed");
        let place = |s: &str| within(s, MAX_DISTANCE, "distance");
        let steps = |s: &str| s.parse::<u32>().map_err(|_| format!("{usage}, got '{s}'"));
        let either = |s: &str, yes: &str, no: &str| match s {
            _ if s.eq_ignore_ascii_case(yes) => Ok(true),
            _ if s.eq_ignore_ascii_case(no) => Ok(false),
            _ => Err(format!("{usage}, got '{s}'")),
        };
        let motion = Motion {
            velocity: Vec3::new(speed(x)?, speed(y)?, speed(z)?),
            coyote: steps(coyote)?,
            buffer: steps(buffer)?,
            jump_held: either(held, "held", "free")?,
        };
        let standing_on = if on == "-" { None } else { Some(steps(on)?) };
        let safe = match safe {
            ["-"] => None,
            [sx, sy, sz] => Some(Vec3::new(place(sx)?, place(sy)?, place(sz)?)),
            _ => return Err(usage.into()),
        };
        Ok(Walker {
            motion,
            on_ground: either(ground, "ground", "air")?,
            standing_on,
            platform_velocity: Vec3::new(speed(px)?, speed(py)?, speed(pz)?),
            safe,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{reach, CollideAs, NoGround, Shape, Solids};
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object, Scene};

    /// A world of boxes for tests: every object solid.
    pub(crate) struct Boxes {
        objects: Vec<Object>,
        solids: Solids,
    }

    impl Boxes {
        pub(crate) fn new(objects: Vec<Object>) -> Boxes {
            let local = Mesh::cube(1.0).bounds().unwrap();
            let solids = Solids::new(objects.iter().enumerate().map(|(i, o)| (i as u32, reach(o, local))).collect());
            Boxes { objects, solids }
        }

        /// A floor with its top at y = 0, 200 m across.
        pub(crate) fn floor() -> Boxes {
            let mut s = Scene::default();
            let cube = s.add_mesh(Mesh::cube(1.0));
            Boxes::new(vec![Object::new(cube, Material::matte(Vec3::ONE)).at(0.0, -0.5, 0.0).scaled(200.0, 1.0, 200.0)])
        }
    }

    impl Ground for Boxes {
        fn solids(&self) -> &Solids {
            &self.solids
        }
        fn shape(&self, slot: u32, time: f32) -> Option<Shape> {
            let local = Mesh::cube(1.0).bounds().unwrap();
            self.objects.get(slot as usize).map(|o| Shape::of(o, local, CollideAs::Box, time))
        }
        fn object(&self, slot: u32) -> Option<&Object> {
            self.objects.get(slot as usize)
        }
    }

    fn eyes() -> Vec3 {
        Vec3::new(0.0, crate::collision::EYE_HEIGHT + crate::collision::CONTACT_EPS, 0.0)
    }

    #[test]
    fn walking_on_a_floor_jumps_and_lands_back_on_it() {
        let floor = Boxes::floor();
        let mut camera = Camera::new(eyes());
        let mut walker = Walker::default();
        let feel = WalkSettings::default();
        let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
        for i in 0..240 {
            let input = Input::default().hold(Key::W);
            let input = if (5..30).contains(&(i % 60)) { input.hold(Key::Space) } else { input };
            let t = i as f32 / 60.0;
            walker.advance(&mut camera, &input, &feel, &floor, (t, t + 1.0 / 60.0));
            (lowest, highest) = (lowest.min(camera.position.y), highest.max(camera.position.y));
        }
        assert!((lowest - eyes().y).abs() < 1e-4, "never into the floor: {lowest}");
        assert!(highest > eyes().y + 1.0, "jumped: {highest}");
        assert!(walker.on_ground && walker.standing_on == Some(0) && camera.position.z < -10.0, "{camera:?}");
    }

    #[test]
    fn with_nothing_under_it_the_body_falls() {
        let mut camera = Camera::new(Vec3::ZERO);
        let mut walker = Walker::default();
        for i in 0..60 {
            let t = i as f32 / 60.0;
            walker.advance(&mut camera, &Input::default(), &WalkSettings::default(), &NoGround::new(), (t, t));
        }
        assert!(camera.position.y < -5.0 && !walker.on_ground, "{:?}", camera.position);
    }

    #[test]
    fn looking_down_still_walks_at_full_speed() {
        let floor = Boxes::floor();
        let mut camera = Camera::new(eyes());
        camera.rotate(0.0, -1.5);
        let mut walker = Walker::default();
        for _ in 0..60 {
            walker.advance(&mut camera, &Input::default().hold(Key::W), &WalkSettings::default(), &floor, (0.0, 0.0));
        }
        assert!(camera.position.z < -4.5 && (camera.position.y - eyes().y).abs() < 1e-4, "{:?}", camera.position);
    }

    #[test]
    fn a_spinning_platform_turns_the_view_with_it() {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        let disc = Object::new(cube, Material::matte(Vec3::ONE))
            .at(0.0, -0.5, 0.0)
            .scaled(10.0, 1.0, 10.0)
            .spinning(0.0, 0.8, 0.0);
        let world = Boxes::new(vec![disc]);
        let mut camera = Camera::new(eyes() + Vec3::new(2.0, 0.0, 0.0));
        let mut walker = Walker::default();
        for i in 0..90 {
            let t = i as f32 / 60.0;
            walker.advance(&mut camera, &Input::default(), &WalkSettings::default(), &world, (t, t + 1.0 / 60.0));
        }
        // A point ahead of the eyes, carried by the platform, is still ahead of them.
        let ahead = camera.position + camera.forward() * 1.0;
        let mut after = camera;
        let carried = crate::collision::carry(world.object(0).unwrap(), ahead, 1.5, 1.6);
        walker.advance(&mut after, &Input::default(), &WalkSettings::default(), &world, (1.5, 1.6));
        let wanted = (ahead + carried.moved - after.position).normalize();
        assert!((after.forward() - wanted).length() < 1e-3, "{:?} vs {wanted:?}", after.forward());
    }

    #[test]
    fn g_switches_between_flying_and_walking() {
        use crate::control::{Player, Toggle};
        let floor = Boxes::floor();
        let mut p = Player::new(Camera::new(eyes()), 1.0, false);
        let mut settings = crate::render::RenderSettings::default();
        p.advance_on(&Input::default().press(Toggle::Mode).hold(Key::Q), &mut settings, &floor);
        assert_eq!(p.mode, Mode::Walk);
        assert!((p.camera.position.y - eyes().y).abs() < 1e-4, "walks from the press on: Q does nothing");
        for _ in 0..30 {
            p.advance_on(&Input::default().hold(Key::Space), &mut settings, &floor);
        }
        assert!(p.camera.position.y > eyes().y + 1.0 && !p.walker.on_ground, "jumped: {:?}", p.camera.position);
        p.advance_on(&Input::default().press(Toggle::Mode), &mut settings, &floor);
        let height = p.camera.position.y;
        p.advance_on(&Input::default(), &mut settings, &floor);
        assert_eq!((p.mode, p.camera.position.y), (Mode::Fly, height), "flying again: no gravity");
        p.set_mode(Mode::Walk);
        assert_eq!(p.walker, Walker::default(), "walking starts standing where the camera is");
    }

    #[test]
    fn a_paused_walking_body_does_not_move() {
        use crate::control::{Player, Toggle};
        let mut p = Player::new(Camera::new(eyes() + Vec3::new(0.0, 5.0, 0.0)), 1.0, false);
        let mut settings = crate::render::RenderSettings::default();
        p.set_mode(Mode::Walk);
        // Falling, with nothing below.
        for _ in 0..10 {
            p.advance(&Input::default(), &mut settings);
        }
        p.advance(&Input::default().press(Toggle::Pause), &mut settings);
        let (camera, walker) = (p.camera.position, p.walker);
        for _ in 0..1800 {
            p.advance(&Input::default().hold(Key::W), &mut settings);
        }
        assert_eq!((p.camera.position, p.walker.motion.velocity), (camera, walker.motion.velocity), "30 s paused");
        p.advance(&Input::default().press(Toggle::Pause), &mut settings);
        assert!(p.camera.position != camera, "unpaused, it falls on");
    }

    #[test]
    fn space_held_from_flying_is_no_jump_when_g_switches_to_walking() {
        use crate::control::{Player, Toggle};
        let floor = Boxes::floor();
        let mut p = Player::new(Camera::new(eyes()), 1.0, false);
        let mut settings = crate::render::RenderSettings::default();
        let space = Input::default().hold(Key::Space);
        p.advance_on(&Input::default().press(Toggle::Mode), &mut settings, &floor);
        p.advance_on(&Input::default(), &mut settings, &floor);
        p.set_mode(Mode::Fly);
        p.advance_on(&space, &mut settings, &floor);
        p.advance_on(&space.press(Toggle::Mode), &mut settings, &floor);
        p.advance_on(&space, &mut settings, &floor);
        let height = p.camera.position.y;
        p.advance_on(&space, &mut settings, &floor);
        assert!(p.camera.position.y <= height, "still holding: no jump");
        p.advance_on(&Input::default(), &mut settings, &floor);
        p.advance_on(&space, &mut settings, &floor);
        assert!(p.camera.position.y > height, "a new press jumps");
    }

    #[test]
    fn the_walk_state_line_reads_back_exactly() {
        let motion = Motion { velocity: Vec3::new(0.1, -7.333_333, 1e-9), coyote: 3, buffer: 0, jump_held: true };
        let walker = Walker {
            motion,
            on_ground: true,
            standing_on: Some(12),
            platform_velocity: Vec3::new(0.25, -1e-7, 3.0),
            safe: Some(Vec3::new(1.5, -2.25, 1e5)),
        };
        let words = walker.to_words();
        assert_eq!(Walker::from_words(&words.split(' ').collect::<Vec<_>>()), Ok(walker), "{words}");
        let air = Walker { standing_on: None, on_ground: false, safe: None, ..walker };
        let words = air.to_words();
        assert_eq!(Walker::from_words(&words.split(' ').collect::<Vec<_>>()), Ok(air), "{words}");
        assert!(Walker::from_words(&["1", "2"]).unwrap_err().contains("walk-state needs"));
        let bad = ["0", "0", "0", "flying", "0", "0", "free", "-", "0", "0", "0", "-"];
        assert!(Walker::from_words(&bad).unwrap_err().contains("got 'flying'"));
        let short = ["0", "0", "0", "air", "0", "0", "free", "-", "0", "0", "0", "1", "2"];
        assert!(Walker::from_words(&short).unwrap_err().contains("walk-state needs"));
        let huge = ["3e38", "0", "0", "air", "0", "0", "free", "-", "0", "0", "0", "-"];
        assert!(Walker::from_words(&huge).unwrap_err().contains("a speed of 3e38 is too large"));
        let far = ["0", "0", "0", "air", "0", "0", "free", "-", "0", "0", "0", "0", "-2e6", "0"];
        assert!(Walker::from_words(&far).unwrap_err().contains("distance of -2e6 is too large"));
        assert_eq!((Mode::from_name("WALK"), Mode::Walk.other()), (Some(Mode::Walk), Mode::Fly));
    }
}
