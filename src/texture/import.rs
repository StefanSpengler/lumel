//! Import: PNG bytes become a [`Texture`] both renderers use, the same bits
//! on every PC. The steps: decode to 8-bit RGBA (`png`), take the color to
//! linear light, build every mip level in linear light with one fixed
//! filter, and store each level's color sRGB-encoded with linear alpha.
//!
//! Rules this module picks:
//! - Level 0 is the image's own texels, unchanged.
//! - Each next level is `max(1, n / 2)` on each side (the Direct3D rule), down to 1x1.
//! - The filter is an area-weighted box: each new texel covers exactly
//!   `n / m` old texels along a side, so an even side averages pairs and an
//!   odd side spreads three texels with whole-number weights (5 to 2 uses
//!   2, 2, 1 for the first texel and 1, 2, 2 for the second). Nothing is
//!   dropped and nothing counts twice. A side already 1 stays 1.
//! - Color is averaged weighted by alpha, so invisible texels don't bleed
//!   their color into the edge of a cutout; a fully clear texel takes the
//!   plain average. Alpha is averaged as it is, then each level's alpha is
//!   scaled so that as much of it is at or above [`COVERAGE_AT`] as of
//!   level 0 (`alpha_scale`): a cutout's leaves keep their fill far away.
//! - Each level is made from the one before, kept in `f32` linear light (not
//!   from the rounded 8-bit level), adding taps in a fixed order.
//! - sRGB to linear uses the exact sRGB curve, computed with only `+ - * /`
//!   (a fixed Newton iteration for the 2.4 power), so no math library can
//!   make two PCs differ. Encoding rounds to the nearest 8-bit sRGB value.

use super::{Mip, Texture};
use crate::png;
use std::sync::OnceLock;

/// Largest side of an image accepted as a texture (the whole chain in
/// linear light for 4096x4096 needs about 90 MB while importing).
pub const MAX_SIDE: usize = 4096;

/// Imports PNG file bytes as a texture with its full mip chain.
pub fn import(bytes: &[u8]) -> Result<Texture, String> {
    let image = decode(bytes)?;
    Ok(from_rgba(image.width as u32, image.height as u32, image.pixels))
}

/// Decodes PNG file bytes that can be a texture, without making the mips
/// (what `check` needs to know). A picture over [`MAX_SIDE`] is turned away
/// from its header, before any data is unpacked.
pub fn decode(bytes: &[u8]) -> Result<png::Rgba, String> {
    png::decode_rgba_within(bytes, MAX_SIDE)
}

/// A texture from 8-bit RGBA texels (sRGB color, straight alpha, rows top to
/// bottom): this level 0 and every level below it.
pub fn from_rgba(width: u32, height: u32, texels: Vec<[u8; 4]>) -> Texture {
    assert!(width > 0 && height > 0, "a texture needs at least one texel");
    assert_eq!(texels.len(), (width * height) as usize, "texels don't match the size");
    let table = &tables().linear;
    let mut mips = vec![Mip { width, height, texels }];
    if (width, height) == (1, 1) {
        return Texture { mips };
    }
    let first = &mips[0];
    let alphas: [f32; 256] = std::array::from_fn(|a| a as f32 / 255.0);
    let at = |x: usize, y: usize| {
        let t = first.texels[y * width as usize + x];
        [table[t[0] as usize], table[t[1] as usize], table[t[2] as usize], alphas[t[3] as usize]]
    };
    let goal = coverage(first.texels.iter().map(|t| alphas[t[3] as usize]), 1.0);
    let mut level = shrink(width as usize, height as usize, at);
    loop {
        mips.push(encode(&level, alpha_scale(&level, goal)));
        if (level.width, level.height) == (1, 1) {
            return Texture { mips };
        }
        let source = &level;
        level = shrink(level.width, level.height, |x, y| source.texels[y * source.width + x]);
    }
}

/// What an image holds, which decides how its mips are made and how it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Colors (sRGB): [`from_rgba`].
    Color,
    /// Numbers (an occlusion or metal/rough map): each byte is its value
    /// over 255, mips plain averages; read as `UNORM` ([`data_from_rgba`]).
    Data,
    /// A tangent-space normal map: [`normals_from_rgba`].
    Normal,
}

