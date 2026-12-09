//! The tone curves, four colors at once: what squeezes any brightness into
//! 0..1 (`film::Curve` names them). The card runs the same formulas in
//! `neutral`, `agx` and `aces` (`shaders.hlsl`).
//!
//! - Khronos PBR Neutral (the default): the Khronos reference
//!   (github.com/KhronosGroup/ToneMapping, PBR_Neutral). Light from 0.08 to
//!   0.8 only loses the 0.04 a surface's Fresnel reflection adds, so base
//!   colors under white light come out as they are; above, the peak rolls
//!   off and very bright colors go towards white without turning another hue.
//! - AgX: Blender's AgX as Filament ports it (filament/src/ToneMapper.cpp:
//!   Rec. 2020 inset and outset matrices, log2 encoding from -12.47393 to
//!   4.026069 stops, the 7th-order sigmoid fit), between linear sRGB and
//!   Rec. 2020 with three.js's matrices (AgXToneMapping). Keeps hues best of
//!   the three; bright colors go to white smoothly.
//! - ACES: Krzysztof Narkowicz's fit, the curve Lumel had first; bright
//!   colors saturate and shift hue per channel.
//!
//! AgX's two per-channel steps (log2, sigmoid; and the 2.2 power) are tables
//! on the CPU, worked out once in f64 from the formulas, read with linear
//! steps between entries: the log2 table is indexed by a float's bits (256
//! entries a stop), so it is as fine in the dark as in the light. Within
//! 1e-4 of the formula (a fortieth of an 8-bit level); the card computes them.

use super::lanes::{Vec3x4, F4};
use std::sync::OnceLock;

/// The ACES curve for four values at once: 0..1, NaN and below 0 are 0.
pub fn aces4(x: F4) -> F4 {
    let x = x.max(F4::splat(0.0));
    let top = x * (F4::splat(2.51) * x + F4::splat(0.03));
    let bottom = x * (F4::splat(2.43) * x + F4::splat(0.59)) + F4::splat(0.14);
    (top / bottom).min(F4::splat(1.0))
}

/// Khronos PBR Neutral, four colors at once (below 0 and NaN count as 0).
pub fn neutral4(c: Vec3x4) -> Vec3x4 {
    const START: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    let zero = F4::splat(0.0);
    let c = Vec3x4 { x: c.x.max(zero), y: c.y.max(zero), z: c.z.max(zero) };
    let low = c.x.min(c.y).min(c.z);
    let offset = low.le(F4::splat(0.08)).select(low - F4::splat(6.25) * low * low, F4::splat(0.04));
    let c = c - Vec3x4 { x: offset, y: offset, z: offset };
    let peak = c.x.max(c.y).max(c.z);
    let d = F4::splat(1.0 - START);
    let new_peak = F4::splat(1.0) - d * d / (peak + d - F4::splat(START));
    let squeezed = c * (new_peak / peak);
    let g = F4::splat(1.0) - F4::splat(1.0) / (F4::splat(DESATURATION) * (peak - new_peak) + F4::splat(1.0));
    let toned = squeezed.lerp(Vec3x4 { x: new_peak, y: new_peak, z: new_peak }, g);
    Vec3x4::select(peak.ge(F4::splat(START)), toned, c)
}

type M3 = [[f32; 3]; 3];

/// Linear sRGB to linear Rec. 2020, and back (three.js), row by row.
pub const SRGB_TO_2020: M3 = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0113], [0.0164, 0.0880, 0.8956]];
pub const REC2020_TO_SRGB: M3 = [[1.6605, -0.5876, -0.0728], [-0.1246, 1.1329, -0.0083], [-0.0182, -0.1006, 1.1187]];
/// AgX's inset and outset (Blender's, in Rec. 2020), row by row, with the
/// digits as published (more than a float holds).
#[allow(clippy::excessive_precision)]
pub const AGX_INSET: M3 = [
    [0.856627153315983, 0.0951212405381588, 0.0482516061458583],
    [0.137318972929847, 0.761241990602591, 0.101439036467562],
    [0.11189821299995, 0.0767994186031903, 0.811302368396859],
];
#[allow(clippy::excessive_precision)]
pub const AGX_OUTSET: M3 = [
    [1.1271005818144368, -0.11060664309660323, -0.016493938717834573],
    [-0.1413297634984383, 1.157823702216272, -0.016493938717834257],
    [-0.14132976349843826, -0.11060664309660294, 1.2519364065950405],
];
/// The stops the log2 encoding spans: log2(2^-10 * 0.18) and log2(2^6.5 * 0.18).
const AGX_MIN_EV: f64 = -12.47393;
const AGX_MAX_EV: f64 = 4.026069;

