//! The player as the scene sets it. Its `player-*` properties (how it
//! walks, jumps, flies and turns, its body's size, where it falls out, its
//! color) are scene properties ([`SceneValue`], `scene_props.rs`); this file
//! maps them onto the [`WalkSettings`] the player moves by, and hands those
//! over before each step ([`Game::drive_player`]), so a line, `set scene`,
//! a blend, a track or a script changes the very next step. A new eye height
//! while walking keeps the feet where they are (a crouch lowers the eyes,
//! not lifts the feet).
//!
//! `set player` and `add player` (`control::player_command`) move, turn and
//! launch the player, switch walking and flying and move its start (where a
//! kill or a fall sends it). The game has no player of its own, so commands
//! wait in a queue: those from binds and UI buttons are done before the
//! player moves, those from rules, touches and scripts at the end of the
//! world's step (after a kill, so a checkpoint set by the killing touch
//! counts from the next one). A teleport makes cameras cut, and `play`'s
//! motion check skips it, as for a kill.

use super::Game;
use crate::camera::Camera;
use crate::control::command::{Command, PlayerSet, PlayerValue, SceneValue, Value};
use crate::control::walk::WalkSettings;
use crate::control::{Mode, Player, MAX_PITCH};
use crate::math::Vec3;

/// The number of `feel` a `player-*` number property is, in file units
/// (`None`: the key turn speed, which the player keeps in radians, or the color).
fn field(p: SceneValue, feel: &mut WalkSettings) -> Option<&mut f32> {
    use SceneValue::*;
    Some(match p {
        PlayerWalkSpeed => &mut feel.walk_speed,
        PlayerRunSpeed => &mut feel.run_speed,
        PlayerJumpHeight => &mut feel.jump_height,
        PlayerJumpTime => &mut feel.time_to_top,
        PlayerFallGravity => &mut feel.fall_gravity,
        PlayerJumpCut => &mut feel.cut_gravity,
        PlayerGroundAccel => &mut feel.ground_acceleration,
        PlayerGroundDecel => &mut feel.ground_deceleration,
        PlayerAirAccel => &mut feel.air_acceleration,
        PlayerAirDecel => &mut feel.air_deceleration,
        PlayerCoyoteTime => &mut feel.coyote_time,
        PlayerJumpBuffer => &mut feel.jump_buffer,
        PlayerStepUp => &mut feel.step_up,
        PlayerSlopeLimit => &mut feel.slope_limit,
        PlayerFlySpeed => &mut feel.fly_speed,
        PlayerFlyFastSpeed => &mut feel.fly_fast_speed,
        PlayerHeight => &mut feel.height,
        PlayerRadius => &mut feel.radius,
        PlayerEyeHeight => &mut feel.eye_height,
        PlayerFallLimit => &mut feel.fall_limit,
        _ => return None,
    })
}

/// A `player-*` property's value when nothing set it: today's constants.
pub(super) fn default_value(p: SceneValue) -> Value {
    let mut feel = WalkSettings::default();
    let n = match p {
        SceneValue::PlayerColor => {
            let c = super::body::COLOR;
            return Value::numbers(&[c.x, c.y, c.z]);
        }
        SceneValue::PlayerKeyTurnSpeed => feel.turn_speed.to_degrees(),
        _ => *field(p, &mut feel).expect("a player number"),
    };
    Value::numbers(&[n])
}

/// Puts a `player-*` number `n` (file units) into `feel`.
pub(super) fn put(p: SceneValue, n: f32, feel: &mut WalkSettings) {
    match field(p, feel) {
        Some(f) => *f = n,
        None => feel.turn_speed = n.to_radians(),
    }
}

/// Degrees as written to radians, as a start line reads them.
fn radians(degrees: f32) -> f32 {
    (degrees as f64).to_radians() as f32
}

