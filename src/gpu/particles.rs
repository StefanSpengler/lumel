//! Particles on the graphics card: the CPU's sprites of a view
//! (`render::particles::Prepared`, the same list the CPU draws) uploaded
//! once per pane as an instance buffer, each drawn as two triangles by
//! `vs_particle` / `ps_particle`: the round dot, the soft fade against the
//! scene's depth (read as a texture at t26, so the depth target is unbound
//! while they draw and nothing is depth tested), premultiplied light
//! blended ONE / INV_SRC_ALPHA over the light. Groups draw between the
//! see-through objects by the CPU's ranks (`draw_see_through` in `mod.rs`).

use super::pipeline::{constant_buffer, element};
use super::targets::SceneTargets;
use super::GpuRenderer;
use crate::camera::Camera;
use crate::render::particles::{Prepared, Sprite};
use crate::render::View;
use crate::scene::Scene;
use crate::sys::d3d11::*;

impl GpuRenderer {
    /// The pane's particles (lit view only), worked out as the CPU does and uploaded.
    pub(super) fn prepare_particles(
        &mut self,
        scene: &Scene,
        (camera, hide): (&Camera, crate::scene::Layers),
        size: (usize, usize),
        time: f32,
    ) -> Result<(), String> {
        self.sprites.groups.clear();
        if self.settings.view != View::Lit || scene.particles.is_empty() {
            return Ok(());
        }
        self.sprites.prepare(scene, camera, size, time, hide, &self.materials.sky);
        self.sprites.rank(&self.see_order);
        if self.sprites.is_empty() {
            return Ok(());
        }
        if self.particles.is_none() {
            self.particles = Some(GpuParticles::new(&self.device)?);
        }
        self.particles.as_mut().expect("made above").upload(&self.device, &self.ctx, &self.sprites)
    }

    /// Draws the particle groups up to `rank` ([`GpuParticles::draw_until`]).
    pub(super) fn particles_until(&self, next: &mut usize, rank: usize) -> bool {
        let Some(p) = self.particles.as_ref().filter(|_| !self.sprites.is_empty()) else { return false };
        let states = (&self.pipe.cull_none, &self.pipe.depth_off);
        p.draw_until(&self.ctx, &self.scene_targets, states, (&self.sprites, next, rank))
    }
}

/// The texture slot of the scene's depth and the constant slot of the lens.
const DEPTH_SLOT: u32 = 26;
const LENS_SLOT: u32 = 6;
/// Bytes per sprite (the instance stride) and per corner.
const SPRITE_STRIDE: u32 = std::mem::size_of::<Sprite>() as u32;
const CORNER_STRIDE: u32 = 8;

pub struct GpuParticles {
    vs: VertexShader,
    ps: PixelShader,
    layout: InputLayout,
    blend: BlendState,
    corners: Buffer,
    indices: Buffer,
    lens: Buffer,
    /// The pane's sprites, and how many the buffer holds.
    sprites: Option<(Buffer, usize)>,
}

