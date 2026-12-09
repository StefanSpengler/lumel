//! The tone map pass. The pixel pass leaves light in the scene buffer as
//! halves (`half`); this pass turns each pixel into a display color: the
//! film's matrix (white balance and exposure, `film`), times 2^ev of auto
//! exposure if on (`meter`), then the curve, then sRGB, 8 bits; with bloom
//! on, the glow (`bloom`) is mixed into the light before all that. FXAA
//! (`post`) reads what it writes. The card does the same in `ps_tone`.

use super::bloom::{Bloom, GlowRow};
use super::curves::{aces4, agx4, neutral4};
use super::film::{Curve, Film, Matrix};
use super::grade::Lut;
use super::half;
use super::lanes::{Vec3x4, F4};
use super::parallel::{self, rows_per_band};
use super::target::row_chunks;
use std::sync::{Arc, OnceLock};

const LUT_SIZE: usize = 4096;

/// What the tone pass does to one view: the matrix (if any), auto
/// exposure's scale 2^ev (1 when off), the grade's table (if any) and the curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub matrix: Option<Matrix>,
    pub scale: f32,
    pub grade: Option<Arc<Lut>>,
    pub curve: Curve,
}

impl Look {
    /// `film`'s look on its pre-exposed light, with auto exposure's `ev` if
    /// it is on, without its grade (the renderer puts in the table: [`Luts`](super::grade::Luts)).
    pub fn new(film: &Film, ev: Option<f32>) -> Look {
        let matrix = film.matrix_after(film.pre_stops());
        Look { matrix, scale: ev.map_or(1.0, f32::exp2), grade: None, curve: film.curve }
    }
}

/// Turns the halves in `hdr` into display pixels in `out` (both `width` x
/// `height`), first mixing in `glow`'s light at its strength if given (`bloom`).
pub fn tone_map(
    hdr: &[u64],
    out: &mut [u32],
    (width, height): (usize, usize),
    threads: usize,
    look: &Look,
    glow: Option<(&Bloom, f32)>,
) {
    assert!(hdr.len() == width * height && out.len() == hdr.len(), "tone map buffers have the wrong size");
    let chunks: Vec<_> = row_chunks(out, width, rows_per_band(height, threads)).collect();
    if let Some((bloom, strength)) = glow {
        let keep = F4::splat(1.0 - strength);
        let strength = F4::splat(strength);
        parallel::run_each(chunks, threads, |(y0, out)| {
            let mut row = GlowRow::default();
            for (i, out) in out.chunks_exact_mut(width).enumerate() {
                let y = y0 + i;
                bloom.row(y, &mut row);
                let src = &hdr[y * width..(y + 1) * width];
                for (q, o) in out.chunks_mut(4).enumerate() {
                    let n = o.len();
                    let at = |k: usize| src[q * 4 + k.min(n - 1)];
                    let light = gather(&[at(0), at(1), at(2), at(3)]);
                    // As ps_tone: light * (1 - bloom) + glow * bloom.
                    let mixed = light * keep + row.quad(q) * strength;
                    o.copy_from_slice(&encode4(mixed, look)[..n]);
                }
            }
        });
        return;
    }
    parallel::run_each(chunks, threads, |(y0, out)| {
        let src = &hdr[y0 * width..y0 * width + out.len()];
        let mut quads = out.chunks_exact_mut(4);
        let mut from = src.chunks_exact(4);
        for (o, s) in (&mut quads).zip(&mut from) {
            o.copy_from_slice(&encode4(gather(s), look));
        }
        let (o, s) = (quads.into_remainder(), from.remainder());
        if !s.is_empty() {
            let mut four = [s[0]; 4];
            four[..s.len()].copy_from_slice(s);
            let pixels = encode4(gather(&four), look);
            o.copy_from_slice(&pixels[..s.len()]);
        }
    });
}

fn gather(p: &[u64]) -> Vec3x4 {
    let c: [[f32; 3]; 4] = std::array::from_fn(|i| half::unpack(p[i]));
    Vec3x4 { x: F4::new(c.map(|c| c[0])), y: F4::new(c.map(|c| c[1])), z: F4::new(c.map(|c| c[2])) }
}

