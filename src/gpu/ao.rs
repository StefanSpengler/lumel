//! The screen's own shadows on the card: ambient occlusion and contact
//! shadows (`scene::ao`), the CPU's `render::ao` and `render::contact` in
//! `ps_ao`, `ps_ao_blur` and `ps_contact` (`shaders.hlsl`), step for step.
//!
//! They work from the depth of what shows, so a pane that wants either
//! draws the depth prepass first (`shadow_mask.rs`; on for it whatever
//! `depth-prepass` says). Then, before the lit pass, over the pane:
//! - ambient occlusion: `ps_ao` into an R8 picture, `ps_ao_blur` from it
//!   into a second (t65), which the lit pass reads when the frame's `ao_on`
//!   says so, taking the smaller of it and the material's own occlusion;
//! - contact shadows: `ps_contact` multiplied into the sun's shadow mask
//!   (blend: mask times its output), so the lit pass needs nothing new. A
//!   scene with `shadow off` objects first draws which surfaces cast
//!   (`vs_casters`, `ps_casters`: a picture cleared to 1, then the `shadow
//!   off` objects drawn with depth EQUAL writing 0, into the raw occlusion's
//!   picture once the blur is done with it); the march steps over the 0s. A
//!   `shadow off` surface exactly on a casting one wins, as on the CPU.
//!
//! The `ao` and `contact` debug views draw their picture into the second
//! R8 picture and `ps_debug` shows it. The pictures are the size of the
//! scene targets, made the first time they draw and again when the size
//! changes (the old ones go first); nothing is made per frame. Their time
//! counts in the scene's (`ms_pixels`).

use super::constants::bytes_of;
use super::pipeline::constant_buffer;
use super::targets::texture;
use super::GpuRenderer;
use crate::camera::Camera;
use crate::math::Vec4;
use crate::render::screen_space::ScreenSpace;
use crate::render::View;
use crate::scene::{Environment, Scene};
use crate::sys::d3d11::*;

/// The shader resource slot the lit pass and the debug views read the occlusion from.
pub const AO_SLOT: u32 = 65;
/// Where the passes read the depth and the unblurred occlusion.
const DEPTH_SLOT: u32 = 63;
const RAW_SLOT: u32 = 64;
/// The passes' constant buffer slot (`Screen` in `shaders.hlsl`).
pub const CONSTANTS_SLOT: u32 = 9;

/// The `Screen` constant buffer: the pane's projection (`ScreenSpace`), then the passes' values.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenConstants {
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    pub p2: [f32; 4],
    /// Radius, thickness, intensity, directions.
    pub ao: [f32; 4],
    /// Steps, pixels per side of one raw sample, then unused.
    pub ao_steps: [f32; 4],
    /// The unit way to the sun in view space, the march's length.
    pub sun: [f32; 4],
    /// Thickness, intensity, steps, unused.
    pub contact: [f32; 4],
}

impl ScreenConstants {
    /// For a pane of `size` pixels seen by `camera`, with `env`'s values.
    pub fn new(env: &Environment, camera: &Camera, size: (usize, usize)) -> ScreenConstants {
        let space = ScreenSpace::new(&camera.projection(size.0 as f32 / size.1 as f32), size);
        let s = env.sun_dir;
        let sun = camera.view().transform(Vec4::new(s.x, s.y, s.z, 0.0)).xyz().normalize();
        let (a, c) = (env.ao, env.contact);
        ScreenConstants {
            p0: space.p0,
            p1: space.p1,
            p2: space.p2,
            ao: [a.radius, a.thickness, a.intensity, a.slices as f32],
            ao_steps: [a.steps as f32, a.scale() as f32, 0.0, 0.0],
            sun: [sun.x, sun.y, sun.z, c.length],
            contact: [c.thickness, c.intensity, c.steps as f32, 0.0],
        }
    }
}

