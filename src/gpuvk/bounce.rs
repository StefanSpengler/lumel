//! Bounce light on Vulkan, as `gpu12/bounce.rs` keeps it: where the device
//! can trace (ray queries, the shader built) the card traces the probes
//! (`bounce_rays.rs`) and the processor only plans the frame; elsewhere the
//! processor traces them (`render::bounce`, the CPU renderer's reference) and
//! the slice a frame changed is copied up. Either way the probes' numbers sit
//! in two typed buffers (t80 header and harmonics, t83 distance maps), and
//! `cs_bounce_atlas` makes the changed probes' tiles (`render::bounce::atlas`)
//! in two image arrays the lit shading reads (t81 light, t82 distance). All
//! four are in the state table, readable by every shader and written only by
//! the copy or the atlas pass that declares it, so a frame in flight reads
//! the old numbers until the update behind it. While bounce light is off the
//! registers hold null descriptors (zeros: off) and the resources are retired
//! once the card is past them.

use super::binds::{Constants, View};
use super::buffers::{Shape, Typed};
use super::context::Gpu;
use super::images::upload_buffer;
use super::states::States;
use super::VulkanRenderer;
use crate::gpu12::usage::{ResourceId, Use};
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{Plan, Probes};
use crate::scene::Scene;
use crate::sys::vulkan::*;
use std::ops::Range;

/// The register of the header and harmonics; the light tiles, the distance tiles and the distance maps are the next three.
pub const SLOT: usize = 80;
/// `cs_bounce_atlas`'s constants (b9) and its two outputs (u1, u2).
const ATLAS_B: usize = 9;
const ATLAS_OUT: usize = 1;

/// An image array of tiles, readable and storage, with its one view.
#[derive(Clone, Copy)]
struct Atlas {
    id: ResourceId,
    view: Handle,
}

/// The two buffers and two images for one volume size.
struct Buffers {
    probes: usize,
    /// The images' size (`Volume::atlas_size`).
    size: [usize; 3],
    head: Typed,
    maps: Typed,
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
    tiles_due: Vec<Range<usize>>,
    /// The card's inputs and outputs, once it traced.
    pub(super) card: Option<super::bounce_rays::CardRays>,
    /// What the card still traces this frame.
    pub(super) pending: Plan,
    /// Whether the last frame's probes were traced on the card.
    on_card: bool,
    /// Trace on the processor even where the card could (checks compare the two).
    pub processor: bool,
    /// Probes the card traced so far (tests hold the plan to it).
    pub traced_on_card: usize,
    /// Whether this frame's probes are traced on the card (decided once, at its start).
    pub(super) rays: bool,
}

impl Bounce {
    /// With the probes traced on the processor when `processor`.
    pub fn new(processor: bool) -> Bounce {
        Bounce { processor, ..Default::default() }
    }
}

fn atlas(gpu: &mut Gpu, states: &mut States, [w, h, layers]: [usize; 3], format: u32) -> Result<Atlas, String> {
    let usage = IMAGE_SAMPLED | IMAGE_STORAGE | IMAGE_TRANSFER_DST;
    let info = ImageCreateInfo::new_2d(format, (w as u32, h as u32), layers as u32, usage);
    let image = gpu.image(&info, VIEW_TYPE_2D_ARRAY, ASPECT_COLOR)?;
    let view = image.view;
    Ok(Atlas { id: states.add_image(image, ASPECT_COLOR), view })
}

fn typed(gpu: &mut Gpu, states: &mut States, format: u32, element: u64, count: usize) -> Result<Typed, String> {
    Typed::new(gpu, states, Shape { format, element, count: count as u64, write: false, draws: false })
}

impl Buffers {
    fn make(gpu: &mut Gpu, states: &mut States, probes: usize, size: [usize; 3]) -> Result<Buffers, String> {
        let light = HEADER + probes * PROBE_FLOAT4S;
        let head = typed(gpu, states, FORMAT_R32G32B32A32_SFLOAT, 16, light)?;
        // Each step that fails gives back what the ones before made.
        let maps = typed(gpu, states, FORMAT_R32G32_SFLOAT, 8, probes * OCT * OCT)
            .inspect_err(|_| states.remove(head.id, gpu))?;
        let lit = atlas(gpu, states, size, FORMAT_R16G16B16A16_FLOAT).inspect_err(|_| {
            states.remove(head.id, gpu);
            states.remove(maps.id, gpu);
        })?;
        let far = atlas(gpu, states, size, FORMAT_R32G32_SFLOAT).inspect_err(|_| {
            states.remove(head.id, gpu);
            states.remove(maps.id, gpu);
            states.remove(lit.id, gpu);
        })?;
        Ok(Buffers { probes, size, head, maps, light: lit, depth: far })
    }

    /// Retires all four (destroyed once the card is past this frame).
    fn release(self, states: &mut States, gpu: &mut Gpu) {
        for id in [self.head.id, self.maps.id, self.light.id, self.depth.id] {
            states.remove(id, gpu);
        }
    }

