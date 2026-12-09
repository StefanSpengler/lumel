//! A camera's building blocks with their defaults ([`Tuning`]): how it
//! moves, frames, shakes and sees, beyond where it is. Each field is one
//! `RigValue` (`control/rig_value.rs`, the one list of their names, ranges
//! and meanings); the defaults live here, one line each with its reason,
//! and every default leaves the camera exactly as it was without the line.

use super::{BlendSpace, PathFollow};
use crate::math::Vec3;

/// Degrees to radians through f64, as scene files read them, so a value reads back as written.
pub fn radians(degrees: f32) -> f32 {
    (degrees as f64).to_radians() as f32
}

/// Radians to degrees through f64 (the other way of [`radians`]).
pub fn degrees(radians: f32) -> f32 {
    (radians as f64).to_degrees() as f32
}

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
    /// 0 to 1: how shaken it is now; anything adds to it, it falls by `trauma_decay` a second.
    pub trauma: f32,
    pub trauma_decay: f32,
    /// The shake is `trauma ^ trauma_power`.
    pub trauma_power: f32,
    /// The largest shake turn: yaw, pitch, roll (radians).
    pub shake_angles: Vec3,
    /// The largest shake move: right, up, back (metres).
    pub shake_offset: Vec3,
    /// How fast the shake's noise changes, a second.
    pub shake_frequency: f32,
    /// 0 to 1: a shake always there (hand-held), added to the trauma's.
    pub noise_level: f32,
    /// The lowest and highest yaw the player can turn to (radians; relative to
    /// the target's heading with turn-with); the full circle limits nothing.
    pub yaw: [f32; 2],
    /// The yaw it sets on going live and recentres to, if any.
    pub yaw_start: Option<f32>,
    /// Seconds without turning before the yaw recentres, and its half-life (0 0: never).
    pub recenter: [f32; 2],
    /// The power of an `in`, `out` or `in-out` blend into this camera.
    pub blend_exp: f32,
    /// What a blend into this camera moves through.
    pub blend_space: BlendSpace,
    /// 0 to 1: how much the mouse slows as the fov narrows below `fov_base`.
    pub fov_scale: f32,
    /// The camera's fov as its file has it (radians), what `fov_scale` compares with; no line of its own.
    pub fov_base: f32,
    /// The path (a `path` block's name) a fixed camera rides, if any.
    pub path: Option<String>,
    /// Metres from the path's start.
    pub path_at: f32,
    /// Who moves it along the path.
    pub path_follow: PathFollow,
    /// Metres a second with `path_follow` speed (negative goes back).
    pub path_speed: f32,
    /// The objects framed together, as written (`cart, post 1`); `None`: no group.
    pub group: Option<String>,
    /// The weights of the group's first four members (the rest weigh 1).
    pub group_weights: [f32; 4],
    /// The share of the picture's height the group fills.
    pub framing_size: f32,
    /// How the camera keeps the group at that size.
    pub framing_adjust: FramingAdjust,
    /// The nearest and farthest the dolly goes, metres.
    pub dolly_range: [f32; 2],
    /// The narrowest and widest fov framing uses (radians).
    pub fov_range: [f32; 2],
    /// The fov is the picture's width's angle, not its height's.
    pub fit_width: bool,
    /// The picture's middle moved right and up, shares of its width and height.
    pub lens_shift: [f32; 2],
    /// Millimetres; above 0 it sets the fov with `sensor` (fov = 2 atan(sensor / (2 focal))).
    pub focal_length: f32,
    /// The sensor's width and height, millimetres.
    pub sensor: [f32; 2],
}

/// How a group camera keeps its group at `framing-size` (`game::group`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramingAdjust {
    /// Moves in and out along its view.
    Dolly,
    /// Narrows and widens its fov.
    Fov,
    /// Moves first, within its range; the fov makes up the rest.
    DollyFov,
}

impl FramingAdjust {
    pub const ALL: [FramingAdjust; 3] = [FramingAdjust::Dolly, FramingAdjust::Fov, FramingAdjust::DollyFov];
    /// The words, in [`FramingAdjust::ALL`] order.
    pub const WORDS: [&'static str; 3] = ["dolly", "fov", "dolly-fov"];

    pub fn name(self) -> &'static str {
        FramingAdjust::WORDS[self as usize]
    }

    pub fn from_name(word: &str) -> Option<FramingAdjust> {
        FramingAdjust::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(word))
    }
}

impl Tuning {
    /// The group's member names, in order (none without a group line).
    pub fn members(&self) -> impl Iterator<Item = &str> {
        self.group.iter().flat_map(|g| members_of(g))
    }
}

/// The names in a group line's text (`cart, post 1`), split by commas.
pub fn members_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|n| !n.is_empty())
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
            // Calm: nothing shakes until a game adds trauma.
            trauma: 0.0,
            // A full shake dies down in one second (Eiserloh's talk: about a second reads as a hit).
            trauma_decay: 1.0,
            // Squared (Eiserloh, Bevy, a Godot add-on): small hits stay small, big ones grow fast.
            trauma_power: 2.0,
            // A few degrees, roll the most: enough to feel at full trauma without losing the aim.
            shake_angles: Vec3::new(radians(3.0), radians(3.0), radians(5.0)),
            // Rotation only: moving the camera can push it into walls it was kept out of.
            shake_offset: Vec3::ZERO,
            // A brisk shake, well under the 30 Hz a 60-step world can show without aliasing.
            shake_frequency: 12.0,
            // No hand-held drift unless asked for.
            noise_level: 0.0,
            // The full circle: the player turns anywhere, as always.
            yaw: [radians(-180.0), radians(180.0)],
            // No start: the yaw stays where the player had it.
            yaw_start: None,
            // Off: the view stays where the player left it.
            recenter: [0.0; 2],
            // Quadratic, the usual ease in and out.
            blend_exp: 2.0,
            // Swinging around the pivots: what blends always did (into a room through its door).
            blend_space: BlendSpace::Orbit,
            // Off: no acceleration or scaling a player didn't ask for (the research found no proof either way).
            fov_scale: 0.0,
            // The default fov; a camera's own replaces it (`rig.rs`).
            fov_base: radians(60.0),
            // None: a fixed camera stands at its at line.
            path: None,
            // The path's start.
            path_at: 0.0,
            // Moved only when a game moves it: a path camera does nothing unasked.
            path_follow: PathFollow::None,
            // A walking pace, for a camera told to follow at speed without a speed.
            path_speed: 1.0,
            // No group: the camera frames its own target.
            group: None,
            // Every member counts the same.
            group_weights: [1.0; 4],
            // Cinemachine's default: room around the group without losing it.
            framing_size: 0.8,
            // Moving keeps perspective the same; zooming flattens it, so only when asked.
            framing_adjust: FramingAdjust::Dolly,
            // From close up to across a big arena.
            dolly_range: [1.0, 100.0],
            // A wide-angle to a long lens, past where pictures distort or flatten badly.
            fov_range: [radians(10.0), radians(90.0)],
            // Vertical: what fov always meant, and what keeps a wide window from cutting the top off.
            fit_width: false,
            // Centred.
            lens_shift: [0.0; 2],
            // Off: the fov line decides.
            focal_length: 0.0,
            // Full frame 35 mm, the sensor focal lengths are usually quoted for.
            sensor: [36.0, 24.0],
        }
    }
}
