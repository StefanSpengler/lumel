//! Bloom on the card, as `render::bloom` does it on the CPU: one RGBA16F
//! texture per level going down and one per level coming back up, made for
//! the whole window's size (a pane uses its top left corner), and one
//! compute dispatch per level and direction: `cs_bloom_down` from the light
//! (or the level above) into each level, then `cs_bloom_up` from the level
//! below into each level's up texture, `up * radius + level * (1 - radius)`.
//! Each group reads its pixels once into groupshared memory, so a fine pixel
//! is read about once, not once per tap. `ps_tone` then reads the first
//! level's up texture (t34). Made on the first frame with bloom and again
//! when the window's size changes; nothing is allocated per frame.

use super::constants::bytes_of;
use super::pipeline::{bytecode, constant_buffer};
use crate::render::bloom::{half_size, level_count, MAX_LEVELS};
use crate::sys::d3d11::*;

/// The Bloom constants' slot, and the texture slots of the source, of the
/// glow `ps_tone` reads, of the level an up pass mixes with, and of the output.
pub const CONSTANTS_SLOT: u32 = 7;
pub const SOURCE_SLOT: u32 = 33;
pub const GLOW_SLOT: u32 = 34;
pub const LEVEL_SLOT: u32 = 36;
pub const OUT_SLOT: u32 = 3;

pub const LEVEL_FORMAT: u32 = FORMAT_R16G16B16A16_FLOAT;

/// Pixels per group side (`numthreads(8, 8, 1)`).
pub const GROUP: u32 = 8;

/// The Bloom constant buffer (b7), byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BloomConstants {
    pub origin: [i32; 2],
    pub size: [u32; 2],
    pub radius: f32,
    pub to: [u32; 2],
    pub pad: f32,
}

struct Level {
    out: UnorderedView,
    view: ShaderView,
    _texture: Texture2d,
}

impl Level {
    fn new(device: &Device, (w, h): (usize, usize)) -> Result<Level, String> {
        let desc = Texture2dDesc {
            width: w as u32,
            height: h as u32,
            mip_levels: 1,
            array_size: 1,
            format: LEVEL_FORMAT,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_DEFAULT,
            bind_flags: BIND_UNORDERED_ACCESS | BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let texture = device.texture2d(&desc, None)?;
        let uav = UnorderedViewDesc { format: LEVEL_FORMAT, view_dimension: UAV_DIMENSION_TEXTURE2D, union: [0; 3] };
        Ok(Level {
            out: device.unordered_view(&texture.0, &uav)?,
            view: device.shader_view(&texture.0, None)?,
            _texture: texture,
        })
    }
}

/// How many levels a pane of `size` has, and each level's size (`sizes[0]`: the pane's).
pub fn level_sizes(size: (u32, u32)) -> (usize, [(u32, u32); MAX_LEVELS + 1]) {
    let n = level_count(size.0 as usize, size.1 as usize);
    let mut sizes = [(0u32, 0u32); MAX_LEVELS + 1];
    sizes[0] = size;
    for k in 1..=n {
        let (w, h) = half_size(sizes[k - 1].0 as usize, sizes[k - 1].1 as usize);
        sizes[k] = (w as u32, h as u32);
    }
    (n, sizes)
}

pub struct GpuBloom {
    /// The window size the levels were made for.
    size: (u32, u32),
    /// Level `k + 1` going down, and coming back up (all but the smallest).
    downs: Vec<Level>,
    ups: Vec<Level>,
    down: ComputeShader,
    up: ComputeShader,
    last: ComputeShader,
    constants: Buffer,
}

impl GpuBloom {
    /// The levels for a `width` x `height` window.
    pub fn new(device: &Device, (width, height): (u32, u32)) -> Result<GpuBloom, String> {
        let (mut downs, mut ups) = (Vec::with_capacity(MAX_LEVELS), Vec::with_capacity(MAX_LEVELS));
        let (mut w, mut h) = (width as usize, height as usize);
        let n = level_count(w, h);
        for k in 0..n {
            (w, h) = half_size(w, h);
            downs.push(Level::new(device, (w, h))?);
            // The first level's always: it holds the blurred glow.
            if k + 1 < n || k == 0 {
                ups.push(Level::new(device, (w, h))?);
            }
        }
        Ok(GpuBloom {
            size: (width, height),
            downs,
            ups,
            down: device.compute_shader(bytecode("cs_bloom_down"))?,
            up: device.compute_shader(bytecode("cs_bloom_up"))?,
            last: device.compute_shader(bytecode("cs_bloom_last"))?,
            constants: constant_buffer(device, std::mem::size_of::<BloomConstants>())?,
        })
    }

