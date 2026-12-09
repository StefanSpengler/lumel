//! Bounce light on Direct3D 12. Where the card can trace (DXR 1.1, the
//! shader built), it traces the probes itself (`bounce_rays.rs`): the
//! processor only plans the frame, and the header goes up when the volume
//! is laid out. Elsewhere the processor traces them (`render::bounce`, the
//! CPU renderer's reference), the slice a frame changed is copied up from
//! the upload ring (a new volume from a staging buffer of its own, so 2 MB
//! of probes never grow the ring for good). Either way t80 and t81 read
//! them in the lit shading. The buffers stay readable between copies; a
//! frame in flight reads the old numbers until the copy, which waits behind
//! it on the queue. While bounce light is off both registers hold null
//! views (zeros: off), and the buffers are retired once the card is past them.

use super::bounce_inputs::CardRays;
use super::descriptors::Descriptors;
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::ring::Ring;
use crate::render::ambient::SkyLight;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{Plan, Probes};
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
    /// The probes: planned, and traced on the processor unless the card traces them.
    pub probes: Probes,
    buffers: Option<Buffers>,
    /// The probes' revision the buffers hold (processor tracing).
    sent: Option<u64>,
    /// The card's pipeline and buffers, once it traced.
    pub(super) card: Option<CardRays>,
    /// What the card still traces this frame, once the top level is built.
    pub(super) pending: Plan,
    /// Whether the last frame's probes were traced on the card.
    on_card: bool,
    /// Trace on the processor even where the card could (checks compare the two).
    pub processor: bool,
    /// Probes the card traced so far (tests hold the plan to it).
    pub traced_on_card: usize,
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
    /// Plans the probes for `scene` at `time` (lit by `sky`): traces them
    /// here, or with `on_card` leaves them for [`super::D3d12Renderer`]'s
    /// trace after the top level. Copies what changed (recorded on `frames`'
    /// list). True when the views were made again (a reused descriptor
    /// slot: tables made before are stale).
    pub fn sync(
        &mut self,
        device: &Device,
        (frames, ring, d): (&mut Frames, &mut Ring, &mut Descriptors),
        (scene, sky, time, threads): (&Scene, &SkyLight, f32, usize),
        on_card: bool,
    ) -> Result<bool, String> {
        if on_card != self.on_card {
            // The other tracer starts from a fresh volume (each keeps its own numbers).
            self.probes.restart();
            self.pending = Plan::Nothing;
            self.on_card = on_card;
        }
        let plan = match on_card {
            true => self.probes.plan(scene, time),
            false => {
                self.probes.update(scene, sky, time, threads);
                Plan::Nothing
            }
        };
        // A frame that drew no pane traced nothing: a whole volume still waits.
        if !matches!((self.pending, plan), (Plan::Full { .. }, Plan::Slice { .. } | Plan::Nothing)) {
            self.pending = plan;
        }
        let Some(count) = self.probes.volume().map(|v| v.layout.count()) else {
            let had = self.buffers.is_some();
            self.release(d, frames);
            return Ok(had);
        };
        let remade = self.buffers.as_ref().map(|b| b.probes) != Some(count);
        if remade {
            self.release_buffers(d, frames);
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
        // On the card only the header goes up (when laid out): the card writes the probes.
        let ranges = if on_card { Vec::new() } else { self.probes.to_send(self.sent) };
        self.sent = Some(revision);
        if on_card && !matches!(plan, Plan::Full { .. }) && !remade {
            return Ok(remade);
        }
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
            if whole && !on_card {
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
        Ok(remade)
    }

    /// The views for t80 and t81 (none while off).
    pub fn views(&self) -> [Option<CpuHandle>; 2] {
        match &self.buffers {
            Some(b) => [Some(b.light.1), Some(b.depth.1)],
            None => [None, None],
        }
    }

    /// The buffers t80 and t81 read (none while off).
    pub(super) fn read_buffers(&self) -> Option<(&Resource, &Resource)> {
        self.buffers.as_ref().map(|b| (&b.light.0, &b.depth.0))
    }

    /// Retires every buffer (the card may still read them this frame) and gives their views back.
    fn release(&mut self, d: &mut Descriptors, frames: &mut Frames) {
        self.release_buffers(d, frames);
        if let Some(card) = self.card.take() {
            card.release(d, frames);
        }
        self.pending = Plan::Nothing;
    }

    fn release_buffers(&mut self, d: &mut Descriptors, frames: &mut Frames) {
        if let Some(b) = self.buffers.take() {
            for (r, v) in [b.light, b.depth] {
                d.views.give(v);
                frames.retire(r.0);
            }
        }
        self.sent = None;
    }
}