/// Imports PNG file bytes as a texture of `kind`.
pub fn import_as(kind: Kind, bytes: &[u8]) -> Result<Texture, String> {
    let image = decode(bytes)?;
    Ok(from_rgba_as(kind, image.width as u32, image.height as u32, image.pixels))
}

/// A texture of `kind` from decoded texels.
pub fn from_rgba_as(kind: Kind, width: u32, height: u32, texels: Vec<[u8; 4]>) -> Texture {
    match kind {
        Kind::Color => from_rgba(width, height, texels),
        Kind::Data => data_from_rgba(width, height, texels),
        Kind::Normal => normals_from_rgba(width, height, texels),
    }
}

/// A data texture: level 0 the bytes as they are, each level below the
/// plain area-weighted average of the one above (kept in `f32`), rounded.
pub fn data_from_rgba(width: u32, height: u32, texels: Vec<[u8; 4]>) -> Texture {
    chain(width, height, texels, |t| t.map(|b| b as f32 / 255.0), |v| v)
}

/// A normal map (OpenGL style: +X right, +Y up, `rgb = n * 0.5 + 0.5`):
/// level 0 as it is but alpha 255; each level below holds the average of
/// the level-0 unit normals it covers, its direction in RGB and its length
/// in alpha. A short average means the normals under one texel disagree:
/// shading turns that into extra roughness (Toksvig's idea, as
/// `render::surface` reads it), so a bumpy surface far away keeps its
/// sheen instead of sparkling or turning mirror-smooth.
pub fn normals_from_rgba(width: u32, height: u32, mut texels: Vec<[u8; 4]>) -> Texture {
    for t in &mut texels {
        t[3] = 255;
    }
    let unit = |t: [u8; 4]| {
        let v = [t[0], t[1], t[2]].map(|b| b as f32 / 255.0 * 2.0 - 1.0);
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if len > 0.0 {
            [v[0] / len, v[1] / len, v[2] / len, 1.0]
        } else {
            [0.0, 0.0, 1.0, 1.0]
        }
    };
    let pack = |v: [f32; 4]| {
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let d = if len > 0.0 { [v[0] / len, v[1] / len, v[2] / len] } else { [0.0, 0.0, 1.0] };
        [d[0] * 0.5 + 0.5, d[1] * 0.5 + 0.5, d[2] * 0.5 + 0.5, len]
    };
    chain(width, height, texels, unit, pack)
}

/// Level 0 as given, then each level down from the one above with a plain
/// average of `read` values (in `f32`), stored as bytes of `store` (each 0 to 1).
fn chain(
    width: u32,
    height: u32,
    texels: Vec<[u8; 4]>,
    read: impl Fn([u8; 4]) -> [f32; 4],
    store: impl Fn([f32; 4]) -> [f32; 4],
) -> Texture {
    assert!(width > 0 && height > 0, "a texture needs at least one texel");
    assert_eq!(texels.len(), (width * height) as usize, "texels don't match the size");
    let byte = |v: f32| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    let mut level =
        Linear { width: width as usize, height: height as usize, texels: texels.iter().map(|&t| read(t)).collect() };
    let mut mips = vec![Mip { width, height, texels }];
    while (level.width, level.height) != (1, 1) {
        let source = &level;
        level = average(level.width, level.height, |x, y| source.texels[y * source.width + x]);
        let texels = level.texels.iter().map(|&v| store(v).map(byte)).collect();
        mips.push(Mip { width: level.width as u32, height: level.height as u32, texels });
    }
    Texture { mips }
}

/// The next level down: each texel the plain area-weighted average of what it covers.
fn average(width: usize, height: usize, at: impl Fn(usize, usize) -> [f32; 4]) -> Linear {
    let total = (width * height) as f32;
    if width % 2 == 0 && height % 2 == 0 {
        // Even sides: a 2x2 block, one weight, the same sums in the same order.
        let (half_w, half_h) = (width / 2, height / 2);
        let w = (half_w as u32 * half_h as u32) as f32;
        let mut texels = Vec::with_capacity(half_w * half_h);
        for y in 0..half_h {
            for x in 0..half_w {
                let mut sum = [0.0f32; 4];
                for (tx, ty) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                    let t = at(tx, ty);
                    for c in 0..4 {
                        sum[c] += w * t[c];
                    }
                }
                texels.push(sum.map(|s| s / total));
            }
        }
        return Linear { width: half_w, height: half_h, texels };
    }
    average_taps(width, height, at)
}

