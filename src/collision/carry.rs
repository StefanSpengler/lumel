//! Riding a platform: where a point on a moving or spinning object goes
//! between two times. The point keeps its place in the object's own frame,
//! so standing on a platform for any number of steps never drifts against it.

use crate::math::{Mat4, Vec3};
use crate::scene::Object;

/// How a platform carries what stands on it over one step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Carry {
    /// How far the point moved.
    pub moved: Vec3,
    /// How far it turned about the vertical, in radians (the player's yaw turns with it).
    pub yaw: f32,
}

/// The turn of `object` at `time`, as its three axes.
fn axes(object: &Object, time: f32) -> [Vec3; 3] {
    let r = object.rotation + object.spin * time;
    let turn = Mat4::rotation_y(r.y) * Mat4::rotation_x(r.x) * Mat4::rotation_z(r.z);
    [0, 1, 2].map(|c| Vec3::new(turn.m[0][c], turn.m[1][c], turn.m[2][c]))
}

/// How `object` carries `point` from time `from` to time `to`: moved with
/// its slide, and turned about its centre with its spin.
pub fn carry(object: &Object, point: Vec3, from: f32, to: f32) -> Carry {
    let (was, now) = (axes(object, from), axes(object, to));
    let q = point - object.position_at(from);
    let local = Vec3::new(q.dot(was[0]), q.dot(was[1]), q.dot(was[2]));
    let there = object.position_at(to) + now[0] * local.x + now[1] * local.y + now[2] * local.z;
    Carry { moved: there - point, yaw: object.spin.y * (to - from) }
}
