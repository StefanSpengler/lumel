//! Bounce light on Direct3D 12. Where the card can trace (DXR 1.1, the
//! shader built), it traces the probes itself (`bounce_rays.rs`): the
//! processor only plans the frame, and the header goes up when the volume
//! is laid out. Elsewhere the processor traces them (`render::bounce`, the
//! CPU renderer's reference), the slice a frame changed is copied up from
//! the upload ring (a new volume from a staging buffer of its own, so 2 MB
//! of probes never grow the ring for good). Either way the probes' numbers
//! sit in two buffers (t80 header and harmonics, t83 distance maps), and
//! `cs_bounce_atlas` ([`D3d12Renderer::bounce_tiles`]) makes the changed
//! probes' tiles (`render::bounce::atlas`) in two textures the lit shading
//! reads (t81 light, t82 distance). Everything stays readable between
//! updates; a frame in flight reads the old numbers until the update, which
//! waits behind it on the queue. While bounce light is off the registers
//! hold null views (zeros: off), and the resources are retired once the
//! card is past them.

use super::bounce_inputs::CardRays;
use super::descriptors::Descriptors;
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::ring::Ring;
use super::D3d12Renderer;
use crate::render::ambient::SkyLight;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{Plan, Probes};
use crate::scene::Scene;
use crate::sys::d3d11::{FORMAT_R16G16B16A16_FLOAT, FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32_FLOAT};
use crate::sys::d3d12::*;
use std::ops::Range;

/// The register of the header and harmonics; the light tiles, the distance tiles and the distance maps are the next three.
pub const SLOT: usize = 80;
/// `cs_bounce_atlas`'s constants (b9) and its two outputs (u1, u2).
const ATLAS_CONSTANTS: u32 = 9;
const ATLAS_OUT: usize = 1;
const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;

/// A texture of tiles and its two views.
struct Atlas {
    resource: Resource,
    read: CpuHandle,
    write: CpuHandle,
}

/// The two buffers and two textures, with their views, for one volume size.
struct Buffers {
    probes: usize,
    /// The textures' size (`Volume::atlas_size`).
    size: [usize; 3],
    head: (Resource, CpuHandle),
    maps: (Resource, CpuHandle),
    light: Atlas,
    depth: Atlas,
}

#[derive(Default)]
pub struct Bounce {
    /// The probes: planned, and traced on the processor unless the card traces them.
    pub probes: Probes,
    buffers: Option<Buffers>,
    /// The probes' revision the buffers hold (processor tracing).
    sent: Option<u64>,
    /// The probes whose numbers this frame copied up and whose tiles are still to make.
    pub(super) tiles_due: Vec<Range<usize>>,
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

fn atlas(device: &Device, d: &mut Descriptors, [w, h, layers]: [usize; 3], format: u32) -> Result<Atlas, String> {
    let desc = ResourceDesc::texture(w as u32, h as u32, layers as u16, 1, format, RESOURCE_ALLOW_UNORDERED_ACCESS);
    let resource = device.resource(HEAP_DEFAULT, &desc, READ, None)?;
    let (read, write) = (d.views.take()?, d.views.take()?);
    device.shader_view(Some(&resource), &SrvDesc::array(format, layers as u32), read);
    let uav = UavDesc { format, dimension: UAV_TEXTURE2DARRAY, count: layers as u32, ..UavDesc::default() };
    device.unordered_view(Some(&resource), &uav, write);
    Ok(Atlas { resource, read, write })
}

impl Bounce {
    /// With the probes traced on the processor when `processor`.
    pub fn new(processor: bool) -> Bounce {
        Bounce { processor, ..Default::default() }
    }