/// [`average`] through the tap lists, for any sides.
fn average_taps(width: usize, height: usize, at: impl Fn(usize, usize) -> [f32; 4]) -> Linear {
    let total = (width * height) as f32;
    let (across, down) = (taps(width), taps(height));
    let mut texels = Vec::with_capacity(across.len() * down.len());
    for row in &down {
        for column in &across {
            let mut sum = [0.0f32; 4];
            for &(y, wy) in row {
                for &(x, wx) in column {
                    let t = at(x, y);
                    let w = (wx * wy) as f32;
                    for c in 0..4 {
                        sum[c] += w * t[c];
                    }
                }
            }
            texels.push(sum.map(|s| s / total));
        }
    }
    Linear { width: across.len(), height: down.len(), texels }
}

/// A level in linear light, straight alpha.
struct Linear {
    width: usize,
    height: usize,
    texels: Vec<[f32; 4]>,
}

/// For each texel of the smaller side: the old texels it covers and how
/// much of each, in units where one new texel covers `n` (see the module notes).
fn taps(n: usize) -> Vec<Vec<(usize, u32)>> {
    let m = (n / 2).max(1);
    (0..m)
        .map(|i| {
            let (start, end) = (i * n, (i + 1) * n);
            (start / m..end.div_ceil(m))
                .map(|j| (j, (end.min((j + 1) * m) - start.max(j * m)) as u32))
                .filter(|&(_, w)| w > 0)
                .collect()
        })
        .collect()
}

/// The next level down from a `width` x `height` level read through `at`.
fn shrink(width: usize, height: usize, at: impl Fn(usize, usize) -> [f32; 4]) -> Linear {
    if width % 2 == 0 && height % 2 == 0 {
        return shrink_halves(width, height, at);
    }
    shrink_taps(width, height, at)
}

/// [`shrink`] through the tap lists, for any sides.
fn shrink_taps(width: usize, height: usize, at: impl Fn(usize, usize) -> [f32; 4]) -> Linear {
    let (across, down) = (taps(width), taps(height));
    let total = (width * height) as f32; // the weights of one new texel add up to this
    let mut texels = Vec::with_capacity(across.len() * down.len());
    for row in &down {
        for column in &across {
            let (mut alpha, mut weighted, mut plain) = (0.0f32, [0.0f32; 3], [0.0f32; 3]);
            for &(y, wy) in row {
                for &(x, wx) in column {
                    let t = at(x, y);
                    let w = (wx * wy) as f32;
                    alpha += w * t[3];
                    for c in 0..3 {
                        weighted[c] += w * t[3] * t[c];
                        plain[c] += w * t[c];
                    }
                }
            }
            let color = if alpha > 0.0 { weighted.map(|c| c / alpha) } else { plain.map(|c| c / total) };
            texels.push([color[0], color[1], color[2], alpha / total]);
        }
    }
    Linear { width: across.len(), height: down.len(), texels }
}

/// [`shrink`] for even sides, where each new texel covers a 2x2 block with
/// one weight: the same sums in the same order, without the tap lists.
fn shrink_halves(width: usize, height: usize, at: impl Fn(usize, usize) -> [f32; 4]) -> Linear {
    let (half_w, half_h) = (width / 2, height / 2);
    let w = (half_w as u32 * half_h as u32) as f32;
    let total = (width * height) as f32;
    let mut texels = Vec::with_capacity(half_w * half_h);
    for y in 0..half_h {
        for x in 0..half_w {
            let (mut alpha, mut weighted, mut plain) = (0.0f32, [0.0f32; 3], [0.0f32; 3]);
            for (tx, ty) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                let t = at(tx, ty);
                alpha += w * t[3];
                for c in 0..3 {
                    weighted[c] += w * t[3] * t[c];
                    plain[c] += w * t[c];
                }
            }
            let color = if alpha > 0.0 { weighted.map(|c| c / alpha) } else { plain.map(|c| c / total) };
            texels.push([color[0], color[1], color[2], alpha / total]);
        }
    }
    Linear { width: half_w, height: half_h, texels }
}

