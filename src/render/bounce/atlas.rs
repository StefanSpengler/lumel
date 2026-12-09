//! What a surface reads of a probe: two small octahedral tiles, made from
//! what the probe holds (its harmonics and its distance map) whenever it
//! is updated, so a lookup costs two filtered reads a probe on the card
//! (`shaders.hlsl`'s `bounce_fill`, the atlas made by `cs_bounce_atlas`)
//! instead of eleven loads and the harmonics' sum (Majercik et al. 2019
//! keep their probes the same way).
//!
//! - Light: [`IRR`]x[`IRR`] texels, each the probe's irradiance toward the
//!   texel's middle (its harmonics summed there, never below zero), in half
//!   precision as the card keeps it; the fourth number says whether the
//!   probe counts (the same in every texel, so filtering keeps it).
//! - Distance: the [`OCT`]x[`OCT`] map as traced.
//!
//! Each tile has a one-texel border copied from the texels across the
//! octahedron's fold, so filtering between texels is seamless round the
//! sphere. On the card, probe (x, y, z)'s tiles are tile (x, y) of layer z
//! of two texture arrays (`Volume::atlas_size`), so a lookup finds them
//! from the probe's place with no division.

use super::volume::{oct_decode, oct_encode, FLOATS, OCT};
use crate::math::Vec3;

/// Texels along each side of a probe's light tile, inside its border.
pub const IRR: usize = 8;
/// A light tile with its border.
pub const IRR_TILE: usize = IRR + 2;
/// A distance tile with its border.
pub const DEP_TILE: usize = OCT + 2;
// The shaders count on both tiles being 10x10, so one place in a row of tiles serves both textures.
const _: () = assert!(IRR_TILE == 10 && DEP_TILE == 10);

/// One probe's two tiles, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    pub light: [[f32; 4]; IRR_TILE * IRR_TILE],
    pub depth: [[f32; 2]; DEP_TILE * DEP_TILE],
}

impl Tiles {
    /// A probe that counts nothing.
    pub fn dark() -> Tiles {
        Tiles { light: [[0.0; 4]; IRR_TILE * IRR_TILE], depth: [[0.0; 2]; DEP_TILE * DEP_TILE] }
    }

    /// The tiles of a probe holding `light` (harmonics, then whether it counts) and `depth`.
    pub fn of(light: &[f32; FLOATS], depth: &[[f32; 2]; OCT * OCT]) -> Tiles {
        let counts = if light[27] > 0.0 { 1.0 } else { 0.0 };
        let light_texels = std::array::from_fn(|t| {
            let (x, y) = inner(t % IRR_TILE, t / IRR_TILE, IRR);
            let e = irradiance(light, direction(x, y, IRR));
            [half(e.x), half(e.y), half(e.z), counts]
        });
        let depth_texels = std::array::from_fn(|t| {
            let (x, y) = inner(t % DEP_TILE, t / DEP_TILE, OCT);
            depth[y * OCT + x]
        });
        Tiles { light: light_texels, depth: depth_texels }
    }

    /// The light toward the unit `n` (filtered as the card filters), and whether the probe counts.
    pub fn light_toward(&self, n: Vec3) -> [f32; 4] {
        filtered(&self.light, IRR, oct_encode(n))
    }

    /// The mean and mean squared distance along the unit `d`.
    pub fn distance(&self, d: Vec3) -> [f32; 2] {
        filtered(&self.depth, OCT, oct_encode(d))
    }
}

/// The texel inside a tile of `n` (border included: `x`, `y` from 0 to `n + 1`)
/// that texel stands for: itself inside, else the one across the octahedron's fold.
pub fn inner(x: usize, y: usize, n: usize) -> (usize, usize) {
    let (n, mut x, mut y) = (n as i64, x as i64 - 1, y as i64 - 1);
    if y < 0 || y >= n {
        y = y.clamp(0, n - 1);
        x = n - 1 - x;
    }
    if x < 0 || x >= n {
        x = x.clamp(0, n - 1);
        y = n - 1 - y;
    }
    (x as usize, y as usize)
}

/// The middle of texel (`x`, `y`) of an `n`x`n` octahedral map, as a direction.
pub fn direction(x: usize, y: usize, n: usize) -> Vec3 {
    let at = |k: usize| (k as f32 + 0.5) / n as f32 * 2.0 - 1.0;
    oct_decode(at(x), at(y))
}

/// Harmonics `light` summed toward the unit `d`, never below zero.
fn irradiance(light: &[f32; FLOATS], d: Vec3) -> Vec3 {
    let (x, y, z) = (d.x, d.y, d.z);
    let poly = [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y];
    let mut e = Vec3::ZERO;
    for (k, p) in poly.iter().enumerate() {
        e += Vec3::new(light[3 * k], light[3 * k + 1], light[3 * k + 2]) * *p;
    }
    e.max(Vec3::ZERO)
}