/// What a pane's passes draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Passes {
    pub ao: bool,
    pub contact: bool,
    /// The `contact` view: contact into the occlusion's picture, not the mask.
    pub contact_view: bool,
    /// Contact shadows skip `shadow off` surfaces: which ones are drawn first (`ps_casters`).
    pub casters: bool,
}

/// The passes a pane in `view` draws: what `env` turns on in the lit view
/// (contact shadows only with the sun's zones, `sun_zones`), or the debug view's own.
pub fn screen_passes(scene: &Scene, view: View, sun_zones: bool) -> Passes {
    let env = &scene.env;
    let mut passes = match view {
        View::Lit => Passes { ao: env.ao.drawn(), contact: env.contact.drawn() && sun_zones, ..Passes::default() },
        View::Ao => Passes { ao: true, ..Passes::default() },
        View::Contact => Passes { contact: true, contact_view: true, ..Passes::default() },
        _ => Passes::default(),
    };
    passes.casters = passes.contact && scene.has_unshadowed();
    passes
}

struct Pipeline {
    ps_ao: PixelShader,
    ps_blur: PixelShader,
    ps_contact: PixelShader,
    vs_casters: VertexShader,
    ps_casters: PixelShader,
    /// The mask times what the pass writes.
    multiply: BlendState,
    constants: Buffer,
}

/// One R8 picture the size of the scene targets.
struct Picture {
    target: RenderView,
    view: ShaderView,
    _texture: Texture2d,
}

impl Picture {
    fn new(device: &Device, (width, height): (u32, u32)) -> Result<Picture, String> {
        let bind = BIND_RENDER_TARGET | BIND_SHADER_RESOURCE;
        let texture = device.texture2d(&texture(width, height, FORMAT_R8_UNORM, bind), None)?;
        Ok(Picture {
            target: device.render_view(&texture.0)?,
            view: device.shader_view(&texture.0, None)?,
            _texture: texture,
        })
    }
}

/// The passes' shaders and pictures, kept between frames.
#[derive(Default)]
pub struct Screen {
    pipe: Option<Pipeline>,
    size: (u32, u32),
    /// The unblurred occlusion, then the occlusion (or a debug view's picture).
    pictures: Option<(Picture, Picture)>,
}

impl Pipeline {
    fn new(device: &Device) -> Result<Pipeline, String> {
        let code = super::pipeline::bytecode;
        let target = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_ZERO,
            dest_blend: BLEND_SRC_COLOR,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ZERO,
            dest_blend_alpha: BLEND_ONE,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut desc = BlendDesc::default();
        desc.render_target[0] = target;
        Ok(Pipeline {
            ps_ao: device.pixel_shader(code("ps_ao"))?,
            ps_blur: device.pixel_shader(code("ps_ao_blur"))?,
            ps_contact: device.pixel_shader(code("ps_contact"))?,
            vs_casters: device.vertex_shader(code("vs_casters"))?,
            ps_casters: device.pixel_shader(code("ps_casters"))?,
            multiply: device.blend_state(&desc)?,
            constants: constant_buffer(device, std::mem::size_of::<ScreenConstants>())?,
        })
    }
}

