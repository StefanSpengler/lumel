//! Four pixels at once: [`F4`] (four f32 lanes) and [`Vec3x4`] (four `Vec3`s).
//!
//! Every operation is the same IEEE operation the scalar code does, once per
//! lane, so each lane's result has exactly the bits the scalar code would
//! give (no fused multiply-add, no reordering, no approximate square roots).
//! On x86_64 the lanes run together with SSE2, which every x86_64 processor
//! has; elsewhere they run one after another.

use crate::math::Vec3;
use std::ops::{Add, Div, Mul, Neg, Sub};

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// Four f32 values that are worked on together.
#[derive(Clone, Copy, Debug)]
pub struct F4(#[cfg(target_arch = "x86_64")] __m128, #[cfg(not(target_arch = "x86_64"))] [f32; 4]);

/// Four booleans from a comparison of two [`F4`]s, for [`Mask4::select`].
#[derive(Clone, Copy, Debug)]
pub struct Mask4(F4);

#[cfg(target_arch = "x86_64")]
mod imp {
    // SAFETY (whole module): SSE2 is part of the x86_64 baseline, so these
    // intrinsics are always available; none of them touch memory unchecked.
    use super::*;

    impl F4 {
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            F4(unsafe { _mm_set1_ps(v) })
        }
        #[inline(always)]
        pub fn new(v: [f32; 4]) -> F4 {
            F4(unsafe { _mm_setr_ps(v[0], v[1], v[2], v[3]) })
        }
        #[inline(always)]
        pub fn load(v: &[f32; 4]) -> F4 {
            F4(unsafe { _mm_loadu_ps(v.as_ptr()) })
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            let mut out = [0.0; 4];
            unsafe { _mm_storeu_ps(out.as_mut_ptr(), self.0) };
            out
        }
        /// Rows to columns: lane i of result j is lane j of input i.
        #[inline(always)]
        pub fn transpose(r: [F4; 4]) -> [F4; 4] {
            unsafe {
                let t0 = _mm_unpacklo_ps(r[0].0, r[1].0);
                let t1 = _mm_unpacklo_ps(r[2].0, r[3].0);
                let t2 = _mm_unpackhi_ps(r[0].0, r[1].0);
                let t3 = _mm_unpackhi_ps(r[2].0, r[3].0);
                [
                    F4(_mm_movelh_ps(t0, t1)),
                    F4(_mm_movehl_ps(t1, t0)),
                    F4(_mm_movelh_ps(t2, t3)),
                    F4(_mm_movehl_ps(t3, t2)),
                ]
            }
        }
        #[inline(always)]
        pub fn sqrt(self) -> F4 {
            F4(unsafe { _mm_sqrt_ps(self.0) })
        }
        /// `self.max(c)` per lane, for a `c` that is not NaN.
        #[inline(always)]
        pub fn max(self, c: F4) -> F4 {
            // maxps gives the second operand when the first is NaN, like f32::max.
            F4(unsafe { _mm_max_ps(self.0, c.0) })
        }
        /// `self.min(c)` per lane, for a `c` that is not NaN.
        #[inline(always)]
        pub fn min(self, c: F4) -> F4 {
            F4(unsafe { _mm_min_ps(self.0, c.0) })
        }
        #[inline(always)]
        pub fn gt(self, o: F4) -> Mask4 {
            Mask4(F4(unsafe { _mm_cmpgt_ps(self.0, o.0) }))
        }
        #[inline(always)]
        pub fn ge(self, o: F4) -> Mask4 {
            Mask4(F4(unsafe { _mm_cmpge_ps(self.0, o.0) }))
        }
        #[inline(always)]
        pub fn le(self, o: F4) -> Mask4 {
            Mask4(F4(unsafe { _mm_cmple_ps(self.0, o.0) }))
        }
        /// Truncates each lane to an integer, like `as usize` for values in 0..2^31.
        #[inline(always)]
        pub fn to_index(self) -> [usize; 4] {
            let mut out = [0i32; 4];
            unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_cvttps_epi32(self.0)) };
            out.map(|i| i as usize)
        }
    }

    impl Mask4 {
        /// `a` where the mask is true, `b` where it is false.
        #[inline(always)]
        pub fn select(self, a: F4, b: F4) -> F4 {
            let m = self.0 .0;
            F4(unsafe { _mm_or_ps(_mm_and_ps(m, a.0), _mm_andnot_ps(m, b.0)) })
        }
    }

    macro_rules! op {
        ($trait:ident, $f:ident, $intr:ident) => {
            impl $trait for F4 {
                type Output = F4;
                #[inline(always)]
                fn $f(self, o: F4) -> F4 {
                    F4(unsafe { $intr(self.0, o.0) })
                }
            }
        };
    }
    op!(Add, add, _mm_add_ps);
    op!(Sub, sub, _mm_sub_ps);
    op!(Mul, mul, _mm_mul_ps);
    op!(Div, div, _mm_div_ps);

    impl Neg for F4 {
        type Output = F4;
        #[inline(always)]
        fn neg(self) -> F4 {
            // Flips the sign bit, exactly what scalar negation does.
            F4(unsafe { _mm_xor_ps(self.0, _mm_set1_ps(-0.0)) })
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod imp {
    use super::*;

    impl F4 {
        pub fn splat(v: f32) -> F4 {
            F4([v; 4])
        }
        pub fn new(v: [f32; 4]) -> F4 {
            F4(v)
        }
        pub fn to_array(self) -> [f32; 4] {
            self.0
        }
        pub fn load(v: &[f32; 4]) -> F4 {
            F4(*v)
        }
        /// Rows to columns: lane i of result j is lane j of input i.
        pub fn transpose(r: [F4; 4]) -> [F4; 4] {
            std::array::from_fn(|j| F4(std::array::from_fn(|i| r[i].0[j])))
        }
        pub fn sqrt(self) -> F4 {
            F4(self.0.map(f32::sqrt))
        }
        /// `self.max(c)` per lane, for a `c` that is not NaN.
        pub fn max(self, c: F4) -> F4 {
            F4(std::array::from_fn(|i| if self.0[i] > c.0[i] { self.0[i] } else { c.0[i] }))
        }
        /// `self.min(c)` per lane, for a `c` that is not NaN.
        pub fn min(self, c: F4) -> F4 {
            F4(std::array::from_fn(|i| if self.0[i] < c.0[i] { self.0[i] } else { c.0[i] }))
        }
        pub fn gt(self, o: F4) -> Mask4 {
            Mask4(F4(std::array::from_fn(|i| if self.0[i] > o.0[i] { 1.0 } else { 0.0 })))
        }
        pub fn ge(self, o: F4) -> Mask4 {
            Mask4(F4(std::array::from_fn(|i| if self.0[i] >= o.0[i] { 1.0 } else { 0.0 })))
        }
        pub fn le(self, o: F4) -> Mask4 {
            Mask4(F4(std::array::from_fn(|i| if self.0[i] <= o.0[i] { 1.0 } else { 0.0 })))
        }
        /// Truncates each lane to an integer, like `as usize` for values in 0..2^31.
        pub fn to_index(self) -> [usize; 4] {
            self.0.map(|v| v as usize)
        }
    }

    impl Mask4 {
        /// `a` where the mask is true, `b` where it is false.
        pub fn select(self, a: F4, b: F4) -> F4 {
            F4(std::array::from_fn(|i| if self.0 .0[i] != 0.0 { a.0[i] } else { b.0[i] }))
        }
    }

    macro_rules! op {
        ($trait:ident, $f:ident, $op:tt) => {
            impl $trait for F4 {
                type Output = F4;
                fn $f(self, o: F4) -> F4 {
                    F4(std::array::from_fn(|i| self.0[i] $op o.0[i]))
                }
            }
        };
    }
    op!(Add, add, +);
    op!(Sub, sub, -);
    op!(Mul, mul, *);
    op!(Div, div, /);

    impl Neg for F4 {
        type Output = F4;
        fn neg(self) -> F4 {
            F4(self.0.map(|v| -v))
        }
    }
}

impl F4 {
    /// Calls `f` on each lane (for the few steps that have no four-lane form).
    #[inline(always)]
    pub fn map(self, f: impl Fn(f32) -> f32) -> F4 {
        F4::new(self.to_array().map(f))
    }
}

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
    use super::*;

    /// Awkward values: zeros of both signs, tiny, huge, infinite, NaN, and plain ones.
    fn samples() -> Vec<f32> {
        let mut v =
            vec![0.0, -0.0, 1.0, -1.0, 0.1, -2.5, 1e-40, -1e-38, 3e38, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
        let mut seed = 7u32;
        for _ in 0..200 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            v.push(f32::from_bits(seed) % 1000.0);
        }
        v
    }

    fn same(a: f32, b: f32) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    #[test]
    fn every_lane_matches_the_scalar_operation_bit_for_bit() {
        let s = samples();
        for chunk in s.chunks_exact(4) {
            let a = [chunk[0], chunk[1], chunk[2], chunk[3]];
            for &k in &s {
                let (fa, fb) = (F4::new(a), F4::splat(k));
                let check = |got: F4, want: &dyn Fn(f32) -> f32, what: &str| {
                    for (g, x) in got.to_array().into_iter().zip(a) {
                        assert!(same(g, want(x)), "{what}({x:e}, {k:e}): {g:e} vs {:e}", want(x));
                    }
                };
                check(fa + fb, &|x| x + k, "add");
                check(fa - fb, &|x| x - k, "sub");
                check(fb - fa, &|x| k - x, "sub2");
                check(fa * fb, &|x| x * k, "mul");
                check(fa / fb, &|x| x / k, "div");
                check(fb / fa, &|x| k / x, "div2");
                check(-fa, &|x| -x, "neg");
                check(fa.sqrt(), &|x| x.sqrt(), "sqrt");
                if !k.is_nan() {
                    // Rust leaves the sign of max(0.0, -0.0) open, so compare zeros by value.
                    let loose = |got: F4, want: &dyn Fn(f32) -> f32| {
                        for (g, x) in got.to_array().into_iter().zip(a) {
                            assert!(same(g, want(x)) || (g == 0.0 && want(x) == 0.0), "max/min({x:e}, {k:e})");
                        }
                    };
                    loose(fa.max(fb), &|x| x.max(k));
                    loose(fa.min(fb), &|x| x.min(k));
                }
                check(fa.gt(fb).select(fa, fb), &|x| if x > k { x } else { k }, "gt");
                check(fa.ge(fb).select(fa, fb), &|x| if x >= k { x } else { k }, "ge");
                check(fa.le(fb).select(fa, fb), &|x| if x <= k { x } else { k }, "le");
            }
        }
    }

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

    #[test]
    fn transpose_turns_rows_into_columns() {
        let rows = [0, 1, 2, 3].map(|r| F4::load(&[0, 1, 2, 3].map(|c| (r * 10 + c) as f32)));
        let cols = F4::transpose(rows).map(F4::to_array);
        assert_eq!(
            cols,
            [[0.0, 10.0, 20.0, 30.0], [1.0, 11.0, 21.0, 31.0], [2.0, 12.0, 22.0, 32.0], [3.0, 13.0, 23.0, 33.0]]
        );
    }

    #[test]
    fn index_truncates_like_as_usize() {
        let got = F4::new([0.0, 0.999, 4094.9, 4095.0]).to_index();
        assert_eq!(got, [0, 0, 4094, 4095]);
    }
}