/// `v` rounded to the nearest half-precision number (the card's light texels), kept below 65504.
pub fn half(v: f32) -> f32 {
    let bits = v.min(65_504.0).to_bits();
    // Round the 23-bit mantissa to 10 bits, ties to even.
    let rounded = (bits + 0x0fff + ((bits >> 13) & 1)) & !0x1fff;
    f32::from_bits(rounded)
}

/// A tile of an `n`x`n` map (with its border) read between texels at
/// octahedral `e`, as the card's filtering reads it.
fn filtered<const K: usize>(tile: &[[f32; K]], n: usize, (a, b): (f32, f32)) -> [f32; K] {
    let side = n + 2;
    // Texels from the tile's corner, less half a texel: where filtering starts.
    let u = 1.0 + (a * 0.5 + 0.5) * n as f32 - 0.5;
    let v = 1.0 + (b * 0.5 + 0.5) * n as f32 - 0.5;
    let (x0, y0) = (u.floor().clamp(0.0, n as f32) as usize, v.floor().clamp(0.0, n as f32) as usize);
    let (fx, fy) = ((u - x0 as f32).clamp(0.0, 1.0), (v - y0 as f32).clamp(0.0, 1.0));
    let at = y0 * side + x0;
    let (p, q, r, s) = (tile[at], tile[at + 1], tile[at + side], tile[at + side + 1]);
    std::array::from_fn(|k| {
        let top = p[k] + (q[k] - p[k]) * fx;
        let bottom = r[k] + (s[k] - r[k]) * fx;
        top + (bottom - top) * fy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_border_texel_stands_for_the_one_across_the_fold() {
        for n in [IRR, OCT] {
            for y in 0..n + 2 {
                for x in 0..n + 2 {
                    let (ix, iy) = inner(x, y, n);
                    assert!(ix < n && iy < n);
                    if (1..=n).contains(&x) && (1..=n).contains(&y) {
                        assert_eq!((ix, iy), (x - 1, y - 1), "inside, itself");
                    } else {
                        // Next to its own place across the fold: its direction is near the border's.
                        let outside = |k: usize| (k as f32 - 0.5) / n as f32 * 2.0 - 1.0;
                        let (a, b) = (outside(x), outside(y));
                        let wrapped = oct_decode(a.clamp(-1.0, 1.0), b.clamp(-1.0, 1.0));
                        let gap = (direction(ix, iy, n) - wrapped).length();
                        assert!(gap < 1.2, "({x}, {y}) of {n}: {gap}");
                    }
                }
            }
        }
        assert_eq!(inner(0, 0, 6), (5, 5));
        assert_eq!(inner(7, 0, 6), (0, 5));
        assert_eq!(inner(3, 0, 6), (3, 0));
        assert_eq!(inner(0, 3, 6), (0, 3));
    }

    #[test]
    fn light_reads_back_smoothly_round_the_sphere_and_counts_carry() {
        // A probe lit more from above (harmonics 0 and 1: 1 + 0.6 y).
        let mut light = [0.0; FLOATS];
        light[..6].copy_from_slice(&[1.0, 1.0, 1.0, 0.6, 0.6, 0.6]);
        light[27] = 1.0;
        let t = Tiles::of(&light, &[[2.0, 4.0]; OCT * OCT]);
        let (mut worst, mut total) = (0.0f32, 0.0f32);
        for i in 0..2000 {
            let a = i as f32 * 0.37;
            let d = Vec3::new(a.sin() * (a * 0.13).cos(), (a * 0.71).cos(), a.cos() * (a * 0.29).sin()).normalize();
            let [r, _, _, counts] = t.light_toward(d);
            assert_eq!(counts, 1.0);
            let err = (r - (1.0 + 0.6 * d.y)).abs();
            worst = worst.max(err);
            total += err;
        }
        // Eight texels a side: the octahedron's kinks between texels cost up to
        // 6% of the brightest (0.088), 2% on average (0.030), with no seams.
        // Six (Majercik et al.'s) cost 7% and 3.4% (0.110, 0.051) for the same reads.
        assert!(worst < 0.095 && total / 2000.0 < 0.033, "{worst} {}", total / 2000.0);
        assert_eq!(t.distance(Vec3::UP), [2.0, 4.0]);
        assert_eq!(Tiles::of(&[0.0; FLOATS], &[[1.0, 1.0]; OCT * OCT]).light_toward(Vec3::UP)[3], 0.0);
    }

    #[test]
    fn half_precision_rounds_to_the_nearest() {
        assert_eq!(half(1.0), 1.0);
        assert_eq!(half(1.0 + 1.0 / 4096.0), 1.0);
        assert_eq!(half(1.0 + 3.0 / 2048.0), 1.0 + 2.0 / 1024.0);
        assert!((half(0.3) - 0.3).abs() < 0.3 / 1024.0);
        assert_eq!(half(1e9), 65_504.0);
    }
}
