//! What the lighting's building blocks keep between frames (lighting queue
//! item 1): the depth prepass and the sun's shadow mask
//! (`shadow_mask.rs`), the per-pixel outputs and the frame before
//! (`gbuffer.rs`), and the composite slot.
//!
//! # The composite slot
//!
//! The light of a frame is the lit pass's (sun, lamps, sky light and its
//! reflection, glow, fog), then the see-through objects and particles over
//! it, then [`GpuRenderer::composite`], then the tone map. Lighting worked out
//! as a picture of its own (bounce light, reflections, ambient occlusion,
//! ray traced or not) is combined into the light there, in one place, so
//! such a pass replaces one picture and the lit shader stays as it is. No
//! such pass exists yet, so the slot draws nothing and costs nothing; the
//! CPU's step is `render::composite`.

use super::gbuffer::{Motion, OutputPipeline, Outputs};
use super::shadow_mask::{MaskPipeline, ShadowMask};
use super::GpuRenderer;

#[derive(Default)]
pub struct Foundations {
    pub pipe: Option<MaskPipeline>,
    pub mask: Option<ShadowMask>,
    pub outputs_pipe: Option<OutputPipeline>,
    pub outputs: Option<Outputs>,
    pub motion: Motion,
    /// Ambient occlusion's and contact shadows' passes and pictures (`ao.rs`).
    pub screen: super::ao::Screen,
}

impl GpuRenderer {
    /// The composite slot (see the module notes): the frame's lighting
    /// pictures combined into the light before the tone map. None yet.
    pub(super) fn composite(&mut self) {}
}
