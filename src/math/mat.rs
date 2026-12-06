//! 3x3 and 4x4 matrices: transforms, projections and the normal matrix.

use super::{Vec3, Vec4};
use std::ops::Mul;

/// 3x3 matrix. Used to turn surface normals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3 {
    pub m: [[f32; 3]; 3],
}

impl Mat3 {
    pub fn mul_vec(&self, v: Vec3) -> Vec3 {
        let m = &self.m;
        Vec3::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z,
        )
    }
}

/// 4x4 matrix, row-major, multiplies column vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    pub m: [[f32; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 =
        Mat4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };

    pub fn translation(t: Vec3) -> Mat4 {
        Mat4 { m: [[1.0, 0.0, 0.0, t.x], [0.0, 1.0, 0.0, t.y], [0.0, 0.0, 1.0, t.z], [0.0, 0.0, 0.0, 1.0]] }
    }

    pub fn scale(s: Vec3) -> Mat4 {
        Mat4 { m: [[s.x, 0.0, 0.0, 0.0], [0.0, s.y, 0.0, 0.0], [0.0, 0.0, s.z, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    pub fn rotation_x(a: f32) -> Mat4 {
        let (s, c) = a.sin_cos();
        Mat4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    pub fn rotation_y(a: f32) -> Mat4 {
        let (s, c) = a.sin_cos();
        Mat4 { m: [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    pub fn rotation_z(a: f32) -> Mat4 {
        let (s, c) = a.sin_cos();
        Mat4 { m: [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    /// Perspective projection. Points between `near` and `far` get clip-space z in -w..w.
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / (fov_y * 0.5).tan();
        let (a, b) = ((far + near) / (near - far), 2.0 * far * near / (near - far));
        Mat4 { m: [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, a, b], [0.0, 0.0, -1.0, 0.0]] }
    }

    /// Orthographic projection (parallel rays), used for the sun's shadow map.
    pub fn orthographic(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
        let (w, h, d) = (right - left, top - bottom, far - near);
        Mat4 {
            m: [
                [2.0 / w, 0.0, 0.0, -(right + left) / w],
                [0.0, 2.0 / h, 0.0, -(top + bottom) / h],
                [0.0, 0.0, -2.0 / d, -(far + near) / d],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// View matrix for an eye at `eye` looking at `target`.
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
        let f = (target - eye).normalize();
        let s = f.cross(up).normalize();
        let u = s.cross(f);
        Mat4 {
            m: [
                [s.x, s.y, s.z, -s.dot(eye)],
                [u.x, u.y, u.z, -u.dot(eye)],
                [-f.x, -f.y, -f.z, f.dot(eye)],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    pub fn transform(&self, v: Vec4) -> Vec4 {
        let row = |r: &[f32; 4]| r[0] * v.x + r[1] * v.y + r[2] * v.z + r[3] * v.w;
        Vec4::new(row(&self.m[0]), row(&self.m[1]), row(&self.m[2]), row(&self.m[3]))
    }

    /// Moves a point by an affine matrix (model and view matrices).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        self.transform(Vec4::point(p)).xyz()
    }

    /// Inverse-transpose of the upper 3x3 part. Keeps normals at right angles
    /// to the surface even when an object is stretched unevenly.
    pub fn normal_matrix(&self) -> Mat3 {
        let a = &self.m;
        // Cofactors of the upper 3x3; cofactor / determinant = inverse-transpose.
        let c = [
            [
                a[1][1] * a[2][2] - a[1][2] * a[2][1],
                a[1][2] * a[2][0] - a[1][0] * a[2][2],
                a[1][0] * a[2][1] - a[1][1] * a[2][0],
            ],
            [
                a[0][2] * a[2][1] - a[0][1] * a[2][2],
                a[0][0] * a[2][2] - a[0][2] * a[2][0],
                a[0][1] * a[2][0] - a[0][0] * a[2][1],
            ],
            [
                a[0][1] * a[1][2] - a[0][2] * a[1][1],
                a[0][2] * a[1][0] - a[0][0] * a[1][2],
                a[0][0] * a[1][1] - a[0][1] * a[1][0],
            ],
        ];
        let det = a[0][0] * c[0][0] + a[0][1] * c[0][1] + a[0][2] * c[0][2];
        let inv = if det.abs() > 1e-12 { 1.0 / det } else { 0.0 };
        Mat3 { m: c.map(|row| row.map(|v| v * inv)) }
    }
}

impl Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, o: Mat4) -> Mat4 {
        let m = std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| self.m[r][k] * o.m[k][c]).sum()));
        Mat4 { m }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn identity_does_nothing() {
        let t = Mat4::translation(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(Mat4::IDENTITY * t, t);
        assert_eq!(t * Mat4::IDENTITY, t);
    }

    #[test]
    fn rotation_y_turns_x_into_minus_z() {
        let p = Mat4::rotation_y(std::f32::consts::FRAC_PI_2).transform_point(Vec3::new(1.0, 0.0, 0.0));
        assert!(close(p, Vec3::new(0.0, 0.0, -1.0)), "{p:?}");
    }

    #[test]
    fn look_at_puts_target_straight_ahead() {
        let (eye, target) = (Vec3::new(3.0, 4.0, 5.0), Vec3::new(-1.0, 0.5, 2.0));
        let p = Mat4::look_at(eye, target, Vec3::UP).transform_point(target);
        assert!(close(p, Vec3::new(0.0, 0.0, -(target - eye).length())), "{p:?}");
    }

    #[test]
    fn perspective_maps_near_and_far_to_depth_limits() {
        let p = Mat4::perspective(1.0, 1.5, 0.1, 100.0);
        let near = p.transform(Vec4::new(0.0, 0.0, -0.1, 1.0));
        let far = p.transform(Vec4::new(0.0, 0.0, -100.0, 1.0));
        assert!((near.z / near.w + 1.0).abs() < 1e-4);
        assert!((far.z / far.w - 1.0).abs() < 1e-3);
    }

    #[test]
    fn orthographic_maps_box_corners_to_unit_cube() {
        let p = Mat4::orthographic(-2.0, 2.0, -1.0, 1.0, 0.0, 10.0);
        let corner = p.transform(Vec4::new(2.0, 1.0, -10.0, 1.0));
        assert!(close(corner.xyz(), Vec3::new(1.0, 1.0, 1.0)), "{corner:?}");
    }

    #[test]
    fn normal_matrix_keeps_normals_perpendicular_under_stretch() {
        let m = Mat4::scale(Vec3::new(4.0, 1.0, 1.0)) * Mat4::rotation_z(0.6);
        let (tangent, normal) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, -1.0, 0.0));
        let t2 = m.transform(Vec4::direction(tangent)).xyz();
        let n2 = m.normal_matrix().mul_vec(normal);
        assert!(t2.dot(n2).abs() < 1e-4);
    }
}
