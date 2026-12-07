//! 3D sound: how loud a voice is in each ear, from where it is and where the
//! listener stands and looks. Clamped inverse distance for the falloff, and
//! a constant-power pan (cos/sin of the angle, so left^2 + right^2 stays 1
//! and a sound crossing the middle doesn't dip or bulge; the middle is -3 dB
//! in each ear). Doppler and occlusion are not done yet; [`Spatial::rate`]
//! is their slot (a pitch change) and they would also scale the gains.

use super::event::{Distance, Listener};
use super::maths;
use crate::math::Vec3;

/// The result for one voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    pub left: f32,
    pub right: f32,
    /// Playback rate change: always 1 until doppler.
    pub rate: f32,
}

/// The distance falloff alone (1 = full volume).
pub fn falloff(d: &Distance, distance: f32) -> f32 {
    let reference = d.reference.max(0.001);
    let max = d.max.max(reference);
    let clamped = distance.clamp(reference, max);
    reference / (reference + d.rolloff.max(0.0) * (clamped - reference))
}

/// Gains for a sound at `position`.
pub fn spatial(listener: &Listener, position: Vec3, d: &Distance) -> Spatial {
    let to = position - listener.position;
    let distance = to.length();
    let right = listener.forward.cross(listener.up);
    let across = if distance > 1e-6 && right.length() > 1e-6 { to.dot(right.normalize()) / distance } else { 0.0 };
    let across = if across.is_finite() { across.clamp(-1.0, 1.0) } else { 0.0 };
    let gain = if distance.is_finite() { falloff(d, distance) } else { 0.0 };
    let angle = (across as f64 + 1.0) * std::f64::consts::FRAC_PI_4; // 0 = left, pi/2 = right
    Spatial { left: gain * maths::cos(angle) as f32, right: gain * maths::sin(angle) as f32, rate: 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falloff_is_clamped_inverse_distance() {
        let d = Distance { reference: 2.0, max: 20.0, rolloff: 1.0 };
        assert_eq!(falloff(&d, 0.5), 1.0);
        assert_eq!(falloff(&d, 2.0), 1.0);
        assert_eq!(falloff(&d, 4.0), 0.5);
        assert_eq!(falloff(&d, 20.0), 0.1);
        assert_eq!(falloff(&d, 500.0), 0.1);
        let steep = Distance { rolloff: 2.0, ..d };
        assert_eq!(falloff(&steep, 4.0), 2.0 / 6.0);
    }

    #[test]
    fn pan_follows_where_the_listener_looks() {
        let d = Distance { reference: 1.0, max: 100.0, rolloff: 1.0 };
        let l = Listener::default(); // at the origin looking down -Z: +X is right
        let right = spatial(&l, Vec3::new(1.0, 0.0, 0.0), &d);
        assert!(right.left.abs() < 1e-7 && (right.right - 1.0).abs() < 1e-7, "{right:?}");
        let ahead = spatial(&l, Vec3::new(0.0, 0.0, -1.0), &d);
        assert!((ahead.left - ahead.right).abs() < 1e-7);
        assert!((ahead.left * ahead.left + ahead.right * ahead.right - 1.0).abs() < 1e-6);
        // Turned around (looking down +Z), the same sound is on the left.
        let turned = Listener { forward: Vec3::new(0.0, 0.0, 1.0), ..l };
        let left = spatial(&turned, Vec3::new(3.0, 0.0, 0.0), &d);
        assert!((left.left - 1.0 / 3.0).abs() < 1e-6 && left.right.abs() < 1e-7, "{left:?}");
        // On top of the listener: the middle, full volume.
        let on = spatial(&l, Vec3::ZERO, &d);
        assert_eq!((on.left, on.right), (on.right, on.left));
        assert!(spatial(&l, Vec3::new(f32::NAN, 0.0, 0.0), &d).left == 0.0);
    }
}
