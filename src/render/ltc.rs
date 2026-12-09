//! The table that lets area lights have highlights shaped by the light:
//! linearly transformed cosines (Heitz, Dupuy, Hill, Neubelt, SIGGRAPH 2016).
//! For a view angle and a roughness it holds the 3x3 matrix that turns the
//! clamped cosine into the surface model's highlight lobe (`brdf`), plus the
//! lobe's weight and its Fresnel-weighted weight, so a light's polygon,
//! transformed by the matrix, integrates in closed form (`area`).
//!
//! 32 x 32 cells, fitted once by `ltc_fit` (test only, "How to rebuild the
//! table") and kept as `ltc_table.bin`, six `f32` per cell: `a`, `b`, `d`
//! (the inverse matrix `[[a, 0, b], [0, 1, 0], [0, 0, d]]`, up to a scale
//! that doesn't matter), the weight, the Fresnel weight and one spare.
//! Columns run over `sqrt(1 - n·v)`, rows over `sqrt((r - MIN) / (1 - MIN))`
//! of the perceptual roughness `r`, which spends the cells where the lobe
//! changes fastest. The card reads the same cells after the split-sum table
//! (t41, `dfg_table`; [`gpu_cells`]) and blends them in [`lookup`]'s order.

use super::brdf::{dfg, MIN_ROUGHNESS};
use std::sync::OnceLock;

/// Cells along each side.
pub const SIZE: usize = 32;
/// Floats in a cell.
pub const FLOATS: usize = 6;
/// The nearest to grazing a table column fits (the fit has no `n·v` of 0).
#[cfg(test)]
const MIN_COS: f32 = 0.02;

/// The `n·v` of column `i`.
#[cfg(test)]
pub fn cos_of(i: usize) -> f32 {
    let s = i as f32 / (SIZE - 1) as f32;
    (1.0 - s * s).max(MIN_COS)
}

/// The perceptual roughness of row `j`.
#[cfg(test)]
pub fn rough_of(j: usize) -> f32 {
    let t = j as f32 / (SIZE - 1) as f32;
    MIN_ROUGHNESS + (1.0 - MIN_ROUGHNESS) * t * t
}

/// What the table gives at one view and roughness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The inverse matrix `[[a, 0, b], [0, 1, 0], [0, 0, d]]`.
    pub a: f32,
    pub b: f32,
    pub d: f32,
    /// The lobe's weight: `∫ f cos` over the hemisphere, without Fresnel.
    pub mag: f32,
    /// The same weighted by Schlick's `(1 - v·h)^5`.
    pub fres: f32,
}

fn cells() -> &'static [f32] {
    static CELLS: OnceLock<Vec<f32>> = OnceLock::new();
    CELLS.get_or_init(|| {
        let bytes = include_bytes!("ltc_table.bin");
        bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    })
}

/// The table at `n·v` and perceptual roughness `r`, bilinear between the four
/// cells around it. `shaders.hlsl`'s `ltc_lookup` does the same operations in
/// the same order.
// max then min, not clamp: NaN becomes 0 as `saturate` does on the card.
#[allow(clippy::manual_clamp)]
pub fn lookup(nov: f32, r: f32) -> Fit {
    let last = (SIZE - 1) as f32;
    let s = (1.0 - nov.max(0.0).min(1.0)).sqrt();
    let t = ((r - MIN_ROUGHNESS) / (1.0 - MIN_ROUGHNESS)).max(0.0).min(1.0).sqrt();
    let (fx, fy) = (s * last, t * last);
    let x0 = fx.floor().min(last - 1.0);
    let y0 = fy.floor().min(last - 1.0);
    let (tx, ty) = (fx - x0, fy - y0);
    let at = (y0 as usize * SIZE + x0 as usize) * FLOATS;
    let c = cells();
    let blend = |k: usize| {
        let (a, b) = (c[at + k], c[at + FLOATS + k]);
        let (e, f) = (c[at + SIZE * FLOATS + k], c[at + (SIZE + 1) * FLOATS + k]);
        let top = a + (b - a) * tx;
        let bottom = e + (f - e) * tx;
        top + (bottom - top) * ty
    };
    Fit { a: blend(0), b: blend(1), d: blend(2), mag: blend(3), fres: blend(4) }
}

/// What the card's `dfg_table` holds: the split-sum cells (`brdf::dfg`), then
/// this table, three pairs a cell: `(a, b)`, `(d, mag)`, `(fres, 0)`.
pub fn gpu_cells() -> &'static [[f32; 2]] {
    static CELLS: OnceLock<Vec<[f32; 2]>> = OnceLock::new();
    CELLS.get_or_init(|| {
        let mut all = dfg().cells.clone();
        all.extend(cells().chunks_exact(2).map(|p| [p[0], p[1]]));
        all
    })
}

#[cfg(test)]
#[path = "ltc_fit.rs"]
mod fit;
