//! How the window turns the mouse into looking: counts (raw input, or
//! pixels until it arrives) times each way's sensitivity in degrees, swapped
//! with invert-x and invert-y, into the next step's turn in whole thousandths of
//! a degree (what a recording stores), the fraction carried over so nothing
//! is lost ([`Look`]). No smoothing. And what a frame shows between two
//! steps ([`Turns`]): positions blend, but the mouse's turn is shown whole
//! as soon as it happens, the last step's and the one not yet stepped, so
//! looking answers in the frame the mouse moved, not one step later. Only
//! what is shown: the steps get exactly the recorded turns. (binary only)

use lumel::game::view::Pose;
use lumel::game::Cameras;
use lumel::scene_file::{CameraMode, Mouse};

/// Turns waiting for the next step, with the fractions of a thousandth not yet given.
#[derive(Default)]
pub struct Look {
    left: [f64; 2],
}

impl Look {
    /// Adds a move of `counts` (right and down positive) to `input`'s turn.
    pub fn add(&mut self, input: &mut lumel::control::Input, (dx, dy): (i32, i32), mouse: Mouse) {
        let right = if mouse.invert_x { -dx } else { dx };
        let up = if mouse.invert_y { dy } else { -dy };
        let per = [mouse.sensitivity, mouse.sensitivity_y];
        for (i, counts) in [right, up].into_iter().enumerate() {
            let milli = counts as f64 * per[i] as f64 * 1000.0 + self.left[i];
            let whole = milli.round();
            self.left[i] = milli - whole;
            input.turn[i] = input.turn[i].saturating_add(whole as i32);
        }
    }
}

/// What a frame between two steps shows of the turning.
pub struct Turns {
    /// The mouse's turn in the last step, radians [right, up] (already in its yaw and pitch).
    pub stepped: [f32; 2],
    /// Turned since the last step, not stepped yet.
    pub pending: [f32; 2],
    /// How far from the last step to the next, 0 to 1.
    pub blend: f32,
}

impl Turns {
    /// The yaw to show between `before` and `now` (the last two steps' yaw).
    pub fn yaw(&self, before: f32, now: f32) -> f32 {
        let from = before + self.stepped[0];
        from + (now - from) * self.blend + self.pending[0]
    }

    /// The pitch to show, kept within `limits`.
    pub fn pitch(&self, before: f32, now: f32, [lo, hi]: [f32; 2]) -> f32 {
        let from = (before + self.stepped[1]).clamp(lo, hi);
        (from + (now - from) * self.blend + self.pending[1]).clamp(lo, hi)
    }

    /// The live camera's view between its last two steps; turned by the
    /// mouse as it moves when the camera follows turns and isn't switching.
    pub fn pose(&self, cameras: &Cameras, limits: [f32; 2]) -> Pose {
        let (before, now) = (&cameras.before, &cameras.now);
        let mut pose = Pose::blend(before, now, self.blend);
        if cameras.turns_with_mouse() {
            pose.yaw = self.yaw(before.yaw, now.yaw);
            if cameras.live().mode != CameraMode::TopDown {
                pose.pitch = self.pitch(before.pitch, now.pitch, limits);
            }
        }
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumel::control::{milli_degrees_to_radians, Input};

    #[test]
    fn counts_turn_by_the_sensitivity_and_keep_the_fractions() {
        let mut look = Look::default();
        let mut input = Input::default();
        let mouse = Mouse { sensitivity: 0.0333, sensitivity_y: 0.0333, ..Mouse::default() };
        for _ in 0..3 {
            look.add(&mut input, (1, 1), mouse);
        }
        // 3 x 33.3 thousandths: 99.9 in all, given as whole ones (33 + 34 + 33 = 100 or 99).
        assert!((input.turn[0] - 100).abs() <= 1 && input.turn[1] < 0, "{:?}", input.turn);
        let mut inverted = Input::default();
        let flipped = Mouse { sensitivity: 0.5, sensitivity_y: 0.25, invert_x: true, invert_y: true };
        Look::default().add(&mut inverted, (4, 10), flipped);
        assert_eq!(inverted.turn, [-2000, 2500], "right turns left, down looks up, each at its own rate");
    }

    #[test]
    fn the_default_sensitivity_turns_like_the_old_drag() {
        let mut input = Input::default();
        Look::default().add(&mut input, (100, 0), Mouse::default());
        // The window always turned 0.005 radians a pixel: 100 pixels, 0.5 radians.
        assert!((milli_degrees_to_radians(input.turn[0]) - 0.5).abs() < 1e-4, "{:?}", input.turn);
    }

    #[test]
    fn a_frame_shows_the_mouse_turn_at_once_and_the_keys_blended() {
        // The last step turned 0.3 with the mouse and 0.1 with the keys; 0.05 more is waiting.
        let turns = Turns { stepped: [0.3, 0.0], pending: [0.05, 0.0], blend: 0.0 };
        assert!((turns.yaw(1.0, 1.4) - 1.35).abs() < 1e-6, "the mouse's part at once");
        let end = Turns { blend: 1.0, pending: [0.0; 2], ..turns };
        assert!((end.yaw(1.0, 1.4) - 1.4).abs() < 1e-6, "the step's own yaw at the end");
        let up = Turns { stepped: [0.0, 0.2], pending: [0.0, 0.5], blend: 0.5 };
        assert_eq!(up.pitch(1.3, 1.5, [-1.5, 1.5]), 1.5, "never past the limit");
    }
}