    /// Plans the probes for `scene` at `time` (lit by `sky`): traces them
    /// here, or with `on_card` leaves them for [`super::D3d12Renderer`]'s
    /// trace after the top level. Copies what changed (recorded on `frames`'
    /// list), leaving its tiles due. True when the views were made again (a
    /// reused descriptor slot: tables made before are stale).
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
        let Some((count, size)) = self.probes.volume().map(|v| (v.layout.count(), v.atlas_size())) else {
            let had = self.buffers.is_some();
            self.release(d, frames);
            return Ok(had);
        };
        let remade = self.buffers.as_ref().map(|b| (b.probes, b.size)) != Some((count, size));
        if remade {
            self.release_buffers(d, frames);
            let light = HEADER + count * PROBE_FLOAT4S;
            self.buffers = Some(Buffers {
                probes: count,
                size,
                head: buffer(device, d, light * 16, FORMAT_R32G32B32A32_FLOAT, light)?,
                maps: buffer(device, d, count * OCT * OCT * 8, FORMAT_R32G32_FLOAT, count * OCT * OCT)?,
                light: atlas(device, d, size, FORMAT_R16G16B16A16_FLOAT)?,
                depth: atlas(device, d, size, FORMAT_R32G32_FLOAT)?,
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
        let (head, maps) = (&b.head.0, &b.maps.0);
        frames.list.barriers(&[transition(head, READ, STATE_COPY_DEST), transition(maps, READ, STATE_COPY_DEST)]);
        let header = volume.header();
        let mut copies: Vec<(bool, u64, Vec<u8>)> = vec![(true, 0, super::as_bytes(&header).to_vec())];
        for r in ranges.iter().filter(|r| !r.is_empty()) {
            let at = ((HEADER + r.start * PROBE_FLOAT4S) * 16) as u64;
            copies.push((true, at, super::as_bytes(&volume.light[r.clone()]).to_vec()));
            copies.push((false, (r.start * OCT * OCT * 8) as u64, super::as_bytes(&volume.depth[r.clone()]).to_vec()));
            self.tiles_due.push(r.clone());
        }
        for (light, at, bytes) in copies {
            let to = if light { head } else { maps };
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
        frames.list.barriers(&[transition(head, STATE_COPY_DEST, READ), transition(maps, STATE_COPY_DEST, READ)]);
        Ok(remade)
    }

    /// The views for t80..t82 (none while off).
    pub fn views(&self) -> [Option<CpuHandle>; 3] {
        match &self.buffers {
            Some(b) => [Some(b.head.1), Some(b.light.read), Some(b.depth.read)],
            None => [None, None, None],
        }
    }

    /// The buffers of the header and harmonics, and of the distance maps (none while off).
    pub(super) fn read_buffers(&self) -> Option<(&Resource, &Resource)> {
        self.buffers.as_ref().map(|b| (&b.head.0, &b.maps.0))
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
            for (r, v) in [b.head, b.maps] {
                d.views.give(v);
                frames.retire(r.0);
            }
            for a in [b.light, b.depth] {
                d.views.give(a.read);
                d.views.give(a.write);
                frames.retire(a.resource.0);
            }
        }
        self.sent = None;
        self.tiles_due.clear();
    }
}

impl D3d12Renderer {
    /// Makes the tiles of probes `ranges` from their numbers (`cs_bounce_atlas`, one group a
    /// probe), on the shared root. The numbers are copied up; the lit shading reads the tiles after.
    pub(super) fn bounce_tiles(&mut self, ranges: &[Range<usize>]) -> Result<(), String> {
        let Some(b) = self.bounce.buffers.as_ref().filter(|_| !ranges.is_empty()) else { return Ok(()) };
        let (head, maps, light, depth) = (b.head.1, b.maps.1, b.light.write, b.depth.write);
        let (light_r, depth_r) = (b.light.resource.clone(), b.depth.resource.clone());
        self.frames.list.barriers(&[
            transition(&light_r, READ, STATE_UNORDERED_ACCESS),
            transition(&depth_r, READ, STATE_UNORDERED_ACCESS),
        ]);
        let d = &self.descriptors;
        self.binds.srv(d, SLOT, Some(head));
        self.binds.srv(d, SLOT + 1, None);
        self.binds.srv(d, SLOT + 2, None);
        self.binds.srv(d, SLOT + 3, Some(maps));
        self.binds.uav(d, ATLAS_OUT, Some(light));
        self.binds.uav(d, ATLAS_OUT + 1, Some(depth));
        self.flush_compute()?;
        let pso = self.pipes.compute(&self.device, "cs_bounce_atlas")?;
        self.frames.list.pipeline(pso);
        for r in ranges.iter().filter(|r| !r.is_empty()) {
            let at = self.ring.constants(&self.device, &mut self.frames, &[r.start as u32, 0, 0, 0])?;
            self.frames.list.compute_constants(ATLAS_CONSTANTS, at);
            self.frames.list.dispatch(r.len() as u32, 1, 1);
        }
        let d = &self.descriptors;
        self.binds.uav(d, ATLAS_OUT, None);
        self.binds.uav(d, ATLAS_OUT + 1, None);
        self.binds.srv(d, SLOT + 3, None);
        self.frames.list.compute_constants(ATLAS_CONSTANTS, self.zeros.address());
        self.frames.list.barriers(&[
            transition(&light_r, STATE_UNORDERED_ACCESS, READ),
            transition(&depth_r, STATE_UNORDERED_ACCESS, READ),
        ]);
        Ok(())
    }
}
