//! Four pixels at once: [`F4`] (four f32 lanes) and [`Vec3x4`] (four `Vec3`s).
//!
//! Every operation is the same IEEE operation the scalar code does, once per
//! lane, so each lane's result has exactly the bits the scalar code would
//! give (no fused multiply-add, no reordering, no approximate square roots).
//! On x86_64 the lanes run together with SSE2, which every x86_64 processor
//! has; elsewhere they run one after another.

mod vec3;

pub use vec3::Vec3x4;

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

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Awkward values: zeros of both signs, tiny, huge, infinite, NaN, and plain ones.
    pub fn samples() -> Vec<f32> {
        let mut v =
            vec![0.0, -0.0, 1.0, -1.0, 0.1, -2.5, 1e-40, -1e-38, 3e38, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
        let mut seed = 7u32;
        for _ in 0..200 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            v.push(f32::from_bits(seed) % 1000.0);
        }
        v
    }

    /// Same bits, or both NaN.
    pub fn same(a: f32, b: f32) -> bool {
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