impl GpuRenderer {
    /// Draws `passes` over the pane's `area` (x, y, width, height) from the
    /// prepass's depth, seen by `camera` with `env`'s values; the frame's
    /// constants are bound. Leaves the occlusion bound at [`AO_SLOT`], no target bound and
    /// the scene's input layout set again.
    pub(super) fn screen_shadows(
        &mut self,
        env: &Environment,
        camera: &Camera,
        area: [u32; 4],
        passes: Passes,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        let size = (self.scene_targets.width, self.scene_targets.height);
        // Written below (and maybe made again): not bound for reading meanwhile.
        self.ctx.ps_shader_views(AO_SLOT, &[None]);
        let screen = &mut self.found.screen;
        if screen.pipe.is_none() {
            screen.pipe = Some(Pipeline::new(&self.device)?);
        }
        if screen.pictures.is_none() || screen.size != size {
            screen.pictures = None; // the old pictures go before the new ones are made
            screen.pictures = Some((Picture::new(&self.device, size)?, Picture::new(&self.device, size)?));
            screen.size = size;
        }
        let screen = &self.found.screen;
        let (pipe, (raw, ao)) = (screen.pipe.as_ref().expect("made above"), screen.pictures.as_ref().expect("made"));
        let ctx = &self.ctx;
        let mut constants = ScreenConstants::new(env, camera, (w as usize, h as usize));
        constants.contact[3] = passes.casters as u32 as f32;
        ctx.write_buffer(&pipe.constants, bytes_of(&constants))?;
        // The depth is read from here on: it must not stay bound as the depth target.
        ctx.render_targets(&[], None);
        ctx.ps_constant_buffers(CONSTANTS_SLOT, &[&pipe.constants]);
        ctx.ps_shader_views(DEPTH_SLOT, &[Some(&self.scene_targets.depth_texture)]);
        ctx.viewport_at(x, y, w, h);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.input_layout(None);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_full);
        if passes.ao {
            // The raw picture is a block of samples per `scale` pixels: its viewport is that much smaller.
            let scale = env.ao.scale() as u32;
            ctx.viewport_at(x, y, w.div_ceil(scale), h.div_ceil(scale));
            ctx.render_targets(&[&raw.target], None);
            ctx.ps_shader(Some(&pipe.ps_ao));
            ctx.draw(3, 0);
            ctx.viewport_at(x, y, w, h);
            ctx.render_targets(&[&ao.target], None);
            ctx.ps_shader_views(RAW_SLOT, &[Some(&raw.view)]);
            ctx.ps_shader(Some(&pipe.ps_blur));
            ctx.draw(3, 0);
            ctx.ps_shader_views(RAW_SLOT, &[None]);
        }
        if passes.casters {
            // Which surfaces cast, into the raw occlusion's picture (the blur is done with it): the
            // depth is the depth target again for this, equal, then a texture for the march.
            let scene_depth = &self.scene_targets.depth;
            ctx.ps_shader_views(DEPTH_SLOT, &[None]);
            ctx.clear_target(&raw.target, [1.0; 4]);
            ctx.render_targets(&[&raw.target], Some(scene_depth));
            ctx.depth_state(&self.found.pipe.as_ref().expect("made by the prepass").depth_equal);
            ctx.rasterizer_state(&self.pipe.cull_back);
            ctx.input_layout(Some(&self.pipe.scene_layout));
            ctx.vs_shader(&pipe.vs_casters);
            ctx.ps_shader(Some(&pipe.ps_casters));
            self.instances.unshadowed().iter().for_each(|b| self.draw_batch(b));
            ctx.render_targets(&[], None);
            ctx.ps_shader_views(DEPTH_SLOT, &[Some(&self.scene_targets.depth_texture)]);
            ctx.ps_shader_views(RAW_SLOT, &[Some(&raw.view)]);
            ctx.depth_state(&self.pipe.depth_off);
            ctx.rasterizer_state(&self.pipe.cull_none);
            ctx.input_layout(None);
            ctx.vs_shader(&self.pipe.vs_full);
        }
        if passes.contact {
            match self.found.mask.as_ref().filter(|_| !passes.contact_view) {
                Some(mask) => {
                    ctx.render_targets(&[mask.target()], None);
                    ctx.blend_state(Some(&pipe.multiply));
                }
                None => ctx.render_targets(&[&ao.target], None),
            }
            ctx.ps_shader(Some(&pipe.ps_contact));
            ctx.draw(3, 0);
            ctx.blend_state(None);
        }
        ctx.ps_shader_views(RAW_SLOT, &[None]);
        ctx.render_targets(&[], None);
        ctx.ps_shader_views(DEPTH_SLOT, &[None]);
        ctx.ps_shader_views(AO_SLOT, &[Some(&ao.view)]);
        // The scene's passes draw on with the layout they started with (WARP draws nothing without it).
        ctx.input_layout(Some(&self.pipe.scene_layout));
        Ok(())
    }
}