    fn all(&self, usage: Use) -> [(ResourceId, Use); 4] {
        [(self.head.id, usage), (self.maps.id, usage), (self.light.id, usage), (self.depth.id, usage)]
    }
}

impl VulkanRenderer {
    /// True when bounce light's probes are traced on this device (ray queries and the shader built).
    pub fn bounce_on_card(&mut self) -> bool {
        self.gpu.ray_tracing && !self.bounce.processor && self.pipes.compute(&self.gpu, "cs_bounce_rays").is_ok()
    }

    /// Traces bounce light's probes on the processor even where the card could (on), or
    /// wherever the card can (off, the default). Checks compare the two.
    pub fn set_bounce_on_processor(&mut self, on: bool) {
        self.bounce.processor = on;
    }

    /// Probes the card traced so far.
    pub fn bounce_traced_on_card(&self) -> usize {
        self.bounce.traced_on_card
    }

    /// True when bounce light's volume is on the card.
    pub fn bounce_held(&self) -> bool {
        self.bounce.buffers.is_some()
    }

    /// Plans the probes for `scene` at `time` (traces them here, or with `on_card` leaves them
    /// for [`VulkanRenderer::trace_bounce`]), copies what changed up and leaves its tiles due.
    pub(super) fn sync_bounce(&mut self, scene: &Scene, time: f32, on_card: bool) -> Result<(), String> {
        let threads = self.settings.threads.max(1);
        let b = &mut self.bounce;
        if on_card != b.on_card {
            // The other tracer starts from a fresh volume (each keeps its own numbers).
            b.probes.restart();
            b.pending = Plan::Nothing;
            b.on_card = on_card;
        }
        let plan = match on_card {
            true => b.probes.plan(scene, time),
            false => {
                let sky = &self.tables.as_ref().expect("made with the renderer").sky;
                b.probes.update(scene, sky, time, threads);
                Plan::Nothing
            }
        };
        // A frame that drew no pane traced nothing: a whole volume still waits.
        if !matches!((b.pending, plan), (Plan::Full { .. }, Plan::Slice { .. } | Plan::Nothing)) {
            b.pending = plan;
        }
        let Some((count, size)) = b.probes.volume().map(|v| (v.layout.count(), v.atlas_size())) else {
            self.release_bounce();
            return Ok(());
        };
        let remade = self.bounce.buffers.as_ref().map(|b| (b.probes, b.size)) != Some((count, size));
        if remade {
            self.release_bounce_buffers();
            let made = Buffers::make(&mut self.gpu, &mut self.states, count, size)?;
            // Readable from the start, and zero (a tile that counts for nothing: its fourth
            // number is 0): the lit shading may read them before the first tiles are made.
            let (first, atlases) = (made.all(Use::ShaderRead), (made.light, made.depth));
            self.bounce.buffers = Some(made);
            self.clear_atlases(atlases)?;
            self.need(&first)?;
        }
        let b = &mut self.bounce;
        let revision = b.probes.revision;
        if b.sent == Some(revision) {
            return Ok(());
        }
        let volume = b.probes.volume().expect("checked above");
        let whole = !matches!(b.sent, Some(r) if r + 1 == revision);
        // On the card only the header goes up (when laid out): the card writes the probes.
        let ranges = if on_card { Vec::new() } else { b.probes.to_send(b.sent) };
        b.sent = Some(revision);
        if on_card && !matches!(plan, Plan::Full { .. }) && !remade {
            return Ok(());
        }
        let header = volume.header();
        let mut copies: Vec<(bool, u64, Vec<u8>)> = vec![(true, 0, super::as_bytes(&header).to_vec())];
        for r in ranges.iter().filter(|r| !r.is_empty()) {
            let at = ((HEADER + r.start * PROBE_FLOAT4S) * 16) as u64;
            copies.push((true, at, super::as_bytes(&volume.light[r.clone()]).to_vec()));
            copies.push((false, (r.start * OCT * OCT * 8) as u64, super::as_bytes(&volume.depth[r.clone()]).to_vec()));
            b.tiles_due.push(r.clone());
        }
        let held = b.buffers.as_ref().expect("made above");
        let (head, maps) = (held.head, held.maps);
        self.need(&[(head.id, Use::CopyTarget), (maps.id, Use::CopyTarget)])?;
        let (head_buffer, maps_buffer) = (self.states.buffer(head.id).handle, self.states.buffer(maps.id).handle);
        for (light, at, bytes) in copies {
            let to = if light { head_buffer } else { maps_buffer };
            if whole && !on_card {
                // A whole volume from a staging buffer of its own, retired once copied.
                let staging = upload_buffer(&mut self.gpu, &bytes, BUFFER_TRANSFER_SRC)?;
                let done = self.copy_buffer((to, at), (staging.handle, 0), bytes.len() as u64);
                self.gpu.retire_buffer(staging);
                done?;
            } else {
                let written = self.ring.write(&mut self.gpu, &bytes, 16)?;
                self.copy_buffer((to, at), (written.buffer, written.offset), written.bytes)?;
            }
        }
        self.need(&[(head.id, Use::ShaderRead), (maps.id, Use::ShaderRead)])
    }

