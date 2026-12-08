//! Turns for physics bodies: unit quaternions and 3x3 matrices, with plain
//! arithmetic and square roots only (no sines in the step, so a run gives
//! the same bits on any machine that rounds the same).

use crate::math::Vec3;

/// A unit quaternion: the turn by angle a about unit axis n is
/// (n sin(a/2), cos(a/2)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Quat {
    pub const IDENTITY: Quat = Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };

    /// The turn a level's `turn` line gives (radians about Z, then X, then
    /// Y, as `Object::model_matrix` applies them). Uses sines: for loading,
    /// never inside a step.
    pub fn from_euler(r: Vec3) -> Quat {
        let half = |a: f32| (a * 0.5).sin_cos();
        let ((sx, cx), (sy, cy), (sz, cz)) = (half(r.x), half(r.y), half(r.z));
        let qy = Quat { x: 0.0, y: sy, z: 0.0, w: cy };
        let qx = Quat { x: sx, y: 0.0, z: 0.0, w: cx };
        let qz = Quat { x: 0.0, y: 0.0, z: sz, w: cz };
        (qy * qx * qz).normalized()
    }

    /// Back to the radians [`Quat::from_euler`] takes (X within ±90°, Y and
    /// Z within ±180°). For reading `turn`, never inside a step.
    pub fn to_euler(self) -> Vec3 {
        let [a, b, c] = self.axes();
        Vec3::new((-c.y).clamp(-1.0, 1.0).asin(), c.x.atan2(c.z), a.y.atan2(b.y))
    }

    /// The opposite turn (for a unit quaternion).
    pub fn conjugate(self) -> Quat {
        Quat { x: -self.x, y: -self.y, z: -self.z, w: self.w }
    }

    pub fn normalized(self) -> Quat {
        let len = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if len == 0.0 {
            return Quat::IDENTITY;
        }
        let inv = 1.0 / len;
        Quat { x: self.x * inv, y: self.y * inv, z: self.z * inv, w: self.w * inv }
    }

    /// `v` turned.
    pub fn rotate(self, v: Vec3) -> Vec3 {
        // v + 2 q x (q x v + w v), with q the vector part.
        let q = Vec3::new(self.x, self.y, self.z);
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    /// Turned on by angular velocity `w` (radians a second) for `h` seconds:
    /// q + h/2 (w, 0) q, made unit again. Exact to first order, no sines.
    pub fn integrate(self, w: Vec3, h: f32) -> Quat {
        let spin = Quat { x: w.x, y: w.y, z: w.z, w: 0.0 } * self;
        let k = 0.5 * h;
        Quat { x: self.x + spin.x * k, y: self.y + spin.y * k, z: self.z + spin.z * k, w: self.w + spin.w * k }
            .normalized()
    }

    /// Its matrix's three columns: where the X, Y and Z axes turn to.
    pub fn axes(self) -> [Vec3; 3] {
        let Quat { x, y, z, w } = self;
        [
            Vec3::new(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
            Vec3::new(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
            Vec3::new(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)),
        ]
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }
}

/// `a * b` turns by `b`, then by `a`.
impl std::ops::Mul for Quat {
    type Output = Quat;

    fn mul(self, o: Quat) -> Quat {
        Quat {
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
        }
    }
}

/// A symmetric 3x3 matrix by its rows (a body's inverse inertia in the world).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mat3([Vec3; 3]);

impl Mat3 {
    /// R diag(d) R^T, for R with columns `axes`.
    pub fn turned_diagonal(axes: [Vec3; 3], d: Vec3) -> Mat3 {
        let [a, b, c] = axes;
        let row = |i: usize| {
            let (ai, bi, ci) = (comp(a, i), comp(b, i), comp(c, i));
            Vec3::new(
                ai * d.x * a.x + bi * d.y * b.x + ci * d.z * c.x,
                ai * d.x * a.y + bi * d.y * b.y + ci * d.z * c.y,
                ai * d.x * a.z + bi * d.y * b.z + ci * d.z * c.z,
            )
        };
        Mat3([row(0), row(1), row(2)])
    }

    pub fn mul(&self, v: Vec3) -> Vec3 {
        Vec3::new(self.0[0].dot(v), self.0[1].dot(v), self.0[2].dot(v))
    }
}

/// Component `i` of `v`.
pub fn comp(v: Vec3, i: usize) -> f32 {
    match i {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn turns_match_the_drawn_euler_order() {
        let r = Vec3::new(0.3, -1.1, 2.0);
        let q = Quat::from_euler(r);
        let m = crate::math::Mat4::rotation_y(r.y)
            * crate::math::Mat4::rotation_x(r.x)
            * crate::math::Mat4::rotation_z(r.z);
        let v = Vec3::new(0.2, -0.7, 1.3);
        let want = m.transform_point(v);
        assert!(close(q.rotate(v), want), "{:?} vs {want:?}", q.rotate(v));
        let [x, y, z] = q.axes();
        assert!(close(x * v.x + y * v.y + z * v.z, want));
    }

    #[test]
    fn a_turn_reads_back_as_the_angles_it_was_made_from() {
        for r in [Vec3::new(0.3, -1.1, 2.0), Vec3::new(-1.2, 3.0, -0.4), Vec3::ZERO] {
            assert!(close(Quat::from_euler(r).to_euler(), r), "{r:?}: {:?}", Quat::from_euler(r).to_euler());
        }
    }

    #[test]
    fn integrating_a_spin_turns_about_its_axis_and_stays_unit() {
        // A quarter turn about Y in 240 small steps.
        let mut q = Quat::IDENTITY;
        for _ in 0..240 {
            q = q.integrate(Vec3::new(0.0, std::f32::consts::FRAC_PI_2, 0.0), 1.0 / 240.0);
        }
        let x = q.rotate(Vec3::new(1.0, 0.0, 0.0));
        assert!(close(x, Vec3::new(0.0, 0.0, -1.0)), "{x:?}");
        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        assert!((len - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_turned_diagonal_is_r_d_r_transposed() {
        let q = Quat::from_euler(Vec3::new(0.4, 0.9, -0.2));
        let d = Vec3::new(1.0, 2.0, 3.0);
        let m = Mat3::turned_diagonal(q.axes(), d);
        let v = Vec3::new(0.3, -0.5, 0.8);
        // R D R^T v = turn(D * unturn(v)).
        let want = q.rotate(q.conjugate().rotate(v) * d);
        assert!(close(m.mul(v), want), "{:?} vs {want:?}", m.mul(v));
    }
}
