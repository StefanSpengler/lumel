//! Where the fog's light volume (`fog_volume`) looks: its columns across
//! the picture, its slices along the view and where each column's points
//! sit in a slice. The card mirrors these (`fog_slice_depth`,
//! `fog_slice_of`, `fog_interleave` in `shaders.hlsl`).

use crate::scene::Environment;

/// The columns, rows, slices and samples of a `size` picture with the scene's fog quality.
pub fn grid(env: &Environment, (width, height): (usize, usize)) -> (usize, usize, usize, usize) {
    let (pixels, slices, samples) = env.fog.quality.grid();
    (width.div_ceil(pixels).max(1), height.div_ceil(pixels).max(1), slices, samples)
}

/// Column `i` of `n`'s centre in NDC.
pub fn column_ndc(i: usize, n: usize) -> f32 {
    (i as f32 + 0.5) / n as f32 * 2.0 - 1.0
}

/// Where column (`col`, `row`)'s points sit in their stretch of a slice, 0
/// to 1: one of nine offsets in a 3x3 tile whose rows each hold three a
/// third apart (0, 3, 6 ninths; 2, 5, 8; 1, 4, 7), so any three columns
/// side by side sample their slice evenly (interleaved sampling), and the
/// rows' different thirds keep what is left from lining up into bands.
pub fn interleave(col: usize, row: usize) -> f32 {
    const TILE: [u8; 9] = [0, 6, 3, 5, 2, 8, 7, 4, 1];
    (TILE[(row % 3) * 3 + col % 3] as f32 + 0.5) / 9.0
}

/// The depth, metres, under which slices grow no thinner ([`slice_depth`]).
pub const SLICE_NEAR: f32 = 2.0;

/// Depth of slice end `k` of `slices`, out to `far`: `n ((1 + far/n)^t - 1)`
/// with `t = k / slices` and `n` [`SLICE_NEAR`], so past a couple of metres
/// each slice is a fixed share of its depth (as a pixel is of its width)
/// and the near ones, where shafts are seen up close, are thinnest.
pub fn slice_depth(k: usize, slices: usize, far: f32) -> f32 {
    let t = k as f32 / slices as f32;
    SLICE_NEAR * ((t * (1.0 + far / SLICE_NEAR).ln()).exp() - 1.0)
}

/// Where `depth` falls among the slice ends, 0 to 1 (`slice_depth`'s inverse).
pub fn slice_of(depth: f32, far: f32) -> f32 {
    ((1.0 + depth.clamp(0.0, far) / SLICE_NEAR).ln() / (1.0 + far / SLICE_NEAR).ln()).clamp(0.0, 1.0)
}
