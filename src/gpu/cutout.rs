//! Alpha cutout on the card (`scene::Material::cutout`, `render::surface`'s
//! `keeps` and `Cut`): the shaders every pass draws its cutout groups with
//! (`instances::CUTOUT`, after the rest), and the depth-only draws that
//! switch to them.
//!
//! - Lit pass: `ps_textured_cut` (the alpha test, then `ps_textured`); debug
//!   views `ps_debug_cut`; the per-pixel outputs and see-through objects test
//!   inside their own textured shaders (`cut_textured`).
//! - Depth prepass and occlusion's early depth: `vs_textured` with `ps_cut`,
//!   so a hole lets the depth behind it through, and the lit pass's depth
//!   EQUAL test keeps exactly the pixels the alpha test kept.
//! - Sun zones and spot tiles: `vs_sun_shadow_cut` / `vs_shadow_cut` with
//!   `ps_shadow_cut`, the image read at its full size (the CPU's
//!   `Cut::keeps_at`; shadow maps have no screen steps).
//!
//! The alpha test turns off the card's early depth test for the draws that
//! use it, so plain and textured groups never take these shaders: a scene
//! without cutouts draws exactly as before. A caster with a lighter shadow
//! stays a cell draw (`ps_shadow_cells`) and casts whole, on the CPU too.

use super::instances::Batch;
use super::pipeline::bytecode;
use super::{materials, textures, GpuRenderer};
use crate::sys::d3d11::*;

/// The cutout groups' shaders, made with the renderer.
pub struct CutPipeline {
    pub ps_lit: PixelShader,
    /// The depth prepass and occlusion's early depth (with `vs_textured`).
    pub ps_depth: PixelShader,
    pub ps_debug: PixelShader,
    pub vs_shadow: VertexShader,
    pub vs_sun_shadow: VertexShader,
    pub ps_shadow: PixelShader,
}

impl CutPipeline {
    pub fn new(device: &Device) -> Result<CutPipeline, String> {
        let (vs, ps) = (|e: &str| device.vertex_shader(bytecode(e)), |e: &str| device.pixel_shader(bytecode(e)));
        Ok(CutPipeline {
            ps_lit: ps("ps_textured_cut")?,
            ps_depth: ps("ps_cut")?,
            ps_debug: ps("ps_debug_cut")?,
            vs_shadow: vs("vs_shadow_cut")?,
            vs_sun_shadow: vs("vs_sun_shadow_cut")?,
            ps_shadow: ps("ps_shadow_cut")?,
        })
    }
}

impl GpuRenderer {
    /// Binds what an alpha test reads in the pixel shader: the images, their
    /// sizes and sampler, the material table (its threshold, row 3.w).
    pub(super) fn bind_cut_inputs(&self) {
        let ctx = &self.ctx;
        ctx.ps_shader_views(textures::FIRST_SLOT, &self.textures.views());
        ctx.ps_shader_views(materials::SLOT, &self.materials.views());
        ctx.ps_constant_buffers(1, &[&self.textures.sizes]);
        ctx.ps_samplers(0, &[&self.textures.sampler]);
    }

    /// Draws `batches` depth only: the plain ones through `vs` with no pixel
    /// shader, the cutouts through `cut` (a vertex shader and an alpha-testing
    /// pixel shader). Leaves no pixel shader bound.
    pub(super) fn draw_depth(&self, batches: &[Batch], vs: &VertexShader, cut: (&VertexShader, &PixelShader)) {
        self.draw_depth_shifted(batches, 0, vs, cut);
    }

    /// [`GpuRenderer::draw_depth`] with each card-culled draw's arguments
    /// `shift` bytes further on (occlusion's early list).
    pub(super) fn draw_depth_shifted(
        &self,
        batches: &[Batch],
        shift: u32,
        vs: &VertexShader,
        cut: (&VertexShader, &PixelShader),
    ) {
        let mut cutting = None;
        for b in batches.iter().map(|b| Batch { indirect: b.indirect.map(|o| o + shift), ..*b }) {
            if cutting != Some(b.cutout) {
                if b.cutout {
                    self.bind_cut_inputs();
                }
                cutting = Some(b.cutout);
                match b.cutout {
                    true => (self.ctx.vs_shader(cut.0), self.ctx.ps_shader(Some(cut.1))),
                    false => (self.ctx.vs_shader(vs), self.ctx.ps_shader(None)),
                };
            }
            self.draw_batch(&b);
        }
        if cutting == Some(true) {
            self.ctx.ps_shader(None);
            self.ctx.vs_shader(vs);
        }
    }
}
