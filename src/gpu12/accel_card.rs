//! The top level of a traced frame, placed on the card: `cs_ray_instances`
//! (`ray_shadows.hlsl`) writes one instance description per object straight
//! from the object rows (t96, after `cs_scatter` and `cs_spin` made them
//! current), so the processor never places 50,000 objects again each frame
//! (that loop took 1.5 ms there). What the rows don't hold, each object's
//! bottom-level structure and whether it blocks the sun's rays, goes up only
//! when it changes (t97, 16 bytes an object, with a cutout's non-opaque flag
//! and corner offset: `ray_cutout.rs`); the descriptions are written
//! through u1 and read by the build. Slots: t96 rows, t97 parts, u1, b11;
//! all but the rows unbound after.

use super::buffers::{Shape, Typed};
use super::ray_cutout::RayCuts;
use super::usage::Use;
use super::D3d12Renderer;
use crate::gpu::objects::ROW;
use crate::scene::Scene;
use crate::sys::d3d11::FORMAT_R32G32B32A32_UINT;
use crate::sys::d3d12::*;

pub(super) const DXIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cs_ray_instances.dxil"));
/// The shader's registers (the scene root signature's).
const PARTS_SLOT: usize = 97;
const DESCS_SLOT: usize = 1;
const CONSTANTS_SLOT: u32 = 11;
const GROUP: u32 = 64;

/// True when this build carries the shader.
pub fn compiled() -> bool {
    !DXIL.is_empty()
}

/// The buffers and pipeline of the card's instance descriptions.
pub struct CardInstances {
    pso: PipelineState,
    /// Per object: its bottom level's address (low, high), its ID and mask, and its
    /// cutout word (`ray_cutout::instance_word`: 0 unless a cutout).
    parts: Vec<[u32; 4]>,
    /// What the card holds of `parts` (made again, whole, when it changes).
    sent: Vec<[u32; 4]>,
    parts_buffer: Option<(Typed, usize)>,
    descs: Option<(Typed, usize)>,
    /// The cutouts' corners the trace alpha-tests with.
    pub cuts: RayCuts,
}

impl CardInstances {
    /// The descriptions' buffers, made as needed, and `pso` (made up front, `warm.rs`).
    pub fn new(pso: PipelineState) -> CardInstances {
        let (parts, sent, cuts) = (Vec::new(), Vec::new(), RayCuts::default());
        CardInstances { pso, parts, sent, parts_buffer: None, descs: None, cuts }
    }
}

/// A buffer of at least `count` uint4s in `slot` (doubling; the old one released).
fn at_least(
    r: &mut D3d12Renderer,
    which: fn(&mut CardInstances) -> &mut Option<(Typed, usize)>,
    count: usize,
    (read, write): (bool, bool),
) -> Result<bool, String> {
    let card = r.card_instances.as_mut().expect("made before");
    if matches!(which(card), Some((_, capacity)) if *capacity >= count) {
        return Ok(false);
    }
    if let Some((old, _)) = which(card).take() {
        old.release(&mut r.states, &mut r.descriptors, &mut r.frames);
    }
    let capacity = count.next_power_of_two().max(1024);
    let shape = Shape { format: FORMAT_R32G32B32A32_UINT, element: 16, count: capacity as u64, read, write };
    let state = if write { STATE_UNORDERED_ACCESS } else { STATE_COPY_DEST };
    let fresh = Typed::new(&r.device, (&mut r.states, &mut r.descriptors), shape, state)?;
    *which(r.card_instances.as_mut().expect("made before")) = Some((fresh, capacity));
    Ok(true)
}

impl D3d12Renderer {
    /// Builds the top level from the rows on the card (bound at t96 by `sync_objects`).
    pub(super) fn top_from_rows(&mut self, scene: &Scene) -> Result<(), String> {
        if self.card_instances.is_none() {
            let pso = match self.pipes.traced.instances.take() {
                Some(p) => p,
                None => self.device.compute_pipeline(&self.pipes.root, DXIL)?,
            };
            self.card_instances = Some(CardInstances::new(pso));
        }
        let n = self.instances.objects.rows().len().min(scene.objects.len());
        let mut cuts = std::mem::take(&mut self.card_instances.as_mut().expect("made above").cuts);
        let synced = self.sync_ray_cuts(scene, &mut cuts);
        self.card_instances.as_mut().expect("made above").cuts = cuts;
        synced?;
        // What the rows don't hold, worked out again (cheap: no placement) and sent if it changed.
        let accel = self.accel.as_ref().expect("the bottom level was built");
        let card = self.card_instances.as_mut().expect("made above");
        let cuts = &card.cuts;
        card.parts.clear();
        card.parts.extend(scene.objects[..n].iter().enumerate().map(|(i, o)| {
            let blas = accel.blas_address(o.mesh.index());
            let mask = super::accel::casts_traced_shadow(o) as u32 * super::accel::SHADOW_RAYS as u32;
            let cut = super::ray_cutout::instance_word(cuts, o);
            [blas as u32, (blas >> 32) as u32, (i as u32 & 0x00ff_ffff) | mask << 24, cut]
        }));
        let fresh = at_least(self, |c| &mut c.parts_buffer, n.max(1), (true, false))?;
        at_least(self, |c| &mut c.descs, n.max(1) * 4, (false, true))?;
        let card = self.card_instances.as_mut().expect("made above");
        let (parts_id, parts_read) = card.parts_buffer.as_ref().map(|(t, _)| (t.id, t.read)).expect("made above");
        let (descs_id, descs_write) = card.descs.as_ref().map(|(t, _)| (t.id, t.write)).expect("made above");
        let changed = fresh || card.parts != card.sent;
        if changed {
            std::mem::swap(&mut card.parts, &mut card.sent);
            let written = self.ring.write(&self.device, &mut self.frames, super::as_bytes(&card.sent), 16)?;
            self.states.need(&self.frames.list, &[(parts_id, Use::CopyTarget)]);
            let to = self.states.get(parts_id);
            self.frames.list.copy_buffer(to, 0, self.ring.buffer(), written.offset, written.bytes);
        }
        if n > 0 {
            let at = self.ring.constants(&self.device, &mut self.frames, &[n as u32, ROW as u32, 0, 0])?;
            self.states.need(&self.frames.list, &[(parts_id, Use::ShaderRead), (descs_id, Use::Storage)]);
            self.binds.srv(&self.descriptors, PARTS_SLOT, parts_read);
            self.binds.uav(&self.descriptors, DESCS_SLOT, descs_write);
            self.flush_compute()?;
            let list = &self.frames.list;
            list.pipeline(&self.card_instances.as_ref().expect("made above").pso);
            list.compute_constants(CONSTANTS_SLOT, at);
            list.dispatch((n as u32).div_ceil(GROUP), 1, 1);
            self.binds.srv(&self.descriptors, PARTS_SLOT, None);
            self.binds.uav(&self.descriptors, DESCS_SLOT, None);
        }
        // The build reads the descriptions as a shader resource.
        self.states.need(&self.frames.list, &[(descs_id, Use::ShaderRead)]);
        let descs = self.states.get(descs_id).address();
        let accel = self.accel.as_mut().expect("the bottom level was built");
        if changed {
            // An instance's structure or mask changed (one may have gone inactive): built anew.
            accel.rebuild_top();
        }
        accel.top(&self.device, &mut self.frames, (descs, n), (true, false), (0, 0))?;
        Ok(())
    }
}
