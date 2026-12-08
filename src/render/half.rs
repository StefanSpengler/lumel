//! Half floats: the 16-bit floats of the scene's light buffer. The graphics
//! card's scene target is RGBA16F, and D3D11 turns a float32 written there
//! into float16 by rounding toward zero (D3D11 floating-point conversion
//! rules); the CPU does exactly the same here, so both renderers hand the
//! tone map the same light, bit for bit, wherever their shading agrees.
//!
//! The rules, as the D3D11 spec gives them for float32 to float16: round
//! toward zero; NaN stays NaN, infinity stays infinity; a finite value too
//! big for float16 becomes the largest one (65504), as rounding toward zero
//! does; values below the smallest normal float16 keep their denormal bits.
//! A pixel is four halves in a `u64`: red in the low 16 bits, then green,
//! blue and an unused alpha (0).

use super::lanes::Vec3x4;
use std::sync::OnceLock;

/// The largest finite float16 (65504) as bits.
const MAX_FINITE: u16 = 0x7bff;

/// `x` as a float16, rounded toward zero (see the module doc).
pub fn to_half(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let abs = bits & 0x7fff_ffff;
    if abs > 0x7f80_0000 {
        return sign | 0x7e00; // NaN
    }
    if abs == 0x7f80_0000 {
        return sign | 0x7c00; // infinity
    }
    let exp = (abs >> 23) as i32 - 127;
    if exp > 15 {
        return sign | MAX_FINITE;
    }
    if exp >= -14 {
        // Normal: keep the top 10 of the 23 mantissa bits.
        return sign | (((exp + 15) as u16) << 10) | ((abs >> 13) & 0x3ff) as u16;
    }
    if exp >= -24 {
        // Denormal: whole steps of 2^-24, the hidden bit made visible.
        let mantissa = (abs & 0x7f_ffff) | 0x80_0000;
        return sign | (mantissa >> (-1 - exp)) as u16;
    }
    sign // below the smallest denormal: zero
}

/// A float16's value (exact: every float16 is a float32).
pub fn to_f32(h: u16) -> f32 {
    table()[h as usize]
}

/// Every float16's value, worked out once (256 KB: one load per channel).
fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| (0..=u16::MAX).map(decode).collect())
}

fn decode(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let mantissa = (h & 0x3ff) as f32;
    sign * match exp {
        0 => mantissa * (2f32).powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + mantissa / 1024.0) * (2f32).powi(exp - 15),
    }
}

/// Four colors as four pixels of halves (alpha 0).
#[inline(always)]
pub fn pack4(c: Vec3x4) -> [u64; 4] {
    let (r, g, b) = (c.x.to_array(), c.y.to_array(), c.z.to_array());
    std::array::from_fn(|i| to_half(r[i]) as u64 | (to_half(g[i]) as u64) << 16 | (to_half(b[i]) as u64) << 32)
}

/// `src` (float32 light) over the stored pixel `dst` with opacity `a`, as
/// the card's blender does with SRC_ALPHA and INV_SRC_ALPHA on an RGBA16F
/// target: `src * a + dst * (1 - a)` per channel in float32, rounded toward
/// zero into float16. The stored alpha stays.
#[inline(always)]
pub fn blend(dst: u64, src: [f32; 3], a: f32) -> u64 {
    let (d, keep) = (unpack(dst), 1.0 - a);
    let c = |i: usize| to_half(src[i] * a + d[i] * keep) as u64;
    c(0) | c(1) << 16 | c(2) << 32 | (dst & 0xffff << 48)
}

