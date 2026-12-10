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
//! its 512 texels: a wider light takes a wider filter and more taps
//! (`filter_taps`), and every tap compares bilinearly (the card's comparison
//! sampler, done by hand so both read the same weights). A stored depth only
//! counts as a blocker when it is in front by more than the lit surface's own
//! slope across the tap's reach, so a tilted floor doesn't shadow itself.

use super::shadow::ShadowMap;
use super::spot_shadows::SpotShadows;
use super::spot_shadows::{NORMAL_TEXELS, TOWARD_TEXELS};
use crate::math::{Vec3, Vec4};

/// Taps in the blocker search and in the filter.
pub const SEARCH_TAPS: u32 = 64;
/// The filter's taps: `BASE + PER_TEXEL * radius`, between the least and the most. Each
/// tap is a bilinear comparison (2x2 texels).
pub const FILTER_BASE_TAPS: f32 = 16.0;
pub const FILTER_TAPS_PER_TEXEL: f32 = 4.0;
pub const FILTER_MIN_TAPS: f32 = 32.0;
pub const FILTER_MAX_TAPS: f32 = 96.0;
/// The blocker search reaches this many light radii from the lit point.
pub const SEARCH_REACH: f32 = 2.5;
/// The widest the search and the filter go, in texels.
pub const MAX_RADIUS: f32 = 40.0;
/// The narrowest filter, in texels: a caster thinner than a texel still gives a faint, smooth shadow.
pub const MIN_RADIUS: f32 = 1.5;
/// The smallest cosine between normal and light the surface's tilt is taken at (a grazing surface).
pub const MIN_COS: f32 = 0.1;
/// Blocker hits (of `SEARCH_TAPS`) from which the search's penumbra width is believed in full.
pub const TRUSTED_HITS: f32 = 11.0;
/// Hits below which the shadow is only partly applied.
pub const FADE_HITS: f32 = 3.0;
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
        let search = (SEARCH_REACH * soft / texel.max(1e-6)).clamp(MIN_RADIUS, MAX_RADIUS);
        // How fast the lit surface's own depth changes across the map, per texel: the tangent of the angle
        // between its normal and the light.
        let cos = n.dot(l).clamp(MIN_COS, 1.0);
        let tilt = (1.0 - cos * cos).sqrt() / cos;
        let probe = |i: u32, (sum, found): &mut (f32, u32)| {
            let (dx, dy) = tap(i, SEARCH_TAPS, turn);
            let stored = read(u + dx * search, v + dy * search);
            if depth > stored {
                // Only a caster clearly in front counts: the receiver's own surface, tilted across the search, is not one.
                let gap = p.w - t.linear(stored);
                if gap > texel * (1.0 + (dx * dx + dy * dy).sqrt() * search * tilt) {
                    *sum += p.w - gap;
                    *found += 1;
                }
            }
        };
        let mut seen = (0.0, 0u32);
        for i in 0..SEARCH_TAPS {
            probe(i, &mut seen);
        }
        let (sum, found) = seen;
        if found == 0 {
            return 1.0;
        }
        let blocker = sum / found as f32;
        let width = soft * (p.w - blocker).max(0.0) / (blocker * p.w * t.texel).max(1e-6);
        // A caster the search barely touched (a pole thin against the light) says little about the penumbra: one tap
        // on its foot would shrink the filter to nothing and leave a dark speck. With few hits the filter
        // stays as wide as the search, the smear it really is, and narrows as more taps agree.
        let trust = (found as f32 / TRUSTED_HITS).min(1.0);
        let radius = (search + (width - search) * trust).clamp(MIN_RADIUS, MAX_RADIUS);
        let count = filter_taps(radius);
        let mut lit = 0.0;
        for i in 0..count {
            let (dx, dy) = tap(i, count, turn);
            lit += map.compare(u + dx * radius, v + dy * radius, depth);
        }
        // A shadow the search only grazed (a few hits) is as faint as it is rare: it fades in with the hits, so the
        // edge of where blockers are found is not a step.
        let share = (found as f32 / FADE_HITS).min(1.0);
        1.0 - (1.0 - lit / count as f32) * share
    }
}

/// How many filter taps a filter `radius` texels wide takes: more as it widens, so
/// a wide penumbra has as little grain as a narrow one.
pub fn filter_taps(radius: f32) -> u32 {
    (FILTER_BASE_TAPS + FILTER_TAPS_PER_TEXEL * radius).clamp(FILTER_MIN_TAPS, FILTER_MAX_TAPS) as u32
}

impl ShadowMap {
    /// What the card's comparison sampler gives at map pixel (`x`, `y`): the
    /// share of the four texels around it (bilinear weights) that `depth` is not behind.
    fn compare(&self, x: f32, y: f32, depth: f32) -> f32 {
        let last = (self.size() - 1) as isize;
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |dx: isize, dy: isize| {
            let (i, j) = ((x0 as isize + dx).clamp(0, last) as usize, (y0 as isize + dy).clamp(0, last) as usize);
            if depth <= self.depth[j * self.size() + i] {
                1.0
            } else {
                0.0
            }
        };
        let top = at(0, 0) * (1.0 - tx) + at(1, 0) * tx;
        let bottom = at(0, 1) * (1.0 - tx) + at(1, 1) * tx;
        top * (1.0 - ty) + bottom * ty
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