/// The sigmoid fit, 7th order (Filament).
fn agx_sigmoid(x: f64) -> f64 {
    let (x2, x4) = (x * x, x * x * x * x);
    let x6 = x4 * x2;
    -17.86 * x6 * x + 78.01 * x6 - 126.7 * x4 * x + 92.06 * x4 - 28.72 * x2 * x + 4.361 * x2 - 0.1718 * x + 0.002857
}

/// One channel after the inset to the sigmoid's output: clamp, log2, normalise, sigmoid.
fn agx_encode(x: f64) -> f64 {
    let v = (x.max(1e-10).log2() - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV);
    agx_sigmoid(v.clamp(0.0, 1.0))
}

/// AgX, four colors at once: linear sRGB in (below 0 and NaN count as 0), linear sRGB 0..1 out.
pub fn agx4(c: Vec3x4) -> Vec3x4 {
    let zero = F4::splat(0.0);
    let c = Vec3x4 { x: c.x.max(zero), y: c.y.max(zero), z: c.z.max(zero) };
    let c = mul(&AGX_INSET, mul(&SRGB_TO_2020, c));
    let t = encode_table();
    let enc = |v: F4| v.map(|x| t.encode(x));
    let c = mul(&AGX_OUTSET, Vec3x4 { x: enc(c.x), y: enc(c.y), z: enc(c.z) });
    let lin = |v: F4| v.map(|y| t.linear(y));
    let c = mul(&REC2020_TO_SRGB, Vec3x4 { x: lin(c.x), y: lin(c.y), z: lin(c.z) });
    let one = F4::splat(1.0);
    Vec3x4 { x: c.x.max(zero).min(one), y: c.y.max(zero).min(one), z: c.z.max(zero).min(one) }
}

fn mul(m: &M3, c: Vec3x4) -> Vec3x4 {
    let row = |r: &[f32; 3]| c.x * F4::splat(r[0]) + c.y * F4::splat(r[1]) + c.z * F4::splat(r[2]);
    Vec3x4 { x: row(&m[0]), y: row(&m[1]), z: row(&m[2]) }
}

/// The log2 table spans 2^-13 to 2^5 (wider than the encoding, which clamps), 256 entries a stop.
const LOG_LO: u32 = 0x3900_0000; // 2^-13
const LOG_HI: u32 = 0x4200_0000; // 2^5
const LOG_SHIFT: u32 = 15;
const LOG_ENTRIES: usize = ((LOG_HI - LOG_LO) >> LOG_SHIFT) as usize;
/// The power table spans 0 to 1.25 (the outset's largest is 1.2519 * 0.982).
const POW_TOP: f32 = 1.25;
const POW_ENTRIES: usize = 4096;

struct AgxTables {
    encode: Vec<f32>,
    power: Vec<f32>,
}

impl AgxTables {
    /// `agx_encode` of `x` (0 or more; anything else as 0).
    fn encode(&self, x: f32) -> f32 {
        let bits = if x > 0.0 { x.to_bits().clamp(LOG_LO, LOG_HI - 1) } else { LOG_LO };
        let k = bits - LOG_LO;
        let (i, f) = ((k >> LOG_SHIFT) as usize, (k & ((1 << LOG_SHIFT) - 1)) as f32 / (1 << LOG_SHIFT) as f32);
        self.encode[i] + (self.encode[i + 1] - self.encode[i]) * f
    }

    /// `max(0, y)^2.2`.
    fn linear(&self, y: f32) -> f32 {
        let at = (y.max(0.0) * (POW_ENTRIES as f32 / POW_TOP)).min(POW_ENTRIES as f32 - 1.0);
        let i = at as usize;
        let f = at - i as f32;
        self.power[i] + (self.power[i + 1] - self.power[i]) * f
    }
}