/// One pixel's red, green and blue.
#[inline(always)]
pub fn unpack(p: u64) -> [f32; 3] {
    let t = table();
    [t[(p & 0xffff) as usize], t[((p >> 16) & 0xffff) as usize], t[((p >> 32) & 0xffff) as usize]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plain definition: the float16 nearest `x` that is no farther from
    /// zero, found by walking every float16 (slow, obviously right).
    fn reference(x: f32) -> u16 {
        if x.is_nan() {
            return 0x7e00 | if x.is_sign_negative() { 0x8000 } else { 0 };
        }
        let sign = if x.is_sign_negative() { 0x8000 } else { 0 };
        let a = x.abs();
        if a.is_infinite() {
            return sign | 0x7c00;
        }
        // Largest non-negative finite half <= a (halves 0..=0x7bff grow with their bits).
        let mut best = 0u16;
        for h in 0..=MAX_FINITE {
            if decode(h) <= a {
                best = h;
            } else {
                break;
            }
        }
        sign | best
    }

    #[test]
    fn every_half_comes_back_as_itself() {
        for h in 0..=u16::MAX {
            let v = to_f32(h);
            if v.is_nan() {
                assert!(to_half(v) & 0x7c00 == 0x7c00 && to_half(v) & 0x3ff != 0, "{h:04x}");
            } else {
                assert_eq!(to_half(v), h, "{h:04x} = {v}");
            }
        }
    }

    #[test]
    fn rounds_toward_zero_like_the_card() {
        let mut values = vec![
            0.0, -0.0, 1.0, 1.0009, 1.00097, 1.000977, 0.1, 0.2, 0.18, 2.51, 65504.0, 65519.0, 65520.0, 1e6, 1e-5,
            6.1e-5, 5.96e-8, 5.9e-8, 3e-8, 1e-30,
        ];
        // A spread of values over the whole range, both signs.
        let mut seed = 7u32;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            values.push(f32::from_bits(seed & 0x47ff_ffff)); // up to about 131000
        }
        for v in values {
            for x in [v, -v] {
                assert_eq!(to_half(x), reference(x), "{x:e}");
                let back = to_f32(to_half(x));
                assert!(back.abs() <= x.abs(), "{x:e} grew to {back:e}");
            }
        }
    }

    #[test]
    fn special_values() {
        assert_eq!(to_half(f32::INFINITY), 0x7c00);
        assert_eq!(to_half(f32::NEG_INFINITY), 0xfc00);
        assert!(to_f32(to_half(f32::NAN)).is_nan());
        assert_eq!(to_half(1e9), MAX_FINITE, "too big: the largest float16, as rounding toward zero gives");
        assert_eq!(to_f32(to_half(1.0 + 1.0 / 2048.0)), 1.0, "half a step up rounds down, not to nearest");
        assert_eq!(to_f32(to_half(-0.3)), -to_f32(to_half(0.3)));
    }

    #[test]
    fn blending_mixes_in_float32_and_rounds_toward_zero() {
        let dst = to_half(0.5) as u64 | (to_half(2.0) as u64) << 16 | (to_half(0.1) as u64) << 32;
        let out = blend(dst, [1.0, 0.0, 0.3], 0.25);
        let want = [1.0f32 * 0.25 + 0.5 * 0.75, 0.0 * 0.25 + 2.0 * 0.75, 0.3 * 0.25 + to_f32(to_half(0.1)) * 0.75];
        assert_eq!(unpack(out), want.map(|w| to_f32(to_half(w))));
        assert!(unpack(out)[2] <= want[2], "toward zero");
        assert_eq!(blend(dst, [9.0, 9.0, 9.0], 0.0), dst, "opacity 0 keeps the pixel bit for bit");
        assert_eq!(unpack(blend(dst, [0.75, 4.0, 0.0], 1.0)), [0.75, 4.0, 0.0], "opacity 1 replaces it");
    }

    #[test]
    fn pack_and_unpack_keep_the_channels_apart() {
        use super::super::lanes::F4;
        let c = Vec3x4 { x: F4::new([0.5, 1.0, 2.0, 0.0]), y: F4::splat(0.25), z: F4::new([3.0, 0.125, 0.0, 9.0]) };
        let p = pack4(c);
        assert_eq!(unpack(p[0]), [0.5, 0.25, 3.0]);
        assert_eq!(unpack(p[3]), [0.0, 0.25, 9.0]);
        assert_eq!(p[0] >> 48, 0, "alpha is 0");
    }
}
