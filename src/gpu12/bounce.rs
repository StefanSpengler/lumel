//! Bounce light on Direct3D 12, as `gpu::bounce` does it on Direct3D 11:
//! the processor traces the probes (`render::bounce`, the same numbers on
//! every renderer), the slice a frame changed is copied up from the upload
//! ring (a new volume from a staging buffer of its own, so 2 MB of probes
//! never grow the ring for good), and t80 and t81 read them in the lit
//! shading. The buffers stay readable between copies; a frame in flight
//! reads the old numbers until the copy, which waits behind it on the
//! queue. While bounce light is off both registers hold null views (zeros:
//! off), and the buffers are retired once the card is past them.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::ring::Ring;
use crate::render::ambient::SkyLight;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::Probes;
use crate::scene::Scene;
use crate::sys::d3d11::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32_FLOAT};
use crate::sys::d3d12::*;

/// The register of the header and harmonics; the distance maps are the next.
pub const SLOT: usize = 80;
const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;

/// The two buffers and their views for one volume size.
struct Buffers {
    probes: usize,
    light: (Resource, CpuHandle),
    depth: (Resource, CpuHandle),
}

#[derive(Default)]
pub struct Bounce {
    /// The probes, traced on the processor.
    pub probes: Probes,
    buffers: Option<Buffers>,
    /// The probes' revision the buffers hold.
    sent: Option<u64>,
}

fn buffer(
    device: &Device,
    d: &mut Descriptors,
    bytes: usize,
    format: u32,
    count: usize,
) -> Result<(Resource, CpuHandle), String> {
    let r = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes as u64, 0), READ, None)?;
    let view = d.views.take()?;
    device.shader_view(Some(&r), &SrvDesc::buffer(format, 0, count as u32), view);
    Ok((r, view))
}

impl Bounce {
    /// Updates the probes for `scene` at `time` (lit by `sky`) and copies
    /// what changed (recorded on `frames`' list). True when the views were
    /// made again (a reused descriptor slot: tables made before are stale).
    pub fn sync(
        &mut self,
        device: &Device,
        (frames, ring, d): (&mut Frames, &mut Ring, &mut Descriptors),
        (scene, sky, time, threads): (&Scene, &SkyLight, f32, usize),
    ) -> Result<bool, String> {
        self.probes.update(scene, sky, time, threads);
        let Some(count) = self.probes.volume().map(|v| v.layout.count()) else {
            let had = self.buffers.is_some();
            self.release(d, frames);
            return Ok(had);
        };
        let remade = self.buffers.as_ref().map(|b| b.probes) != Some(count);
        if remade {
            self.release(d, frames);
            let light = HEADER + count * PROBE_FLOAT4S;
            self.buffers = Some(Buffers {
                probes: count,
                light: buffer(device, d, light * 16, FORMAT_R32G32B32A32_FLOAT, light)?,
                depth: buffer(device, d, count * OCT * OCT * 8, FORMAT_R32G32_FLOAT, count * OCT * OCT)?,
            });
        }
        let revision = self.probes.revision;
        if self.sent == Some(revision) {
            return Ok(remade);
        }
        let b = self.buffers.as_ref().expect("made above");
        let volume = self.probes.volume().expect("checked above");
        let whole = !matches!(self.sent, Some(r) if r + 1 == revision);
        let ranges = self.probes.to_send(self.sent);
        frames
            .list
            .barriers(&[transition(&b.light.0, READ, STATE_COPY_DEST), transition(&b.depth.0, READ, STATE_COPY_DEST)]);
        let header = volume.header();
        let mut copies: Vec<(bool, u64, Vec<u8>)> = vec![(true, 0, super::as_bytes(&header).to_vec())];
        for r in ranges.iter().filter(|r| !r.is_empty()) {
            let at = ((HEADER + r.start * PROBE_FLOAT4S) * 16) as u64;
            copies.push((true, at, super::as_bytes(&volume.light[r.clone()]).to_vec()));
            copies.push((false, (r.start * OCT * OCT * 8) as u64, super::as_bytes(&volume.depth[r.clone()]).to_vec()));
        }
        for (light, at, bytes) in copies {
            let to = if light { &b.light.0 } else { &b.depth.0 };
            if whole {
                // A whole volume from a staging buffer of its own, retired once copied.
                let staging = upload_buffer(device, &bytes)?;
                frames.list.copy_buffer(to, at, &staging, 0, bytes.len() as u64);
                frames.retire(staging.0);
            } else {
                let written = ring.write(device, frames, &bytes, 16)?;
                frames.list.copy_buffer(to, at, ring.buffer(), written.offset, written.bytes);
            }
        }
        frames
            .list
            .barriers(&[transition(&b.light.0, STATE_COPY_DEST, READ), transition(&b.depth.0, STATE_COPY_DEST, READ)]);
        self.sent = Some(revision);
        Ok(remade)
    }

    /// The views for t80 and t81 (none while off).
    pub fn views(&self) -> [Option<CpuHandle>; 2] {
        match &self.buffers {
            Some(b) => [Some(b.light.1), Some(b.depth.1)],
            None => [None, None],
        }
    }

    /// Retires the buffers (the card may still read them this frame) and gives their views back.
    fn release(&mut self, d: &mut Descriptors, frames: &mut Frames) {
        if let Some(b) = self.buffers.take() {
            for (r, v) in [b.light, b.depth] {
                d.views.give(v);
                frames.retire(r.0);
            }
        }
        self.sent = None;
    }
}