impl Game {
    /// Before the player moves in a step: hands it the scene's `player-*`
    /// numbers (a walking body whose eye height changed keeps its feet; the
    /// first time, the eyes stay at the start line, as a respawn puts them),
    /// then does the `set player` and `add player` commands asked for since.
    pub fn drive_player(&mut self, player: &mut Player) {
        self.player_sent = false;
        let feel = self.scene_props.feel;
        if player.feel != feel {
            let walking = player.mode == Mode::Walk && self.feel_given;
            if walking && player.feel.eye_height != feel.eye_height {
                let up = Vec3::new(0.0, feel.eye_height - player.feel.eye_height, 0.0);
                player.camera.position += up;
                player.walker.safe = player.walker.safe.map(|s| s + up);
            }
            player.feel = feel;
        }
        self.feel_given = true;
        self.answer_player(player);
    }

    /// Does the `set player` and `add player` commands asked for, in order
    /// (before the player moves, and at the end of the world's step).
    pub(super) fn answer_player(&mut self, player: &mut Player) {
        for command in std::mem::take(&mut self.player_asks) {
            let (prop, value, add) = match command {
                Command::SetPlayer { prop, value } => (prop, value, false),
                Command::AddPlayer { prop, amount } => (prop, PlayerSet::Numbers(amount), true),
                _ => continue,
            };
            let n = match value {
                PlayerSet::Numbers(n) => n,
                PlayerSet::Mode(m) => {
                    player.set_mode(m);
                    continue;
                }
                PlayerSet::Here => {
                    self.start = player.camera;
                    continue;
                }
            };
            let v = Vec3::new(n[0], n[1], n[2]);
            let c = &mut player.camera;
            match prop {
                PlayerValue::At => {
                    c.position = if add { c.position + v } else { v };
                    // Somewhere else: nothing under it yet, no safe place behind it.
                    let w = &mut player.walker;
                    (w.on_ground, w.motion.coyote) = (false, 0);
                    w.forget_world();
                    self.player_sent = true;
                }
                PlayerValue::Turn => {
                    let (yaw, pitch) = (radians(n[0]), radians(n[1]));
                    (c.yaw, c.pitch) = if add { (c.yaw + yaw, c.pitch + pitch) } else { (yaw, pitch) };
                    let [lo, hi] = player.pitch_limits;
                    c.pitch = c.pitch.clamp(lo.max(-MAX_PITCH), hi.min(MAX_PITCH));
                }
                PlayerValue::Velocity => {
                    let m = &mut player.walker.motion;
                    m.velocity = if add { m.velocity + v } else { v };
                    // Going up leaves the ground (a standing body has no fall speed).
                    if m.velocity.y > 0.0 {
                        (m.coyote, player.walker.on_ground, player.walker.standing_on) = (0, false, None);
                    }
                }
                PlayerValue::Start => {
                    let (yaw, pitch) = (radians(n[3]), radians(n[4]));
                    self.start = Camera { position: v, yaw, pitch, ..self.start };
                }
                PlayerValue::Mode => {}
            }
        }
    }

    /// Whether a `set player at` moved the player somewhere else in this step
    /// (a teleport: views cut to it instead of sliding there).
    pub fn player_sent(&self) -> bool {
        self.player_sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_properties_default_to_the_constants_and_set_their_numbers() {
        let mut feel = WalkSettings::default();
        for p in SceneValue::ALL.into_iter().filter(|p| p.name().starts_with("player-")) {
            let Value::Numbers(n) = default_value(p) else { panic!("{}", p.name()) };
            assert!(p.check(&default_value(p)).is_none(), "{} default in range", p.name());
            if p != SceneValue::PlayerColor {
                put(p, n[0], &mut feel);
            }
        }
        // Read back in file units and put again: the very same settings (turn speed within rounding).
        let defaults = WalkSettings::default();
        assert!((feel.turn_speed - defaults.turn_speed).abs() < 1e-6);
        assert_eq!(WalkSettings { turn_speed: defaults.turn_speed, ..feel }, defaults);
        put(SceneValue::PlayerJumpHeight, 3.0, &mut feel);
        put(SceneValue::PlayerKeyTurnSpeed, 180.0, &mut feel);
        assert_eq!((feel.jump_height, feel.turn_speed), (3.0, std::f32::consts::PI));
    }
}
