//! Bounce light on the card (`render::bounce`): the processor traces the
//! probes (the same [`Probes`] the CPU renderer keeps, from the same
//! scene, so the same numbers), and this uploads what changed and binds
//! them for every pixel shader: t80 the header and each probe's harmonics
//! (float4s), t81 each probe's distance map (float2s). `bounce_fill` in
//! `shaders.hlsl` reads them where the lit shading takes its sky light.
//! A frame that updated a slice of probes sends only that slice; a new
//! volume (or a renderer one update behind) sends all of it. While bounce
//! light is off, both slots are empty and the lookup reads zeros (off).

use crate::render::ambient::SkyLight;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::Probes;
use crate::scene::Scene;
use crate::sys::d3d11::*;

/// The slot of the header and harmonics; the distance maps are the next.
pub const SLOT: u32 = 80;

/// The card's two buffers for one volume size.
struct Buffers {
    probes: usize,
    light: (Buffer, ShaderView),
    depth: (Buffer, ShaderView),
}

#[derive(Default)]
pub struct GpuBounce {
    /// The probes, traced on the processor.
    pub probes: Probes,
    buffers: Option<Buffers>,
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
    /// changed and binds them (or empty slots while off).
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
            ctx.ps_shader_views(SLOT, &[None, None]);
            return Ok(());
        };
        let count = volume.layout.count();
        if self.buffers.as_ref().map(|b| b.probes) != Some(count) {
            let light = (HEADER + count * PROBE_FLOAT4S) * 16;
            self.buffers = Some(Buffers {
                probes: count,
                light: buffer(device, light, FORMAT_R32G32B32A32_FLOAT, HEADER + count * PROBE_FLOAT4S)?,
                depth: buffer(device, count * OCT * OCT * 8, FORMAT_R32G32_FLOAT, count * OCT * OCT)?,
            });
            self.sent = None;
        }
        let b = self.buffers.as_ref().expect("made above");
        let revision = self.probes.revision;
        if self.sent != Some(revision) {
            let ranges = self.probes.to_send(self.sent);
            let header = volume.header();
            ctx.update_buffer_range(&b.light.0, 0, bytes(&header))?;
            self.uploaded += std::mem::size_of_val(&header);
            for r in ranges.iter().filter(|r| !r.is_empty()) {
                let light = bytes(&volume.light[r.clone()]);
                ctx.update_buffer_range(&b.light.0, (HEADER + r.start * PROBE_FLOAT4S) * 16, light)?;
                let depth = bytes(&volume.depth[r.clone()]);
                ctx.update_buffer_range(&b.depth.0, r.start * OCT * OCT * 8, depth)?;
                self.uploaded += light.len() + depth.len();
            }
            self.sent = Some(revision);
        }
        ctx.ps_shader_views(SLOT, &[Some(&b.light.1), Some(&b.depth.1)]);
        Ok(())
    }
}
