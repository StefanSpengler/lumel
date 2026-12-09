//! Bloom on the card, as `render::bloom` does it on the CPU: one RGBA16F
//! texture per level, made for the whole window's size (a pane uses its top
//! left corner), and one screen-sized triangle per level and direction:
//! `ps_bloom_down` from the light (or the level above) into each level, then
//! `ps_bloom_up` from each level into the one above it, blended
//! `up * radius + level * (1 - radius)`. `ps_tone` then reads the first
//! level (t34). Made on the first frame with bloom and again when the
//! window's size changes; nothing is allocated per frame.

use super::constants::bytes_of;
use super::pipeline::{bytecode, constant_buffer};
use crate::render::bloom::{half_size, level_count, MAX_LEVELS};
use crate::sys::d3d11::*;

/// The Bloom constants' slot, and the texture slots of the source and of the glow `ps_tone` reads.
pub const CONSTANTS_SLOT: u32 = 7;
pub const SOURCE_SLOT: u32 = 33;
pub const GLOW_SLOT: u32 = 34;

/// The Bloom constant buffer (b7), byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct BloomConstants {
    origin: [i32; 2],
    size: [u32; 2],
    radius: f32,
    pad: [f32; 3],
}

struct Level {
    target: RenderView,
    view: ShaderView,
    _texture: Texture2d,
}

pub struct GpuBloom {
    /// The window size the levels were made for.
    size: (u32, u32),
    levels: Vec<Level>,
    down: PixelShader,
    up: PixelShader,
    constants: Buffer,
    blend: BlendState,
}

impl GpuBloom {
    /// The levels for a `width` x `height` window.
    pub fn new(device: &Device, (width, height): (u32, u32)) -> Result<GpuBloom, String> {
        let mut levels = Vec::with_capacity(MAX_LEVELS);
        let (mut w, mut h) = (width as usize, height as usize);
        for _ in 0..level_count(w, h) {
            (w, h) = half_size(w, h);
            let desc = Texture2dDesc {
                width: w as u32,
                height: h as u32,
                mip_levels: 1,
                array_size: 1,
                format: FORMAT_R16G16B16A16_FLOAT,
                sample_desc: SampleDesc { count: 1, quality: 0 },
                usage: USAGE_DEFAULT,
                bind_flags: BIND_RENDER_TARGET | BIND_SHADER_RESOURCE,
                cpu_access_flags: 0,
                misc_flags: 0,
            };
            let texture = device.texture2d(&desc, None)?;
            levels.push(Level {
                target: device.render_view(&texture.0)?,
                view: device.shader_view(&texture.0, None)?,
                _texture: texture,
            });
        }
        let over = RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: BLEND_SRC_ALPHA,
            dest_blend: BLEND_INV_SRC_ALPHA,
            blend_op: BLEND_OP_ADD,
            src_blend_alpha: BLEND_ZERO,
            dest_blend_alpha: BLEND_ONE,
            blend_op_alpha: BLEND_OP_ADD,
            render_target_write_mask: COLOR_WRITE_ALL,
        };
        let mut blend = BlendDesc::default();
        blend.render_target[0] = over;
        Ok(GpuBloom {
            size: (width, height),
            levels,
            down: device.pixel_shader(bytecode("ps_bloom_down"))?,
            up: device.pixel_shader(bytecode("ps_bloom_up"))?,
            constants: constant_buffer(device, std::mem::size_of::<BloomConstants>())?,
            blend: device.blend_state(&blend)?,
        })
    }

    /// Whether these levels were made for a `width` x `height` window.
    pub fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size
    }

    /// Draws the glow of the pane at `origin` of size `size` in `light`, with
    /// `radius`. The caller has set the full-screen triangle's vertex shader,
    /// states and topology, and unbound `light` as a target. Returns the
    /// first level's view and size, for `ps_tone`.
    pub fn draw(
        &self,
        ctx: &Context,
        light: &ShaderView,
        (origin, size): ((u32, u32), (u32, u32)),
        radius: f32,
    ) -> Result<(&ShaderView, (u32, u32)), String> {
        let n = level_count(size.0 as usize, size.1 as usize);
        let mut sizes = [(0u32, 0u32); MAX_LEVELS + 1];
        sizes[0] = size;
        for k in 1..=n {
            let (w, h) = half_size(sizes[k - 1].0 as usize, sizes[k - 1].1 as usize);
            sizes[k] = (w as u32, h as u32);
        }
        ctx.ps_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
        ctx.blend_state(None);
        ctx.ps_shader(Some(&self.down));
        for k in 1..=n {
            let (source, at) = if k == 1 { (light, origin) } else { (&self.levels[k - 2].view, (0, 0)) };
            self.pass(ctx, (source, at, sizes[k - 1]), &self.levels[k - 1].target, sizes[k], 0.0)?;
        }
        ctx.blend_state(Some(&self.blend));
        ctx.ps_shader(Some(&self.up));
        for k in (1..n).rev() {
            self.pass(ctx, (&self.levels[k].view, (0, 0), sizes[k + 1]), &self.levels[k - 1].target, sizes[k], radius)?;
        }
        ctx.blend_state(None);
        ctx.ps_shader_views(SOURCE_SLOT, &[None]);
        Ok((&self.levels[0].view, sizes[1]))
    }

    /// One level: `source` (its corner `at` and `from` its size) into `target` of size `to`.
    fn pass(
        &self,
        ctx: &Context,
        (source, at, from): (&ShaderView, (u32, u32), (u32, u32)),
        target: &RenderView,
        to: (u32, u32),
        radius: f32,
    ) -> Result<(), String> {
        let c = BloomConstants { origin: [at.0 as i32, at.1 as i32], size: [from.0, from.1], radius, pad: [0.0; 3] };
        ctx.write_buffer(&self.constants, bytes_of(&c))?;
        ctx.ps_shader_views(SOURCE_SLOT, &[None]);
        ctx.render_targets(&[target], None);
        ctx.ps_shader_views(SOURCE_SLOT, &[Some(source)]);
        ctx.viewport_at(0, 0, to.0, to.1);
        ctx.draw(3, 0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_layout() {
        // int2, uint2, then radius and 3 floats of padding.
        assert_eq!(std::mem::size_of::<BloomConstants>(), 32);
    }
}
