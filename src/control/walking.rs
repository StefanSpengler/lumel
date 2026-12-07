//! Walk mode's body, until collision exists: the camera is the body, moved
//! by `walk::step`, and a placeholder floor at the height where walking
//! started (the start, or where G was pressed) stops it falling. Nothing
//! else blocks it yet; move-and-slide against the level's objects replaces
//! the floor. Also the `mode` and `walk-state` header lines of a script.

use super::walk::{self, Motion, WalkInput, WalkSettings};
use super::{Input, Key};
use crate::camera::Camera;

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

/// Largest speed (m/s) and floor height (m) a `walk-state` line accepts.
const MAX_SPEED: f32 = 1000.0;
const MAX_FLOOR: f32 = 1_000_000.0;

/// The walking body's state between steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Walker {
    pub motion: Motion,
    pub on_ground: bool,
    /// The placeholder floor: the camera never goes below this height.
    pub floor: f32,
}

impl Walker {
    /// Standing still where `camera` is, on a floor at its height.
    pub fn at(camera: &Camera) -> Walker {
        Walker { motion: Motion::default(), on_ground: true, floor: camera.position.y }
    }

    /// One step: W A S D walk along the camera's turn, Shift runs, Space jumps.
    pub fn advance(&mut self, camera: &mut Camera, input: &Input, feel: &WalkSettings) {
        let axis = |pos: Key, neg: Key| super::axis(input, pos, neg);
        let wanted = WalkInput {
            direction: walk::direction(camera.yaw, axis(Key::W, Key::S), axis(Key::D, Key::A)),
            run: input.is_held(Key::Shift),
            jump: input.is_held(Key::Space),
        };
        let step = walk::step(feel, &wanted, self.on_ground, self.motion);
        camera.position += step.travel;
        self.motion = step.motion;
        self.on_ground = camera.position.y <= self.floor;
        if self.on_ground {
            camera.position.y = self.floor;
            self.motion.velocity.y = self.motion.velocity.y.max(0.0);
        }
    }

    /// The `walk-state` line's words after the command: velocity x y z,
    /// ground|air, coyote steps, buffer steps, held|free, floor.
    pub fn to_words(&self) -> String {
        let (m, v) = (self.motion, self.motion.velocity);
        let ground = if self.on_ground { "ground" } else { "air" };
        let held = if m.jump_held { "held" } else { "free" };
        format!("{} {} {} {ground} {} {} {held} {}", v.x, v.y, v.z, m.coyote, m.buffer, self.floor)
    }

