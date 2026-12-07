//! Linear algebra used by the whole engine.
//!
//! Conventions (every module relies on these):
//! - right-handed world, +Y is up, the camera looks down -Z
//! - matrices are row-major and multiply column vectors: `m * v`
//! - angles are in radians
//! - colors are `Vec3` in linear RGB (x = red, y = green, z = blue)
//!
//! Files: `mod.rs` (these conventions, `floor`: the exact `f32::floor` bits),
//! `vec.rs` (Vec3, Vec4), `mat.rs` (Mat3, Mat4), `aabb.rs` (Aabb, boxes:
//! corners, transform, contains, closest point).

mod aabb;
mod mat;
mod vec;

pub use aabb::Aabb;
pub use mat::{Mat3, Mat4};
pub use vec::{Vec3, Vec4};

/// Exactly `x.floor()` (same bits, sign of zero and NaN included), but
/// without a library call on processors the build doesn't assume SSE4.1 for.
#[inline]
pub fn floor(x: f32) -> f32 {
    // From 2^23 up every f32 is a whole number; this also passes infinity and NaN through.
    if x.abs() >= 8_388_608.0 || x.is_nan() {
        return x;
    }
    let t = x as i32 as f32; // rounds toward zero, exactly
    let f = if t > x { t - 1.0 } else { t };
    f.copysign(x) // floor(-0.0) is -0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_matches_the_standard_floor_bit_for_bit() {
        let mut cases = vec![0.0, -0.0, 0.5, -0.5, 1.0, -1.0, 2.999_999_8, -2.999_999_8, 1e-40, -1e-40];
        cases.extend([8_388_607.5, -8_388_607.5, 8_388_608.0, -8_388_609.0, 3e9, -3e9, f32::MAX, f32::MIN]);
        cases.extend([f32::INFINITY, f32::NEG_INFINITY, f32::MIN_POSITIVE, -f32::MIN_POSITIVE]);
        // A sweep through every exponent and many mantissas.
        cases.extend((0..=u32::MAX).step_by(65_537).map(f32::from_bits).filter(|x| !x.is_nan()));
        for x in cases {
            assert_eq!(floor(x).to_bits(), x.floor().to_bits(), "floor({x:e})");
        }
        assert!(floor(f32::NAN).is_nan());
    }
}
