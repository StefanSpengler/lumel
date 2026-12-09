//! Temporal anti-aliasing on the card (`render::taa` has the method and
//! the CPU's same steps): per pane, two RGBA16F history textures the size
//! of the window, used in turn. After the composite slot, `ps_taa_resolve`
//! (`taa.hlsl`) reads the light, the history and the depth and writes the
//! other history texture; `ps_taa_sharpen` reads that and writes the light
//! back, so bloom, the meter and the tone map read the anti-aliased light
//! as they always did. The history's plan (jitter, weights, reprojection)
//! is the CPU's [`History::plan`], uploaded as [`TaaConstants`] (b9).
//! The textures are made the first time a pane is temporal and again when
//! the window's size changes (the history then starts again).

use super::constants::{bytes_of, flat};
use super::targets::texture;
use super::GpuRenderer;
use crate::camera::Camera;
use crate::render::taa::{History, Plan};
use crate::sys::d3d11::*;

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

/// `cbuffer Taa` in `taa.hlsl`, byte for byte (Direct3D 12 uploads it too).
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

struct Pipe {
    resolve: PixelShader,
    sharpen: PixelShader,
    constants: Buffer,
}

/// One pane's history textures: `current` is the one holding the frames before.
struct Textures {
    size: (u32, u32),
    targets: [RenderView; 2],
    views: [ShaderView; 2],
    _textures: [Texture2d; 2],
    current: usize,
}

impl Textures {
    fn new(device: &Device, (w, h): (u32, u32)) -> Result<Self, String> {
        let bind = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
        let make = || device.texture2d(&texture(w, h, FORMAT_R16G16B16A16_FLOAT, bind), None);
        let t = [make()?, make()?];
        Ok(Textures {
            size: (w, h),
            targets: [device.render_view(&t[0].0)?, device.render_view(&t[1].0)?],
            views: [device.shader_view(&t[0].0, None)?, device.shader_view(&t[1].0, None)?],
            _textures: t,
            current: 0,
        })
    }
}

/// Every pane's history, and the passes (made the first time).
#[derive(Default)]
pub struct GpuTaa {
    pipe: Option<Pipe>,
    panes: Vec<(History, Option<Textures>)>,
}

impl GpuTaa {
    /// Every pane's history at the start of a frame (`History::begin_frame`).
    pub(super) fn begin_frame(&mut self, another_scene: bool) {
        self.panes.iter_mut().for_each(|(h, _)| h.begin_frame(another_scene));
    }
}

impl GpuRenderer {
    /// Pane `index`'s plan for this frame of `camera` (without jitter) on a
    /// `size` pane; makes its textures, starting the history again if new.
    pub(super) fn taa_plan(&mut self, index: usize, camera: &Camera, size: (usize, usize)) -> Result<Plan, String> {
        let window = (self.scene_targets.width, self.scene_targets.height);
        let taa = &mut self.taa;
        if taa.panes.len() <= index {
            taa.panes.resize_with(index + 1, Default::default);
        }
        let (history, textures) = &mut taa.panes[index];
        if !textures.as_ref().is_some_and(|t| t.size == window) {
            *textures = None; // the old pair goes before the new one is made
            *textures = Some(Textures::new(&self.device, window)?);
            history.reset();
        }
        Ok(history.plan(camera, size))
    }

    /// Pane `index`'s resolve and sharpen over `area` (x, y, width, height):
    /// the light into the history, the sharpened history into the light.
    pub(super) fn taa_resolve(&mut self, index: usize, plan: &Plan, area: [u32; 4]) -> Result<(), String> {
        if self.taa.pipe.is_none() {
            self.taa.pipe = Some(Pipe {
                resolve: self.device.pixel_shader(super::pipeline::bytecode("ps_taa_resolve"))?,
                sharpen: self.device.pixel_shader(super::pipeline::bytecode("ps_taa_sharpen"))?,
                constants: super::pipeline::constant_buffer(&self.device, std::mem::size_of::<TaaConstants>())?,
            });
        }
        let [x, y, w, h] = area;
        let constants = TaaConstants::new(plan, area);
        let (ctx, t) = (&self.ctx, &self.scene_targets);
        let pipe = self.taa.pipe.as_ref().expect("made above");
        let (history, textures) = &mut self.taa.panes[index];
        let textures = textures.as_mut().expect("made by taa_plan");
        let (old, new) = (textures.current, 1 - textures.current);
        ctx.write_buffer(&pipe.constants, bytes_of(&constants))?;
        ctx.ps_constant_buffers(SLOT, &[&pipe.constants]);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.blend_state(None);
        ctx.input_layout(None);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_full);
        ctx.viewport_at(x, y, w, h);
        // Resolve: the light (t0), the history (t1) and the depth (t2) into the other history.
        ctx.render_targets(&[&textures.targets[new]], None);
        ctx.ps_shader_views(0, &[Some(&t.light_view), Some(&textures.views[old]), Some(&t.depth_texture)]);
        ctx.ps_shader(Some(&pipe.resolve));
        ctx.draw(3, 0);
        // Sharpen: the new history (t1) back into the light.
        ctx.ps_shader_views(0, &[None, None, None]);
        ctx.render_targets(&[&t.light_target], None);
        ctx.ps_shader_views(1, &[Some(&textures.views[new])]);
        ctx.ps_shader(Some(&pipe.sharpen));
        ctx.draw(3, 0);
        ctx.ps_shader_views(1, &[None]);
        textures.current = new;
        history.advance();
        Ok(())
    }

    /// Pane `index`'s history texture (the resolved frames, reversibly tone
    /// mapped: `render::taa::squash`), for passes that denoise with it.
    pub fn taa_history(&self, index: usize) -> Option<&ShaderView> {
        let (_, t) = self.taa.panes.get(index)?;
        t.as_ref().map(|t| &t.views[t.current])
    }

    /// Frames blended into pane `index`'s history since it last started again (0 without one).
    pub fn taa_frames(&self, index: usize) -> u64 {
        self.taa.panes.get(index).map_or(0, |(h, _)| h.frames())
    }
}
