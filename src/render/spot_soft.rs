//! Shadows of an area light that softens with its size and distance: the
//! lookup of a shadowed spot's tile (`spot_shadows`) when the lamp has a size
//! (`area`). Percentage-closer soft shadows (Fernando, 2005): a blocker
//! search finds how far in front of the lit point the shadow's caster is,
//! the penumbra's width follows from similar triangles (light size times the
//! gap between receiver and blocker over the blocker's distance), and a
//! filter of that width over the map gives the light's share. Contact points
//! stay sharp and the shadow softens as the caster moves away, as it does
//! in life; a light of size 0 never comes here.
//!
//! The taps are a Vogel spiral (a fixed pattern) turned by an angle that
//! is a hash of the lit point's place to 2 mm, so the noise is a pure
//! function of what is lit: no frame number, no clock, nothing that crawls
//! when the camera moves, and the card reads the same maps the same way
//! (`spot_soft` in `shaders.hlsl`). The map has no more detail than
//! its 512 texels: a wider light takes a wider filter, not more taps.

use super::spot_shadows::SpotShadows;
use super::spot_shadows::{NORMAL_TEXELS, TOWARD_TEXELS};
use crate::math::{Vec3, Vec4};

/// Taps in the blocker search and in the filter.
pub const SEARCH_TAPS: u32 = 16;
pub const FILTER_TAPS: u32 = 32;
/// The widest the search and the filter go, in texels.
pub const MAX_RADIUS: f32 = 40.0;
/// The narrowest filter, in texels.
pub const MIN_RADIUS: f32 = 1.0;
/// The golden angle, which spreads a spiral's taps evenly.
const GOLDEN: f32 = 2.399_963_3;
/// Places per metre the noise changes at.
const GRAIN: f32 = 512.0;

/// A hash of three whole numbers, 0 to 1 (as `fog_hash` in `shaders.hlsl`).
pub fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
}

/// Tap `i` of `count`: a point of the unit disk, the spiral turned by `turn`.
fn tap(i: u32, count: u32, turn: f32) -> (f32, f32) {
    let r = ((i as f32 + 0.5) / count as f32).sqrt();
    let (s, c) = (i as f32 * GOLDEN + turn).sin_cos();
    (c * r, s * r)
}

impl SpotShadows {
    /// How much of the area light with tile `tile` and half size `soft` (metres)
    /// reaches `world` (unit normal `n`; `l` the unit direction to the light,
    /// `d` the distance): 0 to 1, as `lit` but with a penumbra.
    pub fn lit_soft(&self, tile: u8, world: Vec3, n: Vec3, l: Vec3, d: f32, soft: f32) -> f32 {
        let (t, map) = (&self.tiles[tile as usize], &self.maps[tile as usize]);
        let step = d * t.texel;
        let at = world + n * (step * NORMAL_TEXELS) + l * (step * TOWARD_TEXELS);
        let p = map.light_vp().transform(Vec4::point(at));
        if p.w <= 0.0 {
            return 1.0;
        }
        let size = map.size() as f32;
        let (u, v) = ((p.x / p.w + 1.0) * 0.5 * size, (1.0 - p.y / p.w) * 0.5 * size);
        let depth = p.z / p.w * 0.5 + 0.5;
        if !(0.0..size).contains(&u) || !(0.0..size).contains(&v) || depth > 1.0 {
            return 1.0;
        }
        let read = |x: f32, y: f32| -> f32 {
            let last = (map.size() - 1) as isize;
            let (x, y) = ((x.floor() as isize).clamp(0, last) as usize, (y.floor() as isize).clamp(0, last) as usize);
            map.depth[y * map.size() + x]
        };
        let turn = std::f32::consts::TAU * hash_at(world);
        // The texel's width at the lit point's depth.
        let texel = p.w * t.texel;
        let search = (1.5 * soft / texel.max(1e-6)).clamp(MIN_RADIUS, MAX_RADIUS);
        let (mut sum, mut found) = (0.0, 0u32);
        for i in 0..SEARCH_TAPS {
            let (dx, dy) = tap(i, SEARCH_TAPS, turn);
            let stored = read(u + dx * search, v + dy * search);
            if depth > stored {
                sum += t.linear(stored);
                found += 1;
            }
        }
        if found == 0 {
            return 1.0;
        }
        let blocker = sum / found as f32;
        let width = soft * (p.w - blocker).max(0.0) / (blocker * p.w * t.texel).max(1e-6);
        let radius = width.clamp(MIN_RADIUS, MAX_RADIUS);
        let mut lit = 0.0;
        for i in 0..FILTER_TAPS {
            let (dx, dy) = tap(i, FILTER_TAPS, turn);
            if depth <= read(u + dx * radius, v + dy * radius) {
                lit += 1.0;
            }
        }
        lit / FILTER_TAPS as f32
    }
}

/// The hash the taps turn by, from where the lit point is.
fn hash_at(world: Vec3) -> f32 {
    let q = |v: f32| (v * GRAIN).floor() as i32;
    hash(q(world.x), q(world.y), q(world.z))
}

#[cfg(test)]
#[path = "spot_soft_tests.rs"]
mod tests;
