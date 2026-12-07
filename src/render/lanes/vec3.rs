//! [`Vec3x4`]: four `Vec3`s, one per lane, with the same operations as
//! `Vec3` in the same order, so each lane gets exactly the `Vec3` result.

use super::{Mask4, F4};
use crate::math::Vec3;
use std::ops::{Add, Mul, Neg, Sub};

/// Four `Vec3`s, one per lane.
#[derive(Clone, Copy, Debug)]
pub struct Vec3x4 {
    pub x: F4,
    pub y: F4,
    pub z: F4,
}

impl Vec3x4 {
    #[inline(always)]
    pub fn splat(v: Vec3) -> Vec3x4 {
        Vec3x4 { x: F4::splat(v.x), y: F4::splat(v.y), z: F4::splat(v.z) }
    }

    #[inline(always)]
    pub fn new(v: [Vec3; 4]) -> Vec3x4 {
        Vec3x4 { x: F4::new(v.map(|v| v.x)), y: F4::new(v.map(|v| v.y)), z: F4::new(v.map(|v| v.z)) }
    }

    #[inline(always)]
    pub fn lane(self, i: usize) -> Vec3 {
        Vec3::new(self.x.to_array()[i], self.y.to_array()[i], self.z.to_array()[i])
    }

    /// Same as [`Vec3::dot`]: `x*x' + y*y'`, then `+ z*z'`.
    #[inline(always)]
    pub fn dot(self, o: Vec3x4) -> F4 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline(always)]
    pub fn length(self) -> F4 {
        self.dot(self).sqrt()
    }

    /// Same as [`Vec3::normalize`], zero vectors included.
    #[inline(always)]
    pub fn normalize(self) -> Vec3x4 {
        let len = self.length();
        let scaled = self * (F4::splat(1.0) / len);
        let keep = len.gt(F4::splat(0.0));
        Vec3x4 { x: keep.select(scaled.x, self.x), y: keep.select(scaled.y, self.y), z: keep.select(scaled.z, self.z) }
    }

    /// Same as [`Vec3::lerp`]: `self + (o - self) * t`.
    #[inline(always)]
    pub fn lerp(self, o: Vec3x4, t: F4) -> Vec3x4 {
        self + (o - self) * t
    }

    /// `a` in the lanes where `mask` is true, `b` elsewhere.
    #[inline(always)]
    pub fn select(mask: Mask4, a: Vec3x4, b: Vec3x4) -> Vec3x4 {
        Vec3x4 { x: mask.select(a.x, b.x), y: mask.select(a.y, b.y), z: mask.select(a.z, b.z) }
    }
}

impl Add for Vec3x4 {
    type Output = Vec3x4;
    #[inline(always)]
    fn add(self, o: Vec3x4) -> Vec3x4 {
        Vec3x4 { x: self.x + o.x, y: self.y + o.y, z: self.z + o.z }
    }
}

impl Sub for Vec3x4 {
    type Output = Vec3x4;
    #[inline(always)]
    fn sub(self, o: Vec3x4) -> Vec3x4 {
        Vec3x4 { x: self.x - o.x, y: self.y - o.y, z: self.z - o.z }
    }
}

/// Each lane's vector times that lane's number, like `Vec3 * f32`.
impl Mul<F4> for Vec3x4 {
    type Output = Vec3x4;
    #[inline(always)]
    fn mul(self, s: F4) -> Vec3x4 {
        Vec3x4 { x: self.x * s, y: self.y * s, z: self.z * s }
    }
}

/// Component-wise, like `Vec3 * Vec3`.
impl Mul<Vec3x4> for Vec3x4 {
    type Output = Vec3x4;
    #[inline(always)]
    fn mul(self, o: Vec3x4) -> Vec3x4 {
        Vec3x4 { x: self.x * o.x, y: self.y * o.y, z: self.z * o.z }
    }
}

impl Neg for Vec3x4 {
    type Output = Vec3x4;
    #[inline(always)]
    fn neg(self) -> Vec3x4 {
        Vec3x4 { x: -self.x, y: -self.y, z: -self.z }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{same, samples};
    use super::*;

    #[test]
    fn vectors_match_vec3_bit_for_bit() {
        let s = samples();
        let vs: Vec<Vec3> = s.windows(3).map(|w| Vec3::new(w[0], w[1], w[2])).collect();
        for quad in vs.chunks_exact(4) {
            let q = [quad[0], quad[1], quad[2], quad[3]];
            let v = Vec3x4::new(q);
            let o = Vec3x4::new([q[3], q[0], q[1], q[2]]);
            let t = F4::new([0.25, -1.5, 0.0, 7.0]);
            for i in 0..4 {
                let (a, b) = (q[i], q[(i + 3) % 4]);
                let ti = t.to_array()[i];
                let eq = |x: Vec3, y: Vec3| same(x.x, y.x) && same(x.y, y.y) && same(x.z, y.z);
                assert!(eq(v.normalize().lane(i), a.normalize()), "normalize {a:?}");
                assert!(eq(v.lerp(o, t).lane(i), a.lerp(b, ti)), "lerp");
                assert!(eq((v * o).lane(i), a * b), "mul");
                assert!(eq((v * t).lane(i), a * ti), "scale");
                assert!(eq((-v).lane(i), -a), "neg");
                assert!(same(v.dot(o).to_array()[i], a.dot(b)), "dot");
                assert!(same(v.length().to_array()[i], a.length()), "length");
            }
        }
    }
}