impl GpuParticles {
    pub fn new(device: &Device) -> Result<Self, String> {
        let code = super::pipeline::bytecode;
        let instance = |name: &'static [u8], offset| InputElementDesc {
            input_slot_class: INPUT_PER_INSTANCE,
            instance_data_step_rate: 1,
            ..element(name, 0, FORMAT_R32G32B32A32_FLOAT, 1, offset)
        };
        let elements = [
            element(b"CORNER\0", 0, FORMAT_R32G32_FLOAT, 0, 0),
            instance(b"PLACE\0", 0),
            instance(b"AXES\0", 16),
            instance(b"COLOR\0", 32),
            instance(b"SOFT\0", 48),
        ];
        let target = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_ONE,
            dest_blend: BLEND_INV_SRC_ALPHA,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ZERO,
            dest_blend_alpha: BLEND_ONE,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut blend = BlendDesc::default();
        blend.render_target[0] = target;
        let immutable = |bytes: &[u8], bind| {
            let desc = BufferDesc {
                byte_width: bytes.len() as u32,
                usage: USAGE_IMMUTABLE,
                bind_flags: bind,
                ..Default::default()
            };
            device.buffer(&desc, Some(bytes))
        };
        let corners: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
        let indices: [u32; 6] = [0, 1, 2, 2, 1, 3];
        Ok(GpuParticles {
            vs: device.vertex_shader(code("vs_particle"))?,
            ps: device.pixel_shader(code("ps_particle"))?,
            layout: device.input_layout(&elements, code("vs_particle"))?,
            blend: device.blend_state(&blend)?,
            corners: immutable(super::constants::bytes_of(&corners), BIND_VERTEX_BUFFER)?,
            indices: immutable(super::constants::bytes_of(&indices), BIND_INDEX_BUFFER)?,
            lens: constant_buffer(device, 16)?,
            sprites: None,
        })
    }

    /// Uploads `prepared`'s sprites and lens (nothing when it has none).
    pub fn upload(&mut self, device: &Device, ctx: &Context, prepared: &Prepared) -> Result<(), String> {
        let Some(lens) = prepared.lens.filter(|_| !prepared.sprites.is_empty()) else { return Ok(()) };
        let n = prepared.sprites.len();
        if !matches!(self.sprites, Some((_, capacity)) if capacity >= n) {
            let capacity = n.next_power_of_two().max(1024);
            let desc = BufferDesc {
                byte_width: capacity as u32 * SPRITE_STRIDE,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.sprites = None; // the old one goes before the new one is made
            self.sprites = Some((device.buffer(&desc, None)?, capacity));
        }
        let (buffer, _) = self.sprites.as_ref().expect("made above");
        let bytes =
            unsafe { std::slice::from_raw_parts(prepared.sprites.as_ptr().cast::<u8>(), n * SPRITE_STRIDE as usize) };
        ctx.write_buffer(buffer, bytes)?;
        let numbers = [if lens.orthographic { 1.0 } else { 0.0 }, lens.m22, lens.m23, 0.0f32];
        ctx.write_buffer(&self.lens, super::constants::bytes_of(&numbers))
    }

    /// Draws every group of `prepared` from `*next` on whose rank is at most
    /// `rank` and moves `*next` past them; true if it drew any (then the
    /// caller binds its own input layout, buffers and states again, and the
    /// depth target is bound back).
    pub fn draw_until(
        &self,
        ctx: &Context,
        targets: &SceneTargets,
        (cull_none, depth_off): (&RasterizerState, &DepthState),
        (prepared, next, rank): (&Prepared, &mut usize, usize),
    ) -> bool {
        let Some((buffer, _)) = self.sprites.as_ref() else { return false };
        let first = *next;
        while prepared.groups.get(*next).is_some_and(|g| g.rank <= rank) {
            *next += 1;
        }
        if *next == first {
            return false;
        }
        ctx.render_targets(&[&targets.light_target], None);
        ctx.ps_shader_views(DEPTH_SLOT, &[Some(&targets.depth_texture)]);
        ctx.ps_constant_buffers(LENS_SLOT, &[&self.lens]);
        ctx.input_layout(Some(&self.layout));
        ctx.vertex_buffer(0, &self.corners, CORNER_STRIDE);
        ctx.vertex_buffer(1, buffer, SPRITE_STRIDE);
        ctx.index_buffer(&self.indices, FORMAT_R32_UINT);
        ctx.vs_shader(&self.vs);
        ctx.ps_shader(Some(&self.ps));
        ctx.blend_state(Some(&self.blend));
        ctx.depth_state(depth_off);
        ctx.rasterizer_state(cull_none);
        for g in &prepared.groups[first..*next] {
            ctx.draw_indexed_instanced(6, (g.end - g.start) as u32, g.start as u32);
        }
        ctx.ps_shader_views(DEPTH_SLOT, &[None]);
        ctx.render_targets(&[&targets.light_target], Some(&targets.depth));
        true
    }
}
