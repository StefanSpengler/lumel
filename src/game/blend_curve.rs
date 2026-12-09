//! How a switch between two cameras moves: its curve (`blend FROM TO
//! SECONDS CURVE`: cut, linear, in, out, in-out or smooth, the default and
//! what blends always did) with the arriving camera's `blend-exp` for in,
//! out and in-out, and the space it blends in (the arriving camera's
//! `blend-space`): `orbit` swings around the pivots (what blends always
//! did: into a room through its door, not through the wall), `straight`
//! moves the camera along the line between the two and turns its view the
//! short way, `cylinder` swings round the pivots level, keeping height and
//! distance apart (no dip or rise through a pitch change). Pure maths.

use super::view::{short_turn, Pose};
use crate::math::Vec3;
use crate::scene_file::{BlendCurve, BlendSpace};

/// How far along a blend is at `u` of its time (0 to 1; 0 and 1 exactly).
pub fn eased(curve: BlendCurve, exp: f32, u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    match curve {
        BlendCurve::Cut => 1.0,
        BlendCurve::Linear => u,
        BlendCurve::Smooth => super::view::ease(u),
        BlendCurve::In => u.powf(exp),
        BlendCurve::Out => 1.0 - (1.0 - u).powf(exp),
        BlendCurve::InOut if u < 0.5 => 0.5 * (2.0 * u).powf(exp),
        BlendCurve::InOut => 1.0 - 0.5 * (2.0 - 2.0 * u).powf(exp),
    }
}

/// `t` of the way from `a` to `b` in `space` (`orbit` is [`Pose::blend`] exactly).
pub fn mix(space: BlendSpace, a: &Pose, b: &Pose, t: f32) -> Pose {
    if space == BlendSpace::Orbit || t <= 0.0 || t >= 1.0 {
        return match t {
            t if t >= 1.0 => *b,
            t if t <= 0.0 => *a,
            _ => Pose::blend(a, b, t),
        };
    }
    // Shake goes on after the blend (`Cameras::step`): blend the calm views.
    let calm = |p: &Pose| Pose { shake: Vec3::ZERO, jolt: Vec3::ZERO, ..*p }.camera();
    let (va, vb) = (calm(a), calm(b));
    let (from, to) = (va.position, vb.position);
    let at = match space {
        BlendSpace::Cylinder => {
            let pivot = a.pivot.lerp(b.pivot, t);
            let (oa, ob) = (from - a.pivot, to - b.pivot);
            let (ra, rb) = (oa.x.hypot(oa.z), ob.x.hypot(ob.z));
            let (aa, ab) = (oa.x.atan2(oa.z), ob.x.atan2(ob.z));
            let angle = aa + short_turn(aa, ab) * t;
            let r = ra + (rb - ra) * t;
            pivot + Vec3::new(angle.sin() * r, oa.y + (ob.y - oa.y) * t, angle.cos() * r)
        }
        _ => from.lerp(to, t),
    };
    let yaw = va.yaw + short_turn(va.yaw, vb.yaw) * t;
    let pitch = va.pitch + (vb.pitch - va.pitch) * t;
    let roll = va.roll + (vb.roll - va.roll) * t;
    let fov = a.fov + (b.fov - a.fov) * t;
    Pose { rotate: Vec3::new(0.0, 0.0, roll), ..Pose::at(at, yaw, pitch, fov) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_curve_starts_at_0_ends_at_1_and_smooth_is_the_old_ease() {
        for curve in BlendCurve::ALL.into_iter().filter(|c| *c != BlendCurve::Cut) {
            assert_eq!((eased(curve, 2.0, 0.0), eased(curve, 2.0, 1.0)), (0.0, 1.0), "{curve:?}");
        }
        assert_eq!(eased(BlendCurve::Cut, 2.0, 0.0), 1.0, "a cut is there at once");
        assert_eq!(eased(BlendCurve::Smooth, 2.0, 0.3), super::super::view::ease(0.3));
        assert!(eased(BlendCurve::In, 3.0, 0.5) < eased(BlendCurve::In, 2.0, 0.5), "a higher exp starts slower");
        assert!(eased(BlendCurve::Out, 2.0, 0.5) > 0.7 && (eased(BlendCurve::InOut, 2.0, 0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn straight_goes_along_the_line_and_cylinder_keeps_level() {
        let a = Pose { distance: 4.0, ..Pose::at(Vec3::new(0.0, 1.0, 0.0), 0.0, -0.5, 1.0) };
        let b = Pose { distance: 4.0, ..Pose::at(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::PI, -0.5, 1.0) };
        let (ca, cb) = (a.camera().position, b.camera().position);
        let mid = mix(BlendSpace::Straight, &a, &b, 0.5).camera().position;
        assert!((mid - ca.lerp(cb, 0.5)).length() < 1e-4, "half way along the line: {mid:?}");
        let round = mix(BlendSpace::Cylinder, &a, &b, 0.5).camera().position;
        let level = (round - Vec3::new(0.0, 1.0, 0.0)).x.hypot((round - Vec3::new(0.0, 1.0, 0.0)).z);
        assert!((round.y - ca.y).abs() < 1e-4 && (level - ca.x.hypot(ca.z)).abs() < 1e-3, "{round:?}");
        assert_eq!(mix(BlendSpace::Orbit, &a, &b, 0.4), Pose::blend(&a, &b, 0.4));
        assert_eq!(mix(BlendSpace::Straight, &a, &b, 1.0), b);
    }
}
