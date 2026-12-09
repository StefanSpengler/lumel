//! A camera's building blocks with their defaults ([`Tuning`]): how it
//! moves, frames, shakes and sees, beyond where it is. Each field is one
//! `RigValue` (`control/rig_value.rs`, the one list of their names, ranges
//! and meanings); the defaults live here, one line each with its reason,
//! and every default leaves the camera exactly as it was without the line.

use crate::math::Vec3;

/// The building blocks of one camera. Angles in radians, times in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    /// Half-life of the view's turn following where it should face; 0 turns at once.
    pub smooth_turn: f32,
    /// The farthest the smoothed pivot trails its goal, metres; 0: no limit.
    pub lag_max: f32,
    /// 0 to 1: how much the follow aims ahead by the goal's own speed (Holden's goal velocity).
    pub lead: f32,
    /// Where the look point sits on the picture, heights from its centre (+x right, +y up).
    pub screen: [f32; 2],
    /// Width and height around `screen` the look point moves in without the view turning.
    pub dead_zone: [f32; 2],
    /// Width and height the look point never leaves; the view eases back between it and the dead zone.
    pub soft_zone: [f32; 2],
    /// Metres from the look point to what the view composes: right, up, back of its yaw.
    pub look_offset: Vec3,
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
            // The centre: where every camera has always looked.
            screen: [0.0; 2],
            // None: the view follows the look point exactly.
            dead_zone: [0.0; 2],
            // The whole picture: nothing forces the view (with no dead zone it never needs to).
            soft_zone: [1.0; 2],
            // At the look point itself.
            look_offset: Vec3::ZERO,
        }
    }
}
