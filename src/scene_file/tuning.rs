//! A camera's building blocks with their defaults ([`Tuning`]): how it
//! moves, frames, shakes and sees, beyond where it is. Each field is one
//! `RigValue` (`control/rig_value.rs`, the one list of their names, ranges
//! and meanings); the defaults live here, one line each with its reason,
//! and every default leaves the camera exactly as it was without the line.

/// The building blocks of one camera. Angles in radians, times in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    /// Half-life of the view's turn following where it should face; 0 turns at once.
    pub smooth_turn: f32,
    /// The farthest the smoothed pivot trails its goal, metres; 0: no limit.
    pub lag_max: f32,
    /// 0 to 1: how much the follow aims ahead by the goal's own speed (Holden's goal velocity).
    pub lead: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            // Off: the view turns with the player at once, as it always has.
            smooth_turn: 0.0,
            // No limit: smoothing alone decides how far it trails.
            lag_max: 0.0,
            // Off: a moving target is trailed (the follow aims at where it is, not where it goes).
            lead: 0.0,
        }
    }
}