    /// Whether these levels were made for a `width` x `height` window.
    pub fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size
    }

    /// Draws the glow of the pane at `origin` of size `size` in `light`, with
    /// `radius`. The caller has unbound `light` as a target. Returns the
    /// first level's view and size, for `ps_tone`.
    pub fn draw(
        &self,
        ctx: &Context,
        light: &ShaderView,
        (origin, size): ((u32, u32), (u32, u32)),
        radius: f32,
    ) -> Result<(&ShaderView, (u32, u32)), String> {
        let (n, sizes) = level_sizes(size);
        ctx.cs_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
        ctx.cs_shader(Some(&self.down));
        for k in 1..=n {
            let (source, at) = if k == 1 { (light, origin) } else { (&self.downs[k - 2].view, (0, 0)) };
            self.pass(ctx, (source, at, sizes[k - 1]), None, &self.downs[k - 1].out, sizes[k], 0.0)?;
        }
        // Fine level k from level k + 1: its down texture if the smallest, else its up one.
        let coarse = |k: usize| if k + 1 == n { &self.downs[k].view } else { &self.ups[k].view };
        ctx.cs_shader(Some(&self.up));
        for k in (2..n).rev() {
            let level = Some(&self.downs[k - 1].view);
            self.pass(ctx, (coarse(k), (0, 0), sizes[k + 1]), level, &self.ups[k - 1].out, sizes[k], radius)?;
        }
        // The first level, blurred; with no level below, itself mixed with nothing (radius 0).
        let (below, from, r) = if n > 1 { (coarse(1), sizes[2], radius) } else { (&self.downs[0].view, sizes[1], 0.0) };
        ctx.cs_shader(Some(&self.last));
        self.pass(ctx, (below, (0, 0), from), Some(&self.downs[0].view), &self.ups[0].out, sizes[1], r)?;
        ctx.cs_unordered_views(OUT_SLOT, &[None]);
        ctx.cs_shader_views(SOURCE_SLOT, &[None]);
        ctx.cs_shader_views(LEVEL_SLOT, &[None]);
        ctx.cs_shader(None);
        Ok((&self.ups[0].view, sizes[1]))
    }

    /// One level: `source` (its corner `at` and `from` its size), mixed with
    /// `level` if given, into `out` of size `to`.
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        ctx: &Context,
        (source, at, from): (&ShaderView, (u32, u32), (u32, u32)),
        level: Option<&ShaderView>,
        out: &UnorderedView,
        to: (u32, u32),
        radius: f32,
    ) -> Result<(), String> {
        let c = BloomConstants {
            origin: [at.0 as i32, at.1 as i32],
            size: [from.0, from.1],
            radius,
            to: [to.0, to.1],
            pad: 0.0,
        };
        ctx.write_buffer(&self.constants, bytes_of(&c))?;
        // The output was the last pass's source: unbind it as one before writing it.
        ctx.cs_shader_views(SOURCE_SLOT, &[None]);
        ctx.cs_shader_views(LEVEL_SLOT, &[None]);
        ctx.cs_unordered_views(OUT_SLOT, &[Some(out)]);
        ctx.cs_shader_views(SOURCE_SLOT, &[Some(source)]);
        ctx.cs_shader_views(LEVEL_SLOT, &[level]);
        ctx.dispatch(to.0.div_ceil(GROUP), to.1.div_ceil(GROUP), 1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_hlsl_layout() {
        // int2, uint2, radius, uint2, then 1 float of padding.
        assert_eq!(std::mem::size_of::<BloomConstants>(), 32);
    }
}