/// Linear light to four `0x00RRGGBB` pixels.
pub fn encode4(c: Vec3x4, look: &Look) -> [u32; 4] {
    let c = match &look.matrix {
        Some(m) => {
            let row = |r: &[f32; 3]| c.x * F4::splat(r[0]) + c.y * F4::splat(r[1]) + c.z * F4::splat(r[2]);
            Vec3x4 { x: row(&m[0]), y: row(&m[1]), z: row(&m[2]) }
        }
        None => c,
    };
    let c = if look.scale == 1.0 { c } else { c * F4::splat(look.scale) };
    let c = match &look.grade {
        Some(lut) => {
            let (x, y, z) = (c.x.to_array(), c.y.to_array(), c.z.to_array());
            let g: [[f32; 3]; 4] = std::array::from_fn(|i| lut.read([x[i], y[i], z[i]]));
            Vec3x4 { x: F4::new(g.map(|g| g[0])), y: F4::new(g.map(|g| g[1])), z: F4::new(g.map(|g| g[2])) }
        }
        None => c,
    };
    let c = match look.curve {
        Curve::Neutral => neutral4(c),
        Curve::Agx => agx4(c),
        Curve::Aces => Vec3x4 { x: aces4(c.x), y: aces4(c.y), z: aces4(c.z) },
        Curve::None => {
            let clamp = |v: F4| v.max(F4::splat(0.0)).min(F4::splat(1.0));
            Vec3x4 { x: clamp(c.x), y: clamp(c.y), z: clamp(c.z) }
        }
    };
    let lut = srgb_lut();
    let channel = |v: F4| (v * F4::splat((LUT_SIZE - 1) as f32)).to_index().map(|i| lut[i] as u32);
    let (r, g, b) = (channel(c.x), channel(c.y), channel(c.z));
    std::array::from_fn(|i| (r[i] << 16) | (g[i] << 8) | b[i])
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
    use crate::math::Vec3;

    fn plain() -> Look {
        Look::new(&Film::default(), None)
    }

    fn aces() -> Look {
        Look { curve: Curve::Aces, ..plain() }
    }

    /// The one-pixel definition from before the float buffer (`color::encode`).
    fn encode(c: Vec3) -> u32 {
        let lut = srgb_lut();
        let aces = |x: f32| {
            let x = x.max(0.0);
            (x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14)).min(1.0)
        };
        let channel = |v: f32| lut[(aces(v) * (LUT_SIZE - 1) as f32) as usize] as u32;
        (channel(c.x) << 16) | (channel(c.y) << 8) | channel(c.z)
    }

    fn one(c: Vec3, look: &Look) -> u32 {
        encode4(Vec3x4::splat(c), look)[0]
    }

    #[test]
    fn aces_by_name_is_the_old_default_curve() {
        let mut values = vec![0.0, -0.0, -1.0, 1e-9, 0.5, 1.0, 3.0, 1e6, f32::INFINITY, f32::NAN];
        values.extend((0..4000).map(|i| i as f32 * 0.0013));
        for v in values {
            let c = Vec3::new(v, v * 0.7, v * 1.3);
            assert_eq!(one(c, &aces()), encode(c), "{c:?}");
        }
        assert_eq!(plain().curve, Curve::Neutral, "neutral is the default now");
    }

    #[test]
    fn black_stays_black_and_more_light_is_never_darker() {
        for curve in Curve::ALL {
            let look = Look { curve, ..plain() };
            assert_eq!(one(Vec3::ZERO, &look), 0, "{curve:?}");
            assert_eq!(one(Vec3::splat(f32::NAN), &look), 0, "{curve:?}");
            let mut last = 0;
            for i in 0..3000 {
                let v = one(Vec3::splat(i as f32 * 0.005), &look) & 0xff;
                assert!(v >= last, "{curve:?} at {i}");
                last = v;
            }
            assert!(last >= 250, "{curve:?}: bright light is near white");
        }
    }

    #[test]
    fn neutral_keeps_base_colors_and_none_clips() {
        let neutral = Look { curve: Curve::Neutral, ..plain() };
        let none = Look { curve: Curve::None, ..plain() };
        // Khronos: a base color 0.08..0.8 under white light comes out as itself minus 0.04.
        for v in [0.1f32, 0.3, 0.5, 0.7] {
            assert_eq!(one(Vec3::splat(v), &neutral), one(Vec3::splat(v - 0.04), &none), "{v}");
        }
        assert_eq!(one(Vec3::splat(4.0), &none), 0xffffff, "above 1 is white");
        let red = one(Vec3::new(8.0, 0.0, 0.0), &neutral);
        assert!(red & 0xff > 0, "a very bright red desaturates towards white: {red:06x}");
    }

    /// `c` as the renderer stores it with `film` (pre-exposed) and tone maps it.
    fn exposed(c: Vec3, film: &Film) -> u32 {
        one(c * film.pre_scale(), &Look::new(film, None))
    }

    #[test]
    fn one_stop_up_is_twice_the_light() {
        let c = Vec3::new(0.2, 0.1, 0.05);
        assert_eq!(exposed(c, &Film { exposure: 1.0, ..Film::default() }), one(c * 2.0, &plain()));
        assert_eq!(one(c, &Look::new(&Film::default(), Some(1.0))), one(c * 2.0, &plain()), "auto's ev too");
    }

    #[test]
    fn bloom_mixes_in_by_its_strength_and_none_changes_nothing() {
        let (w, h) = (29, 11);
        let light: Vec<Vec3> = (0..w * h).map(|i| Vec3::new((i % 17) as f32 * 0.3, 0.2, (i % 5) as f32)).collect();
        let hdr: Vec<u64> = light.iter().map(|&c| half::pack4(Vec3x4::splat(c))[0]).collect();
        let mut bloom = Bloom::default();
        bloom.build(&hdr, (w, h), 0.75, 3);
        let look = plain();
        let tone = |glow: Option<(&Bloom, f32)>| {
            let mut out = vec![0; w * h];
            tone_map(&hdr, &mut out, (w, h), 3, &look, glow);
            out
        };
        let none = tone(None);
        assert_eq!(tone(Some((&bloom, 0.0))), none, "strength 0: light * 1 + glow * 0, the same bits");
        let some = tone(Some((&bloom, 0.5)));
        assert_ne!(some, none);
        // Each pixel is the light and the glow mixed half and half.
        let mut row = GlowRow::default();
        for y in 0..h {
            bloom.row(y, &mut row);
            for x in 0..w {
                let p = y * w + x;
                let glow = Vec3x4::splat(row.quad(x / 4).lane(x % 4));
                let mixed = gather(&[hdr[p]; 4]) * F4::splat(0.5) + glow * F4::splat(0.5);
                assert_eq!(some[p], encode4(mixed, &look)[0], "({x}, {y})");
            }
        }
    }

    #[test]
    fn pre_exposure_changes_no_pixel() {
        // Any exposure, white balance and curve: the light stored pre-exposed
        // (whole stops, so the halves only move their exponent) tones to the
        // pixels the same light gives with the whole film in the tone pass.
        let mut colors: Vec<Vec3> =
            (0..600).map(|i| Vec3::new(i as f32 * 0.011, 0.3, 1.0 / (1.0 + i as f32))).collect();
        colors.extend([Vec3::ZERO, Vec3::splat(1e-3), Vec3::splat(40.0)]);
        // (Kept where the halves stay normal: far below 2^-14 they lose bits either way.)
        for exposure in [-3.3f32, -2.0, -0.5, 0.5, 1.0, 3.7, 9.0] {
            for curve in Curve::ALL {
                let film = Film { exposure, curve, white_balance: 5200.0, ..Film::default() };
                assert_ne!(film.pre_stops(), 0, "{exposure}: some pre-exposure");
                let whole = Look { matrix: film.matrix(), scale: 1.0, grade: None, curve };
                for &c in &colors {
                    let stored = gather(&[half::pack4(Vec3x4::splat(c * film.pre_scale()))[0]; 4]);
                    let plain = gather(&[half::pack4(Vec3x4::splat(c))[0]; 4]);
                    let got = encode4(stored, &Look::new(&film, None))[0];
                    assert_eq!(got, encode4(plain, &whole)[0], "{exposure} {curve:?} {c:?}");
                }
            }
        }
    }

    #[test]
    fn tone_map_matches_one_quad_at_a_time_at_any_thread_count() {
        let (w, h) = (13, 7); // rows that don't split into fours
        let hdr: Vec<u64> = (0..w * h)
            .map(|i| half::pack4(Vec3x4::splat(Vec3::new(i as f32 * 0.03, 0.2, 1.0 / (1.0 + i as f32))))[0])
            .collect();
        let look = Look::new(&Film { exposure: 0.5, white_balance: 4000.0, ..Film::default() }, Some(-0.25));
        let want: Vec<u32> = hdr.iter().map(|&p| encode4(gather(&[p; 4]), &look)[0]).collect();
        for threads in [1, 3, 8] {
            let mut out = vec![0; w * h];
            tone_map(&hdr, &mut out, (w, h), threads, &look, None);
            assert_eq!(out, want, "{threads} threads");
        }
    }
}
