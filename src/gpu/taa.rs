//! Temporal anti-aliasing on the card (`render::taa` has the method and
//! the CPU's same steps): per pane, two RGBA16F history textures the size
//! of the window, used in turn. After the composite slot, `ps_taa_resolve`
//! (`taa.hlsl`) reads the light, the history and the depth and writes the
//! other history texture; `ps_taa_sharpen` reads that and writes the light
//! back, so bloom, the meter and the tone map read the anti-aliased light
//! as they always did. The history's plan (jitter, weights, reprojection)
//! is the CPU's `History::plan`, uploaded as [`TaaConstants`] (b9).
//! The textures are made the first time a pane is temporal and again when
//! the window's size changes (the history then starts again): `gpu12::taa`.

use super::constants::flat;
use crate::render::taa::Plan;

/// The constant buffer slot of [`TaaConstants`].
pub(crate) const SLOT: u32 = 9;

impl TaaConstants {
    /// A pane's resolve over `area` (x, y, width, height) with `plan`.
    pub(crate) fn new(plan: &Plan, [x, y, w, h]: [u32; 4]) -> Self {
        let mut weights = [0.0; 12];
        weights[..9].copy_from_slice(&plan.weights);
        TaaConstants {
            reproject: plan.reproject.as_ref().map(flat).unwrap_or_default(),
            weights,
            origin: [x as f32, y as f32],
            size: [w as f32, h as f32],
            alpha: plan.alpha,
            still: plan.reproject.is_none() as u32 as f32,
            sharpen: plan.sharpen,
            pad: 0.0,
        }
    }
}

/// `cbuffer Taa` in `taa.hlsl`, byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct TaaConstants {
    reproject: [f32; 16],
    weights: [f32; 12],
    origin: [f32; 2],
    size: [f32; 2],
    alpha: f32,
    still: f32,
    sharpen: f32,
    pad: f32,
}
