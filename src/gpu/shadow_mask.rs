//! The depth prepass and the sun's shadow mask. With the prepass on, a lit
//! frame first draws only the depth of the opaque objects in view
//! (`vs_depth`, no pixel shader), then each visible pixel's share of the sun
//! into a picture of its own, R8 (`ps_shadow_mask`, depth EQUAL so once a
//! pixel: the same `shadow_lit` the lit pass would call per drawn fragment),
//! and the lit pass draws with depth EQUAL and reads the share at its pixel
//! (`mask_at`, t60). See-through objects and particles, blended over the
//! light later, keep the lookup in their own shader.
//!
//! The mask is the place a later shadow pass plugs in: one that writes the
//! same picture (ray traced shadows, contact shadows) changes nothing else.
//! The prepass also leaves the lit pass only the pixels that show, so the
//! costly part of lighting runs once a pixel; but every object in view is
//! then drawn three times. Measured (RTX 3060 Ti, 1280x720, card time per
//! frame, median of 7 runs of 300 frames): 256 lights 0.40 to 0.34 ms
//! (quicker); demo 0.31 to 0.28; 80 big overlapping balls 0.50 to 0.59;
//! 50,000 objects 0.98 to 1.96 (slower). So it is the scene's choice,
//! `depth-prepass on` (`Environment::depth_prepass`), off by default; the
//! picture is the same within the mask's 8 bits (`tests/gpu_foundations.rs`).
//!
//! The vertex shaders all place a vertex through `clip_of`, marked `precise`,
//! so the prepass and the passes after it get the same depth bits.

use super::targets::texture;
use super::GpuRenderer;
use crate::sys::d3d11::*;

/// The shader resource slot the lit pass reads the mask from.
pub const SLOT: u32 = 60;

/// The prepass's and the mask's shaders and states, made once.
pub struct MaskPipeline {
    vs_depth: VertexShader,
    ps_mask: PixelShader,
    /// Only the depth the prepass wrote passes, nothing is written.
    pub depth_equal: DepthState,
}

impl MaskPipeline {
    pub fn new(device: &Device) -> Result<Self, String> {
        let code = super::pipeline::bytecode;
        let keep = StencilOpDesc {
            fail_op: STENCIL_OP_KEEP,
            depth_fail_op: STENCIL_OP_KEEP,
            pass_op: STENCIL_OP_KEEP,
            func: COMPARISON_ALWAYS,
        };
        let equal = DepthStencilDesc {
            depth_enable: 1,
            depth_write_mask: DEPTH_WRITE_ZERO,
            depth_func: COMPARISON_EQUAL,
            stencil_enable: 0,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: keep,
            back_face: keep,
        };
        Ok(MaskPipeline {
            vs_depth: device.vertex_shader(code("vs_depth"))?,
            ps_mask: device.pixel_shader(code("ps_shadow_mask"))?,
            depth_equal: device.depth_state(&equal)?,
        })
    }
}

/// The mask picture, the size of the scene targets.
pub struct ShadowMask {
    pub size: (u32, u32),
    target: RenderView,
    pub view: ShaderView,
    _texture: Texture2d,
}

impl ShadowMask {
    /// The mask as a target (contact shadows multiply into it, `ao.rs`).
    pub fn target(&self) -> &RenderView {
        &self.target
    }

    pub fn new(device: &Device, width: u32, height: u32) -> Result<Self, String> {
        let bind = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
        let texture = device.texture2d(&texture(width, height, FORMAT_R8_UNORM, bind), None)?;
        Ok(ShadowMask {
            size: (width, height),
            target: device.render_view(&texture.0)?,
            view: device.shader_view(&texture.0, None)?,
            _texture: texture,
        })
    }
}

impl GpuRenderer {
    /// The prepass over the pane's `area` (x, y, width, height): clears the
    /// depth and draws the opaque objects' depth, then, with `mask`, the sun's
    /// share of every pixel they show into the mask. The frame's constants,
    /// the instances and the sun's zones are bound and drawn already.
    pub(super) fn prepass(&mut self, mask: bool, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        let size = (self.scene_targets.width, self.scene_targets.height);
        if self.found.pipe.is_none() {
            self.found.pipe = Some(MaskPipeline::new(&self.device)?);
        }
        if mask && !matches!(&self.found.mask, Some(m) if m.size == size) {
            self.found.mask = None;
            self.found.mask = Some(ShadowMask::new(&self.device, size.0, size.1)?);
        }
        let (ctx, pipe) = (&self.ctx, self.found.pipe.as_ref().expect("made above"));
        let depth = &self.scene_targets.depth;
        ctx.ps_shader_views(SLOT, &[None]);
        ctx.render_targets(&[], Some(depth));
        ctx.clear_depth(depth, 1.0);
        ctx.viewport_at(x, y, w, h);
        ctx.rasterizer_state(&self.pipe.cull_back);
        ctx.depth_state(&self.pipe.depth_write);
        ctx.vs_shader(&pipe.vs_depth);
        ctx.ps_shader(None);
        self.draw_depth(&self.instances.scene, &pipe.vs_depth, (&self.pipe.vs_textured, &self.pipe.cut.ps_depth));
        let Some(target) = self.found.mask.as_ref().filter(|_| mask) else { return Ok(()) };
        // The sun's share of each pixel that shows: the zones (t0, b5) are bound by the caller.
        ctx.render_targets(&[&target.target], Some(depth));
        ctx.depth_state(&pipe.depth_equal);
        ctx.vs_shader(&self.pipe.vs_scene);
        ctx.ps_shader(Some(&pipe.ps_mask));
        self.instances.scene.iter().for_each(|b| self.draw_batch(b));
        Ok(())
    }
}