/// The alpha a cutout is assumed to test against when the mips keep their
/// coverage: glTF's default `alphaCutoff`, and what most images are made for.
pub const COVERAGE_AT: f32 = 0.5;

/// The share of `alphas`, each times `scale`, at or above [`COVERAGE_AT`].
fn coverage(alphas: impl ExactSizeIterator<Item = f32>, scale: f32) -> f32 {
    let n = alphas.len() as f32;
    alphas.filter(|&a| a * scale >= COVERAGE_AT).count() as f32 / n
}

/// What a level's alpha is times so a cutout at [`COVERAGE_AT`] covers the
/// same share of it as of level 0 (`goal`), after Castaño ("Computing
/// alpha mipmaps", 2010): averaging thins alpha out, so without it a
/// cutout's leaves and wires shrink and vanish in the distance. Found by
/// halving the range 24 times (plain `f32` maths: the same bits on every
/// PC); 1 when the level already covers its share, so an image without
/// see-through texels keeps its alpha.
fn alpha_scale(level: &Linear, goal: f32) -> f32 {
    let alphas = || level.texels.iter().map(|t| t[3]);
    if coverage(alphas(), 1.0) == goal {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0 / COVERAGE_AT * 8.0);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if coverage(alphas(), mid) < goal {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // Alphas come in steps, so coverage jumps: take the side nearer the goal.
    match goal - coverage(alphas(), lo) < coverage(alphas(), hi) - goal {
        true => lo,
        false => hi,
    }
}

/// A level as 8-bit texels: color sRGB-encoded, alpha times `alpha_scale` (at most 1).
fn encode(level: &Linear, alpha_scale: f32) -> Mip {
    let tables = tables();
    let to_srgb = |v: f32| tables.to_srgb(v);
    let alpha = |a: f32| ((a * alpha_scale).min(1.0) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    let texels = level.texels.iter().map(|t| [to_srgb(t[0]), to_srgb(t[1]), to_srgb(t[2]), alpha(t[3])]).collect();
    Mip { width: level.width as u32, height: level.height as u32, texels }
}

struct Tables {
    /// Linear light of each 8-bit sRGB value.
    linear: [f32; 256],
    /// Linear light halfway between sRGB values k and k + 1: a value at or
    /// above `thresholds[k]` encodes to k + 1 or more.
    thresholds: [f32; 255],
    /// For values 0 to 1 by the top 16 bits of their `f32` bits (which sort
    /// like the values): how many thresholds are at or below the smallest
    /// value with those bits. A value then needs at most a step or two.
    start: Vec<u8>,
}

/// One past the last `start` entry: the top 16 bits of 1.0.
const BUCKETS: usize = (0x3f80_0000 >> 16) + 1;

impl Tables {
    /// The nearest 8-bit sRGB value of linear light `v`: how many thresholds are at or below it.
    fn to_srgb(&self, v: f32) -> u8 {
        let bits = v.to_bits();
        let bucket = (bits >> 16) as usize;
        if bucket >= BUCKETS {
            // Above 1, negative (including -0.0) or not a number.
            return self.thresholds.partition_point(|&t| t <= v) as u8;
        }
        let mut k = self.start[bucket] as usize;
        while k < 255 && self.thresholds[k] <= v {
            k += 1;
        }
        k as u8
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let thresholds: [f32; 255] = std::array::from_fn(|k| to_linear((k as f64 + 0.5) / 255.0) as f32);
        let start = (0..BUCKETS)
            .map(|b| thresholds.partition_point(|&t| t <= f32::from_bits((b as u32) << 16)) as u8)
            .collect();
        Tables { linear: std::array::from_fn(|k| to_linear(k as f64 / 255.0) as f32), thresholds, start }
    })
}

/// The sRGB curve from an encoded value in 0..1 to linear light.
fn to_linear(s: f64) -> f64 {
    if s <= 0.04045 {
        return s / 12.92;
    }
    let y = (s + 0.055) / 1.055;
    let square = y * y;
    // y^2.4 = y^2 * fifth root of y^2. Newton from 1 comes down to the root
    // from above; 60 steps is far more than enough for every y in (0.08, 1].
    let mut r = 1.0f64;
    for _ in 0..60 {
        let r4 = (r * r) * (r * r);
        r = (4.0 * r + square / r4) / 5.0;
    }
    square * r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv(texture: &Texture) -> u64 {
        let bytes = texture.mips.iter().flat_map(|m| m.texels.iter().flatten().copied());
        bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    /// A picture with gradients, hard edges, noise and see-through parts.
    fn picture(width: u32, height: u32) -> Vec<[u8; 4]> {
        (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let noise = (i.wrapping_mul(2_654_435_761) >> 24) as u8;
                [
                    (x * 255 / width) as u8,
                    (y * 255 / height) as u8,
                    noise,
                    if (x / 3 + y / 5) % 4 == 0 { 0 } else { 255 },
                ]
            })
            .collect()
    }

    #[test]
    fn the_srgb_curve_matches_the_standard_and_round_trips() {
        let table = &tables().linear;
        for (k, &linear) in table.iter().enumerate() {
            let wanted = {
                let s = k as f64 / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            assert!((linear as f64 - wanted).abs() < 1e-7, "{k}: {linear} vs {wanted}");
            let back = tables().thresholds.partition_point(|&t| t <= linear);
            assert_eq!(back, k, "encoding the linear value of {k} gives {k} back");
        }
        assert_eq!((table[0], table[255]), (0.0, 1.0));
    }

    #[test]
    fn sizes_halve_down_to_one_by_one_and_odd_sides_round_down() {
        let sizes = |w, h| from_rgba(w, h, picture(w, h)).mips.iter().map(|m| (m.width, m.height)).collect::<Vec<_>>();
        assert_eq!(sizes(8, 2), [(8, 2), (4, 1), (2, 1), (1, 1)]);
        assert_eq!(sizes(5, 3), [(5, 3), (2, 1), (1, 1)]);
        assert_eq!(sizes(1, 1), [(1, 1)]);
        assert_eq!(sizes(1, 7), [(1, 7), (1, 3), (1, 1)]);
        let texture = from_rgba(13, 6, picture(13, 6));
        assert_eq!(texture.mips[0].texels, picture(13, 6), "level 0 is the image itself");
    }

    #[test]
    fn odd_sides_spread_each_texel_by_how_much_it_covers() {
        assert_eq!(taps(4), [vec![(0, 2), (1, 2)], vec![(2, 2), (3, 2)]]);
        assert_eq!(taps(5), [vec![(0, 2), (1, 2), (2, 1)], vec![(2, 1), (3, 2), (4, 2)]]);
        assert_eq!(taps(3), [vec![(0, 1), (1, 1), (2, 1)]]);
        assert_eq!(taps(1), [vec![(0, 1)]]);
        for n in 1..300 {
            let all = taps(n);
            assert!(all.iter().all(|t| t.iter().map(|&(_, w)| w as usize).sum::<usize>() == n), "{n}");
            let mut used = vec![0; n];
            for &(j, w) in all.iter().flatten() {
                used[j] += w as usize;
            }
            assert!(used.iter().all(|&u| u == (n / 2).max(1)), "{n}: every old texel counts the same");
        }
    }

    #[test]
    fn black_and_white_average_in_linear_light() {
        // Half black, half white is 50% light: sRGB 188, not 128.
        let texture = from_rgba(2, 2, vec![[0, 0, 0, 255], [255, 255, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255]]);
        assert_eq!(texture.mips[1], Mip { width: 1, height: 1, texels: vec![[188, 188, 188, 255]] });
        // Three texels: 1/3 white is sRGB 156 (linear 0.3333).
        let texture = from_rgba(3, 1, vec![[0, 0, 0, 255], [255, 255, 255, 255], [0, 0, 0, 255]]);
        assert_eq!(texture.mips[1].texels, [[156, 156, 156, 255]]);
    }

    #[test]
    fn clear_texels_lend_no_color_but_count_for_alpha() {
        let texture = from_rgba(2, 1, vec![[200, 10, 10, 255], [0, 255, 0, 0]]);
        assert_eq!(texture.mips[1].texels, [[200, 10, 10, 128]], "red stays red, half covered");
        let clear = from_rgba(2, 1, vec![[255, 255, 255, 0], [0, 0, 0, 0]]);
        assert_eq!(clear.mips[1].texels, [[188, 188, 188, 0]], "all clear: the plain average");
    }

    #[test]
    fn the_last_level_is_the_whole_image_averaged() {
        // A 6x4 of one color with alpha 51 everywhere stays that color all the way down.
        let texture = from_rgba(6, 4, vec![[90, 140, 210, 51]; 24]);
        assert!(texture.mips.iter().all(|m| m.texels.iter().all(|&t| t == [90, 140, 210, 51])));
        // Two colors, a quarter and three quarters of an 8x8: linear 0.25 * 1 = 0.25 -> 137.
        let mut texels = vec![[0, 0, 0, 255]; 64];
        texels[..16].fill([255, 255, 255, 255]);
        let last = from_rgba(8, 8, texels).mips.pop().unwrap();
        assert_eq!(last, Mip { width: 1, height: 1, texels: vec![[137, 137, 137, 255]] });
    }

    /// Foliage: 30% of the texels solid, scattered (a fixed hash), the rest clear.
    pub(crate) fn foliage(n: u32) -> Vec<[u8; 4]> {
        let solid = |i: u32| (i.wrapping_mul(2_654_435_761) >> 16) % 100 < 30;
        (0..n * n).map(|i| [40, 120, 30, if solid(i) { 255 } else { 0 }]).collect()
    }

    fn covered(alphas: impl ExactSizeIterator<Item = f32>) -> f32 {
        coverage(alphas, 1.0)
    }

    #[test]
    fn mips_keep_what_a_cutout_covers() {
        let texels = foliage(64);
        let t = from_rgba(64, 64, texels.clone());
        let bytes = |m: &Mip| covered(m.texels.iter().map(|t| t[3] as f32 / 255.0).collect::<Vec<_>>().into_iter());
        let goal = bytes(&t.mips[0]);
        assert!((goal - 0.3).abs() < 0.03, "{goal}");
        // Alpha averaged as it is (no scale): the leaves thin out level by level.
        let mut plain = Vec::new();
        let mut level = Linear {
            width: 64,
            height: 64,
            texels: texels.iter().map(|t| [0.0, 0.0, 0.0, t[3] as f32 / 255.0]).collect(),
        };
        for _ in 1..=3 {
            let source = &level;
            level = shrink(level.width, level.height, |x, y| source.texels[y * source.width + x]);
            plain.push(covered(level.texels.iter().map(|t| t[3]).collect::<Vec<_>>().into_iter()));
        }
        assert!(plain[2] < 0.05, "8x8, plain: {plain:?}");
        // Kept: every level of 64 texels or more covers about level 0's share
        // (a level's alphas come in steps, so its coverage does too).
        for k in 1..=3 {
            let c = bytes(&t.mips[k]);
            assert!((c - goal).abs() < 0.1, "level {k}: {c} (plain {})", plain[k - 1]);
        }
        // An image with no see-through texels keeps alpha 255 everywhere.
        let solid = from_rgba(16, 16, vec![[10, 20, 30, 255]; 256]);
        assert!(solid.mips.iter().all(|m| m.texels.iter().all(|t| t[3] == 255)));
    }

    #[test]
    fn the_same_bytes_give_the_same_mips_everywhere() {
        let png = png::encode_rgba(37, 21, &picture(37, 21));
        let (a, b) = (import(&png).unwrap(), import(&png).unwrap());
        assert_eq!(a, b);
        assert_eq!(a.mips.len(), 6);
        // Pinned: a change here changes every texture on every PC.
        assert_eq!(fnv(&a), PINNED, "{:#x}", fnv(&a));
    }

    // Moved once on purpose: the mips' alpha keeps its coverage (`alpha_scale`).
    const PINNED: u64 = 0x775d_266f_3334_0f95;

    #[test]
    fn the_quick_paths_give_the_same_bits_as_the_tap_lists() {
        // Even sides take a 2x2 path; it must match the general one to the bit.
        let bits = |l: &Linear| l.texels.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>();
        for (w, h) in [(2, 2), (8, 6), (64, 32), (130, 2)] {
            let p = picture(w as u32, h as u32);
            let table = &tables().linear;
            let at = |x: usize, y: usize| {
                let t = p[y * w + x];
                [table[t[0] as usize], table[t[1] as usize], table[t[2] as usize], t[3] as f32 / 255.0]
            };
            assert_eq!(bits(&shrink(w, h, at)), bits(&shrink_taps(w, h, at)), "{w}x{h}");
            assert_eq!(bits(&average(w, h, at)), bits(&average_taps(w, h, at)), "{w}x{h}");
        }
        // The sRGB encoding by buckets counts the thresholds exactly as a search does.
        let t = tables();
        let search = |v: f32| t.thresholds.partition_point(|&th| th <= v) as u8;
        let mut values: Vec<f32> = t.thresholds.iter().flat_map(|&th| [th, th.next_down(), th.next_up()]).collect();
        values.extend((0..=200_000u32).map(|i| i as f32 / 200_000.0));
        values.extend([0.0, -0.0, -1.0, 1.0, 1.5, f32::NAN, f32::INFINITY, f32::MIN_POSITIVE, 1e-30]);
        for v in values {
            assert_eq!(t.to_srgb(v), search(v), "{v:e}");
        }
    }

    #[test]
    fn data_mips_are_plain_averages_of_the_bytes() {
        // Black and white average to 128 as numbers (a color image would give 188).
        let t = data_from_rgba(2, 1, vec![[0, 0, 0, 0], [255, 255, 255, 255]]);
        assert_eq!(t.mips[1].texels, [[128, 128, 128, 128]]);
        assert_eq!(t.mips[0].texels, [[0, 0, 0, 0], [255, 255, 255, 255]], "level 0 as it is");
    }

    #[test]
    fn normal_mips_keep_the_direction_and_the_length_of_the_average() {
        // Two normals tilted 45 degrees left and right average straight up, length cos 45.
        let (l, r) = ([38, 128, 218, 7], [218, 128, 218, 9]);
        let t = normals_from_rgba(2, 1, vec![l, r]);
        assert_eq!(t.mips[0].texels, [[38, 128, 218, 255], [218, 128, 218, 255]], "alpha: full length");
        let [x, y, z, a] = t.mips[1].texels[0];
        assert_eq!((x, y, z), (128, 128, 255), "straight up");
        assert!((a as f32 / 255.0 - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01, "{a}");
        // A flat map stays flat and full length all the way down.
        let flat = normals_from_rgba(4, 4, vec![[128, 128, 255, 255]; 16]);
        assert!(flat.mips.iter().all(|m| m.texels.iter().all(|&t| t == [128, 128, 255, 255])));
    }

    #[test]
    fn bad_images_give_clear_errors() {
        assert!(import(b"not a png").unwrap_err().contains("not a PNG"));
        let wide = png::encode_rgba(4097, 1, &vec![[0; 4]; 4097]);
        assert!(import(&wide).unwrap_err().contains("each side 1 to 4096"));
    }

    /// A PNG file of these chunks, checksums worked out here.
    fn chunks(list: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let crc = |data: &[u8]| {
            !data.iter().fold(!0u32, |c, &b| {
                (0..8).fold(c ^ b as u32, |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg()))
            })
        };
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in list {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let body = [&kind[..], data].concat();
            out.extend_from_slice(&body);
            out.extend_from_slice(&crc(&body).to_be_bytes());
        }
        out
    }

    #[test]
    fn a_too_big_image_is_turned_away_from_its_header_before_any_data_is_unpacked() {
        // 8192x8192 16-bit RGBA would unpack to about 1.3 GB. The data here isn't even
        // zlib: an error about the size (not the data) shows it was never looked at.
        let mut header = 8192u32.to_be_bytes().repeat(2);
        header.extend_from_slice(&[16, 6, 0, 0, 0]);
        let png = chunks(&[(b"IHDR", &header), (b"IDAT", b"never unpacked"), (b"IEND", &[])]);
        assert!(png::decode_rgba(&png).unwrap_err().contains("not zlib"), "a picture may be that big");
        for err in [import(&png).unwrap_err(), decode(&png).unwrap_err()] {
            assert!(err.contains("8192x8192 picture is not supported (each side 1 to 4096"), "{err}");
        }
    }
}