    /// Fills both atlases with zeros (a new image's contents are undefined).
    fn clear_atlases(&mut self, (light, depth): (Atlas, Atlas)) -> Result<(), String> {
        self.need(&[(light.id, Use::CopyTarget), (depth.id, Use::CopyTarget)])?;
        let cmd = self.cmd()?;
        for a in [light, depth] {
            let image = self.states.image(a.id);
            let range = SubresourceRange {
                aspect: ASPECT_COLOR,
                base_mip: 0,
                mip_count: 1,
                base_layer: 0,
                layer_count: image.layers,
            };
            // SAFETY: the image is in the transfer destination layout (declared above).
            unsafe {
                (self.gpu.device.fns.vkCmdClearColorImage)(cmd, image.handle, LAYOUT_TRANSFER_DST, &[0.0; 4], 1, &range)
            };
        }
        Ok(())
    }

    /// The tiles of the probes copied up this frame.
    pub(super) fn bounce_tiles_due(&mut self) -> Result<(), String> {
        let due = std::mem::take(&mut self.bounce.tiles_due);
        self.bounce_tiles(&due)
    }

    /// Makes the tiles of probes `ranges` from their numbers (`cs_bounce_atlas`, one group a
    /// probe). The numbers are copied up; the lit shading reads the tiles after.
    pub(super) fn bounce_tiles(&mut self, ranges: &[Range<usize>]) -> Result<(), String> {
        let ranges: Vec<&Range<usize>> = ranges.iter().filter(|r| !r.is_empty()).collect();
        let Some(b) = self.bounce.buffers.as_ref().filter(|_| !ranges.is_empty()) else { return Ok(()) };
        let (head, maps, light, depth) = (b.head, b.maps, b.light, b.depth);
        self.need(&[
            (head.id, Use::ShaderRead),
            (maps.id, Use::ShaderRead),
            (light.id, Use::Storage),
            (depth.id, Use::Storage),
        ])?;
        let kept = (self.binds.cbv_of(ATLAS_B), self.binds.uav_of(ATLAS_OUT), self.binds.uav_of(ATLAS_OUT + 1));
        self.binds.srv(SLOT, View::Texel(head.view));
        self.binds.srv(SLOT + 1, View::None);
        self.binds.srv(SLOT + 2, View::None);
        self.binds.srv(SLOT + 3, View::Texel(maps.view));
        self.binds.uav(ATLAS_OUT, View::Image(light.view, LAYOUT_GENERAL));
        self.binds.uav(ATLAS_OUT + 1, View::Image(depth.view, LAYOUT_GENERAL));
        self.compute("cs_bounce_atlas")?;
        for r in ranges {
            let at = self.ring.constants(&mut self.gpu, &[r.start as u32, 0, 0, 0])?;
            self.binds.cbv(ATLAS_B, Some(Constants::ring(at)));
            self.dispatch(r.len() as u32, 1, 1)?;
        }
        self.binds.srv(SLOT + 3, View::None);
        self.binds.uav(ATLAS_OUT, kept.1);
        self.binds.uav(ATLAS_OUT + 1, kept.2);
        self.binds.cbv(ATLAS_B, kept.0);
        self.need(&[(light.id, Use::ShaderRead), (depth.id, Use::ShaderRead)])
    }

    /// Binds the volume for the lit shading and the others that read it (t80..t82; none while off).
    pub(super) fn bind_bounce(&mut self) {
        let views = self.bounce.buffers.as_ref().map(|b| (b.head.view, b.light.view, b.depth.view));
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        self.binds.srv(SLOT, views.map_or(View::None, |v| View::Texel(v.0)));
        self.binds.srv(SLOT + 1, views.map_or(View::None, |v| read(v.1)));
        self.binds.srv(SLOT + 2, views.map_or(View::None, |v| read(v.2)));
        self.binds.srv(SLOT + 3, View::None);
    }

    /// The buffers' ids and the images', for the card's tracer.
    pub(super) fn bounce_resources(&self) -> Option<(Typed, Typed, Handle, Handle, ResourceId, ResourceId)> {
        self.bounce.buffers.as_ref().map(|b| (b.head, b.maps, b.light.view, b.depth.view, b.light.id, b.depth.id))
    }

    /// Retires every buffer and the card's inputs (the card may still read them this frame).
    pub(super) fn release_bounce(&mut self) {
        self.release_bounce_buffers();
        if let Some(card) = self.bounce.card.take() {
            card.release(&mut self.states, &mut self.gpu);
        }
        self.bounce.pending = Plan::Nothing;
    }

    fn release_bounce_buffers(&mut self) {
        if let Some(b) = self.bounce.buffers.take() {
            for s in SLOT..=SLOT + 3 {
                self.binds.srv(s, View::None);
            }
            b.release(&mut self.states, &mut self.gpu);
        }
        self.bounce.sent = None;
        self.bounce.tiles_due.clear();
    }
}
