//! Bounce light on the card (`render::bounce`): the processor traces the
//! probes (the same [`Probes`] the CPU renderer keeps, from the same
//! scene, so the same numbers), and this uploads what changed: t80 the
//! header and each probe's harmonics (float4s), t83 each probe's distance
//! map (float2s). `cs_bounce_atlas` then makes the changed probes' tiles
//! (`render::bounce::atlas`) in two textures, t81 light and t82 distance,
//! and `bounce_fill` in `shaders.hlsl` reads the header and the tiles
//! where the lit shading takes its sky light. A frame that updated a slice
//! of probes sends only that slice; a new volume (or a renderer one update
//! behind) sends all of it. While bounce light is off, the slots are empty
//! and the lookup reads zeros (off).

use super::constants::bytes_of;
use super::pipeline::{bytecode, constant_buffer};
use crate::render::ambient::SkyLight;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::Probes;
use crate::scene::Scene;
use crate::sys::d3d11::*;

/// The slot of the header and harmonics; the light tiles, the distance tiles and the distance maps are the next three.
pub const SLOT: u32 = 80;
/// `cs_bounce_atlas`'s constants (b9) and its two outputs (u1, u2).
const ATLAS_CONSTANTS: u32 = 9;
const ATLAS_OUT: u32 = 1;

/// A texture of tiles, read by the lit shading and written by `cs_bounce_atlas`.
struct Atlas {
    view: ShaderView,
    out: UnorderedView,
    _texture: Texture2d,
}

impl Atlas {
    fn new(device: &Device, [w, h, layers]: [usize; 3], format: u32) -> Result<Atlas, String> {
        let desc = Texture2dDesc {
            width: w as u32,
            height: h as u32,
            mip_levels: 1,
            array_size: layers as u32,
            format,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            usage: USAGE_DEFAULT,
            bind_flags: BIND_UNORDERED_ACCESS | BIND_SHADER_RESOURCE,
            cpu_access_flags: 0,
            misc_flags: 0,
        };
        let texture = device.texture2d(&desc, None)?;
        let uav =
            UnorderedViewDesc { format, view_dimension: UAV_DIMENSION_TEXTURE2DARRAY, union: [0, 0, layers as u32] };
        Ok(Atlas {
            out: device.unordered_view(&texture.0, &uav)?,
            view: device.shader_view(&texture.0, None)?,
            _texture: texture,
        })
    }
}

/// The card's buffers and textures for one volume size.
struct Buffers {
    probes: usize,
    /// The textures' size (`Volume::atlas_size`).
    size: [usize; 3],
    head: (Buffer, ShaderView),
    maps: (Buffer, ShaderView),
    light: Atlas,
    depth: Atlas,
}

#[derive(Default)]
pub struct GpuBounce {
    /// The probes, traced on the processor.
    pub probes: Probes,
    buffers: Option<Buffers>,
    /// `cs_bounce_atlas` and its constants (the first probe), made on first use.
    atlas: Option<(ComputeShader, Buffer)>,
    /// The probes' revision the buffers hold.
    sent: Option<u64>,
    /// Bytes sent by the last sync (tests hold the partial uploads to it).
    pub uploaded: usize,
}

fn buffer(device: &Device, bytes: usize, format: u32, count: usize) -> Result<(Buffer, ShaderView), String> {
    let desc = BufferDesc {
        byte_width: bytes as u32,
        usage: USAGE_DEFAULT,
        bind_flags: BIND_SHADER_RESOURCE,
        ..Default::default()
    };
    let buffer = device.buffer(&desc, Some(&vec![0u8; bytes]))?;
    let view_desc = ShaderViewDesc { format, view_dimension: SRV_DIMENSION_BUFFER, union: [0, count as u32, 0, 0] };
    let view = device.shader_view(&buffer.0, Some(&view_desc))?;
    Ok((buffer, view))
}

fn bytes<T: Copy>(values: &[T]) -> &[u8] {
    // SAFETY: plain floats, read as bytes.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) }
}

impl GpuBounce {
    /// Updates the probes for `scene` at `time` (lit by `sky`), sends what
    /// changed, makes its tiles and binds them (or empty slots while off).
    pub fn sync(
        &mut self,
        device: &Device,
        ctx: &Context,
        (scene, sky, time, threads): (&Scene, &SkyLight, f32, usize),
    ) -> Result<(), String> {
        self.probes.update(scene, sky, time, threads);
        self.uploaded = 0;
        let Some(volume) = self.probes.volume() else {
            self.buffers = None;
            self.sent = None;
            ctx.ps_shader_views(SLOT, &[None, None, None]);
            return Ok(());
        };
        let count = volume.layout.count();
        let size = volume.atlas_size();
        if self.buffers.as_ref().map(|b| (b.probes, b.size)) != Some((count, size)) {
            let light = HEADER + count * PROBE_FLOAT4S;
            self.buffers = Some(Buffers {
                probes: count,
                size,
                head: buffer(device, light * 16, FORMAT_R32G32B32A32_FLOAT, light)?,
                maps: buffer(device, count * OCT * OCT * 8, FORMAT_R32G32_FLOAT, count * OCT * OCT)?,
                light: Atlas::new(device, size, FORMAT_R16G16B16A16_FLOAT)?,
                depth: Atlas::new(device, size, FORMAT_R32G32_FLOAT)?,
            });
            self.sent = None;
        }
        if self.atlas.is_none() {
            let shader = device.compute_shader(bytecode("cs_bounce_atlas"))?;
            self.atlas = Some((shader, constant_buffer(device, 16)?));
        }
        let b = self.buffers.as_ref().expect("made above");
        let revision = self.probes.revision;
        if self.sent != Some(revision) {
            let ranges: Vec<_> = self.probes.to_send(self.sent).into_iter().filter(|r| !r.is_empty()).collect();
            let header = volume.header();
            ctx.update_buffer_range(&b.head.0, 0, bytes(&header))?;
            self.uploaded += std::mem::size_of_val(&header);
            for r in &ranges {
                let light = bytes(&volume.light[r.clone()]);
                ctx.update_buffer_range(&b.head.0, (HEADER + r.start * PROBE_FLOAT4S) * 16, light)?;
                let depth = bytes(&volume.depth[r.clone()]);
                ctx.update_buffer_range(&b.maps.0, r.start * OCT * OCT * 8, depth)?;
                self.uploaded += light.len() + depth.len();
            }
            // The changed probes' tiles, one group each (the textures unbound from the lit shading first).
            let (shader, constants) = self.atlas.as_ref().expect("made above");
            ctx.ps_shader_views(SLOT, &[None, None, None]);
            ctx.cs_shader(Some(shader));
            ctx.cs_constant_buffers(ATLAS_CONSTANTS, &[constants]);
            ctx.cs_shader_views(SLOT, &[Some(&b.head.1), None, None, Some(&b.maps.1)]);
            ctx.cs_unordered_views(ATLAS_OUT, &[Some(&b.light.out), Some(&b.depth.out)]);
            for r in &ranges {
                ctx.write_buffer(constants, bytes_of(&[r.start as u32, 0, 0, 0]))?;
                ctx.dispatch(r.len() as u32, 1, 1);
            }
            ctx.cs_unordered_views(ATLAS_OUT, &[None, None]);
            ctx.cs_shader_views(SLOT, &[None, None, None, None]);
            ctx.cs_shader(None);
            self.sent = Some(revision);
        }
        ctx.ps_shader_views(SLOT, &[Some(&b.head.1), Some(&b.light.view), Some(&b.depth.view)]);
        Ok(())
    }
}
