//! Bloom on the card, as `render::bloom` does it on the CPU: one RGBA16F
//! texture per level going down and one per level coming back up, made for
//! the whole window's size (a pane uses its top left corner), and one
//! compute dispatch per level and direction: `cs_bloom_down` from the light
//! (or the level above) into each level, then `cs_bloom_up` from the level
//! below into each level's up texture, `up * radius + level * (1 - radius)`.
//! Each group reads its pixels once into groupshared memory, so a fine pixel
//! is read about once, not once per tap. `ps_tone` then reads the first
//! level's up texture (t34). Made on the first frame with bloom and again
//! when the window's size changes; nothing is allocated per frame.

use crate::render::bloom::{half_size, level_count, MAX_LEVELS};

/// The Bloom constants' slot, and the texture slots of the source, of the
/// glow `ps_tone` reads, of the level an up pass mixes with, and of the output.
pub const CONSTANTS_SLOT: u32 = 7;
pub const SOURCE_SLOT: u32 = 33;
pub const GLOW_SLOT: u32 = 34;
pub const LEVEL_SLOT: u32 = 36;
pub const OUT_SLOT: u32 = 3;

pub const LEVEL_FORMAT: u32 = crate::sys::dxgi::FORMAT_R16G16B16A16_FLOAT;

/// Pixels per group side (`numthreads(8, 8, 1)`).
pub const GROUP: u32 = 8;

/// The Bloom constant buffer (b7), byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BloomConstants {
    pub origin: [i32; 2],
    pub size: [u32; 2],
    pub radius: f32,
    pub to: [u32; 2],
    pub pad: f32,
}

/// How many levels a pane of `size` has, and each level's size (`sizes[0]`: the pane's).
pub fn level_sizes(size: (u32, u32)) -> (usize, [(u32, u32); MAX_LEVELS + 1]) {
    let n = level_count(size.0 as usize, size.1 as usize);
    let mut sizes = [(0u32, 0u32); MAX_LEVELS + 1];
    sizes[0] = size;
    for k in 1..=n {
        let (w, h) = half_size(sizes[k - 1].0 as usize, sizes[k - 1].1 as usize);
        sizes[k] = (w as u32, h as u32);
    }
    (n, sizes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_layout() {
        // int2, uint2, radius, uint2, then 1 float of padding.
        assert_eq!(std::mem::size_of::<BloomConstants>(), 32);
    }
}
