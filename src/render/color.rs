//! Turns linear HDR light into display pixels: ACES filmic tone curve, then sRGB.
//! Runs per pixel inside the pixel pass, so the framebuffer holds 8-bit
//! display colors from then on.

use crate::math::Vec3;
use std::sync::OnceLock;

const LUT_SIZE: usize = 4096;

/// Linear HDR color (any brightness) to a `0x00RRGGBB` pixel.
pub fn encode(c: Vec3) -> u32 {
    let lut = srgb_lut();
    let channel = |v: f32| lut[(aces(v) * (LUT_SIZE - 1) as f32) as usize] as u32;
    (channel(c.x) << 16) | (channel(c.y) << 8) | channel(c.z)
}

/// ACES filmic curve (Krzysztof Narkowicz's fit): rolls highlights off softly, result in 0..1.
fn aces(x: f32) -> f32 {
    let x = x.max(0.0);
    (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).min(1.0)
}

/// Table from linear 0..1 to 8-bit sRGB.
fn srgb_lut() -> &'static [u8; LUT_SIZE] {
    static LUT: OnceLock<[u8; LUT_SIZE]> = OnceLock::new();
    LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let x = i as f32 / (LUT_SIZE - 1) as f32;
            let s = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
            (s * 255.0 + 0.5) as u8
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_stays_black_and_very_bright_becomes_near_white() {
        assert_eq!(encode(Vec3::ZERO), 0);
        let white = encode(Vec3::splat(100.0));
        for shift in [0, 8, 16] {
            assert!((white >> shift) & 0xff >= 250, "{white:06x}");
        }
    }

    #[test]
    fn more_light_is_never_darker() {
        let mut last = 0;
        for i in 0..2000 {
            let v = encode(Vec3::splat(i as f32 * 0.005)) & 0xff;
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn negative_and_nan_light_count_as_black() {
        assert_eq!(encode(Vec3::splat(-5.0)), 0);
        assert_eq!(encode(Vec3::splat(f32::NAN)), 0);
    }
}
