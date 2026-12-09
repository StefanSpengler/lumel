//! Yaw limits for cameras the player turns (first person, orbit,
//! top-down). `yaw [START] MIN MAX` keeps the player's yaw between MIN and
//! MAX degrees and sets START on going live. Turning back to the front after
//! a rest is no camera line: a game builds it from `idle_time()`,
//! `player_turn()` and `set player turn YAW PITCH SECONDS EASE`
//! (`scenes/scripts/recenter.script`).
//!
//! The yaw is the player's own: with `turn-with on` behind an object it is
//! already relative to the object's heading (a car's mirror view, a turret
//! seat), otherwise it is the world's (0 looks down -Z). The limit runs in the
//! camera step from step state only, so replays hold; the view between
//! steps stops showing the mouse's turn ahead while the yaw is held at a
//! limit (`Cameras::turns_with_mouse`), so pushing against it never jitters.

use super::view::short_turn;
use super::Cameras;
use crate::control::Player;
use std::f32::consts::PI;

/// What the camera step keeps about the player's yaw between steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct YawRest {
    /// The yaw the step before left the player with.
    pub left: f32,
    /// The yaw was held at a limit this step.
    pub held: bool,
}

/// Whether `[min, max]` limits anything (the full circle doesn't).
pub fn limits(range: [f32; 2]) -> bool {
    range[0] > -PI + 1e-5 || range[1] < PI - 1e-5
}

impl Cameras {
    /// Keeps the player's yaw within the live camera's limits (see the module doc).
    pub(super) fn hold_yaw(&mut self, player: &mut Player) {
        let rig = &self.setup.rigs[self.live_index()];
        let t = &rig.tune;
        if !rig.mode.follows_turns() || !limits(t.yaw) {
            self.rest = None;
            return;
        }
        let mut yaw = player.camera.yaw;
        // From where the step before left it (inside the limits), by the whole turn since:
        // a turn past half a circle in one step still stops at the near limit.
        let at = match self.rest {
            Some(r) => short_turn(0.0, r.left) + (yaw - r.left),
            None => short_turn(0.0, yaw),
        };
        let inside = at.clamp(t.yaw[0], t.yaw[1]);
        let held = inside != at;
        yaw += inside - at;
        player.camera.yaw = yaw;
        self.rest = Some(YawRest { left: yaw, held });
    }

    /// The live camera sets its start yaw, if it has one.
    pub(super) fn start_yaw(&mut self, player: &mut Player) {
        self.rest = None;
        if let Some(start) = self.setup.rigs[self.live_index()].tune.yaw_start {
            player.camera.yaw = start;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_less_than_the_full_circle_limits() {
        assert!(!limits([-PI, PI]));
        assert!(limits([-PI, 1.0]) && limits([-1.0, PI]));
    }
}
