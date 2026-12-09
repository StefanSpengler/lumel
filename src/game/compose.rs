//! Screen composition: where on the picture a camera keeps what it looks
//! at (a rotation composer). The look point (an orbit's pivot, a fixed
//! camera's look point) plus `look-offset` (right, up, back of the view's
//! yaw) goes to `screen X Y`; while it stays within `dead-zone W H` of that
//! point the view holds still, within `soft-zone W H` it turns back towards
//! the dead zone's edge with the `smooth-turn` half-life (0: at once), and
//! it never leaves the soft zone. The camera's own `rotate` turns it on.
//!
//! Screen sizes are fractions of the picture's height from its centre, for
//! both axes (the field of view is vertical and pictures widen with the
//! window, Hor+), so the same step gives the same view at any window size;
//! +X is right, +Y up. Only the view turns: the camera stays where it is.
//! A camera whose composition lines are all at their defaults is not
//! touched (its bits stay); a camera at its own look point (first person,
//! a riding camera looking ahead) has nothing to compose.

use super::view::{short_turn, Pose};
use crate::control::STEP;
use crate::math::Vec3;
use crate::scene_file::{Rig, Tuning};

/// Whether `t` asks for any composition (else the view is left exactly as it was).
pub fn composes(t: &Tuning) -> bool {
    t.screen != [0.0; 2] || t.dead_zone != [0.0; 2] || t.soft_zone != [1.0; 2] || t.look_offset != Vec3::ZERO
}

/// `pose` turned so its look point sits where the rig's composition says;
/// `aim` keeps the view's yaw and pitch from step to step (`None` or
/// `fresh`: it starts composed).
pub fn frame(aim: &mut Option<[f32; 2]>, fresh: bool, pose: Pose, rig: &Rig) -> Pose {
    let t = &rig.tune;
    let from = Pose { rotate: Vec3::ZERO, ..pose }.camera().position;
    let (sy, cy) = pose.yaw.sin_cos();
    let o = t.look_offset;
    let target = pose.pivot + Vec3::new(cy, 0.0, sy) * o.x + Vec3::UP * o.y + Vec3::new(-sy, 0.0, cy) * o.z;
    if (target - from).length() < 1e-4 {
        *aim = None;
        return pose;
    }
    let probe = crate::camera::Camera::new(from).looking_at(target);
    let (yaw, pitch) = (probe.yaw, probe.pitch);
    let scale = 2.0 * (pose.fov * 0.5).tan();
    // Where a view of yaw `v` and pitch `p` shows the target, in heights from the centre (behind: far off).
    let show = |[v, p]: [f32; 2]| {
        let ((sd, cd), (sp, cp), (sq, cq)) = (short_turn(v, yaw).sin_cos(), p.sin_cos(), pitch.sin_cos());
        let depth = (cp * cq * cd + sp * sq).max(1e-3);
        [cq * sd / depth / scale, (cp * sq - sp * cq * cd) / depth / scale]
    };
    let (now, goal) = match *aim {
        Some(was) if !fresh => {
            let at = show(was);
            let keep = if t.smooth_turn > 0.0 { 0.5f32.powf(STEP / t.smooth_turn) } else { 0.0 };
            let goal: [f32; 2] = std::array::from_fn(|axis| {
                let (aim, dead) = (t.screen[axis], t.dead_zone[axis] * 0.5);
                let soft = (t.soft_zone[axis] * 0.5).max(dead);
                let off = at[axis] - aim;
                if off.abs() <= dead {
                    return at[axis];
                }
                // Past the soft zone: back to its edge at once; then towards the dead zone's edge, eased.
                let edge = aim + dead * off.signum();
                edge + (aim + off.clamp(-soft, soft) - edge) * keep
            });
            (was, goal)
        }
        // Starting: composed at once, from the angles' first guess.
        _ => ([yaw - (t.screen[0] * scale).atan(), pitch - (t.screen[1] * scale).atan()], t.screen),
    };
    // Turn the view until the target shows at `goal`: each round removes most of the error.
    let mut out = now;
    for _ in 0..4 {
        let at = show(out);
        out[0] += ((at[0] - goal[0]) * scale).atan();
        out[1] += ((at[1] - goal[1]) * scale).atan();
    }
    *aim = Some(out);
    let rotate =
        Vec3::new(short_turn(pose.yaw, out[0]) + pose.rotate.x, out[1] - pose.pitch + pose.rotate.y, pose.rotate.z);
    Pose { rotate, ..pose }
}