    /// Reads [`Walker::to_words`] back to the very same state.
    pub fn from_words(words: &[&str]) -> Result<Walker, String> {
        let usage = "walk-state needs VX VY VZ ground|air COYOTE BUFFER held|free FLOOR";
        let [x, y, z, ground, coyote, buffer, held, floor] = words else { return Err(usage.into()) };
        // Sane sizes only: an absurd speed would overflow the walk maths to infinity.
        let within = |s: &str, most: f32, what: &str| {
            let v = s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(format!("{usage}, got '{s}'"))?;
            if v.abs() > most {
                return Err(format!("walk-state: a {what} of {s} is too large (at most {most})"));
            }
            Ok(v)
        };
        let number = |s: &str| within(s, MAX_SPEED, "speed");
        let steps = |s: &str| s.parse::<u32>().map_err(|_| format!("{usage}, got '{s}'"));
        let either = |s: &str, yes: &str, no: &str| match s {
            _ if s.eq_ignore_ascii_case(yes) => Ok(true),
            _ if s.eq_ignore_ascii_case(no) => Ok(false),
            _ => Err(format!("{usage}, got '{s}'")),
        };
        let velocity = crate::math::Vec3::new(number(x)?, number(y)?, number(z)?);
        let motion = Motion {
            velocity,
            coyote: steps(coyote)?,
            buffer: steps(buffer)?,
            jump_held: either(held, "held", "free")?,
        };
        let floor = within(floor, MAX_FLOOR, "floor height")?;
        Ok(Walker { motion, on_ground: either(ground, "ground", "air")?, floor })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    #[test]
    fn the_placeholder_floor_holds_the_body_at_its_start_height() {
        let mut camera = Camera::new(Vec3::new(0.0, 1.7, 0.0));
        let mut walker = Walker::at(&camera);
        let feel = WalkSettings::default();
        let mut lowest = f32::MAX;
        for i in 0..240 {
            let input = if i % 60 == 0 { Input::default().hold(Key::Space) } else { Input::default().hold(Key::W) };
            walker.advance(&mut camera, &input, &feel);
            lowest = lowest.min(camera.position.y);
        }
        assert_eq!(lowest, 1.7, "never below the floor");
        assert!(walker.on_ground && camera.position.z < -10.0, "walked forward: {:?}", camera.position);
    }

    #[test]
    fn looking_down_still_walks_at_full_speed() {
        let mut camera = Camera::new(Vec3::ZERO);
        camera.rotate(0.0, -1.5);
        let mut walker = Walker::at(&camera);
        for _ in 0..60 {
            walker.advance(&mut camera, &Input::default().hold(Key::W), &WalkSettings::default());
        }
        assert!(camera.position.z < -4.5 && camera.position.y == 0.0, "{:?}", camera.position);
    }

    #[test]
    fn g_switches_between_flying_and_walking() {
        use crate::control::{Player, Toggle};
        let mut p = Player::new(Camera::new(Vec3::ZERO), 1.0, false);
        let mut settings = crate::render::RenderSettings::default();
        p.advance(&Input::default().press(Toggle::Mode).hold(Key::Q), &mut settings);
        assert_eq!((p.mode, p.camera.position.y), (Mode::Walk, 0.0), "walks from the press on: Q does nothing");
        for _ in 0..30 {
            p.advance(&Input::default().hold(Key::Space), &mut settings);
        }
        assert!(p.camera.position.y > 1.0 && !p.walker.on_ground, "jumped: {:?}", p.camera.position);
        p.advance(&Input::default().press(Toggle::Mode), &mut settings);
        let height = p.camera.position.y;
        p.advance(&Input::default(), &mut settings);
        assert_eq!((p.mode, p.camera.position.y), (Mode::Fly, height), "flying again: no gravity");
        p.set_mode(Mode::Walk);
        assert_eq!(p.walker, Walker::at(&p.camera), "walking starts standing where the camera is");
    }

    #[test]
    fn space_held_from_flying_is_no_jump_when_g_switches_to_walking() {
        use crate::control::{Player, Toggle};
        let mut p = Player::new(Camera::new(Vec3::ZERO), 1.0, false);
        let mut settings = crate::render::RenderSettings::default();
        let space = Input::default().hold(Key::Space);
        p.advance(&space, &mut settings);
        p.advance(&space.press(Toggle::Mode), &mut settings);
        let height = p.camera.position.y;
        p.advance(&space, &mut settings);
        assert_eq!((p.camera.position.y, p.walker.on_ground), (height, true), "still holding: no jump");
        p.advance(&Input::default(), &mut settings);
        p.advance(&space, &mut settings);
        assert!(p.camera.position.y > height, "a new press jumps");
    }

    #[test]
    fn the_walk_state_line_reads_back_exactly() {
        let motion = Motion { velocity: Vec3::new(0.1, -7.333_333, 1e-9), coyote: 3, buffer: 0, jump_held: true };
        let walker = Walker { motion, on_ground: false, floor: -2.25 };
        let words = walker.to_words();
        assert_eq!(Walker::from_words(&words.split(' ').collect::<Vec<_>>()), Ok(walker), "{words}");
        assert!(Walker::from_words(&["1", "2"]).unwrap_err().contains("walk-state needs"));
        let bad = ["0", "0", "0", "flying", "0", "0", "free", "0"];
        assert!(Walker::from_words(&bad).unwrap_err().contains("got 'flying'"));
        let huge = ["3e38", "0", "0", "air", "0", "0", "free", "0"];
        assert!(Walker::from_words(&huge).unwrap_err().contains("a speed of 3e38 is too large"));
        let deep = ["0", "0", "0", "air", "0", "0", "free", "-2e6"];
        assert!(Walker::from_words(&deep).unwrap_err().contains("floor height of -2e6 is too large"));
        assert!(Walker::from_words(&["-1000", "0", "0", "air", "0", "0", "free", "0"]).is_ok(), "the edge is allowed");
        assert_eq!((Mode::from_name("WALK"), Mode::Walk.other()), (Some(Mode::Walk), Mode::Fly));
    }
}