fn encode_table() -> &'static AgxTables {
    static TABLES: OnceLock<AgxTables> = OnceLock::new();
    TABLES.get_or_init(|| AgxTables {
        encode: (0..=LOG_ENTRIES)
            .map(|i| agx_encode(f32::from_bits(LOG_LO + ((i as u32) << LOG_SHIFT)) as f64) as f32)
            .collect(),
        power: (0..=POW_ENTRIES).map(|i| (i as f64 * POW_TOP as f64 / POW_ENTRIES as f64).powf(2.2) as f32).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    fn one(f: fn(Vec3x4) -> Vec3x4, c: [f32; 3]) -> [f32; 3] {
        let v = f(Vec3x4::splat(Vec3::new(c[0], c[1], c[2]))).lane(0);
        [v.x, v.y, v.z]
    }

    /// The published formula in f64, step by step, for comparing.
    fn agx_reference(c: [f64; 3]) -> [f64; 3] {
        let m =
            |m: &M3, v: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| (0..3).map(|k| m[i][k] as f64 * v[k]).sum()) };
        let v = m(&AGX_INSET, m(&SRGB_TO_2020, c.map(|v| v.max(0.0))));
        let v = m(&AGX_OUTSET, v.map(agx_encode)).map(|v| v.max(0.0).powf(2.2));
        m(&REC2020_TO_SRGB, v).map(|v| v.clamp(0.0, 1.0))
    }

    #[test]
    fn agx_matches_reference_numbers() {
        // Worked out separately from three.js's AgXToneMapping with Filament's sigmoid.
        let known = [
            ([0.18, 0.18, 0.18], [0.214878, 0.214832, 0.214828]),
            ([1.0, 1.0, 1.0], [0.58299, 0.582899, 0.582865]),
            ([0.5, 0.2, 0.05], [0.442606, 0.233457, 0.101507]),
            ([4.0, 0.5, 0.1], [0.969565, 0.51923, 0.353289]),
            ([20.0, 20.0, 20.0], [0.961046, 0.96095, 0.960854]),
            ([0.02, 0.3, 1.5], [0.154134, 0.388319, 0.752143]),
        ];
        for (c, want) in known {
            let got = one(agx4, c);
            for i in 0..3 {
                assert!((got[i] - want[i]).abs() < 2e-5, "{c:?}: {got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn agx_tables_stay_within_a_hair_of_the_formula() {
        let mut worst = 0.0f64;
        for i in 0..20_000 {
            // From 2^-16 to 2^8, colored, so every table entry and both clamps are crossed.
            let v = (2.0f64).powf(-16.0 + 24.0 * i as f64 / 20_000.0);
            let c = [v, v * 0.37, v * 0.08 + 1e-4];
            let got = one(agx4, c.map(|v| v as f32));
            let want = agx_reference(c);
            for k in 0..3 {
                worst = worst.max((got[k] as f64 - want[k]).abs());
            }
        }
        // Measured 5.1e-5, at the sigmoid's top clamp (between two entries).
        assert!(worst < 1e-4, "worst {worst}");
        let odd = one(agx4, [f32::NAN, -1.0, f32::INFINITY]);
        assert!(odd.iter().all(|v| (0.0..=1.0).contains(v)), "NaN, below 0 and infinity stay in 0..1: {odd:?}");
    }

    #[test]
    fn neutral_matches_reference_numbers() {
        // The Khronos reference, worked out separately.
        let known = [
            ([0.18, 0.18, 0.18], [0.14, 0.14, 0.14]),
            ([1.0, 1.0, 1.0], [0.869091, 0.869091, 0.869091]),
            ([0.5, 0.2, 0.05], [0.465625, 0.165625, 0.015625]),
            ([4.0, 0.5, 0.1], [0.983256, 0.382473, 0.313812]),
            ([20.0, 20.0, 20.0], [0.997037, 0.997037, 0.997037]),
            ([0.02, 0.3, 1.5], [0.072195, 0.236404, 0.940156]),
        ];
        for (c, want) in known {
            let got = one(neutral4, c);
            for i in 0..3 {
                assert!((got[i] - want[i]).abs() < 2e-6, "{c:?}: {got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn neutral_keeps_light_from_0_08_to_0_8() {
        // Khronos: light 0.08..0.8 in every channel only loses the 0.04 a
        // surface's Fresnel reflection adds, so a base color under white
        // light of 1 (light = base + 0.04) comes out as itself.
        for i in 0..720 {
            let v = 0.08 + i as f32 * 0.001;
            for c in [[v, v, v], [v, 0.08, 0.7999], [0.7999, v, 0.1]] {
                let got = one(neutral4, c);
                for k in 0..3 {
                    assert!((got[k] - (c[k] - 0.04)).abs() < 1e-6, "{c:?} came out {got:?}");
                }
            }
        }
    }

    #[test]
    fn hues_stay_with_neutral_and_agx_and_shift_with_aces() {
        // A saturated orange pushed far into the highlights: the ratio of
        // green to red (its hue) under each curve, against where it started.
        let hue = |c: [f32; 3]| (c[1] - c[2]) / (c[0] - c[2]);
        let orange = [1.0, 0.45, 0.1];
        let start = hue(orange);
        let bright = orange.map(|v| v * 6.0);
        let aces = [aces4(F4::splat(bright[0])), aces4(F4::splat(bright[1])), aces4(F4::splat(bright[2]))]
            .map(|v| v.to_array()[0]);
        let (n, a) = (hue(one(neutral4, bright)), hue(one(agx4, bright)));
        assert!((hue(aces) - start).abs() > 0.2, "aces shifts towards yellow: {} vs {start}", hue(aces));
        assert!((n - start).abs() < 0.1, "neutral keeps it: {n} vs {start}");
        assert!((a - start).abs() < 0.2, "agx keeps it: {a} vs {start}");
    }
}
