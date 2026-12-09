//! Culling on the card for big worlds, as `gpu::culling` does it on
//! Direct3D 11 (the same CPU half: `Culling::group` lists the groups, and
//! the same four passes and constants): `cs_cull_mark` tests each grouped
//! object's sphere (its row, t96) against the camera and each sun zone,
//! `cs_cull_blocks` and `cs_cull_write` pack each pass's survivors in the
//! CPU's group order, `cs_cull_args` writes each group's draw arguments.
//! Between the passes a UAV barrier; after them the packed lists become
//! the culled draws' instance stream and the arguments their indirect
//! draws (`ExecuteIndirect`, one per group and pass). The groups' lists go
//! up only when the CPU listed them again.

use super::buffers::{Shape, Typed};
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::gpu::culling::{self, Against, ARGS_BYTES, BLOCK, PASSES};
use crate::sys::d3d11::{FORMAT_R32G32B32A32_UINT, FORMAT_R32_UINT};
use crate::sys::d3d12::*;

/// The card's buffers, sized for `objects` objects and `groups` groups.
pub struct Buffers {
    objects: usize,
    groups: usize,
    sorted: Typed,
    table: Typed,
    /// Prefix, block sums, lists, arguments, bits: u0..u4.
    rw: [Typed; 5],
}

/// The culling buffers and the indirect draw's signature, made on the first big world.
#[derive(Default)]
pub struct CardCulling {
    buffers: Option<Buffers>,
    pub signature: Option<CommandSignature>,
}

impl CardCulling {
    /// The packed lists (the culled draws' instance stream) and their size, and the arguments.
    pub fn lists(&self) -> Option<(ResourceId, u64, ResourceId)> {
        self.buffers.as_ref().map(|b| (b.rw[2].id, b.rw[2].bytes, b.rw[3].id))
    }

    /// The block sums (occlusion reads two totals from them: `occlusion.rs`).
    pub fn sums(&self) -> Option<ResourceId> {
        self.buffers.as_ref().map(|b| b.rw[1].id)
    }

    /// Every buffer, to give back (a new device, a dropped renderer: nothing else holds them).
    fn take(&mut self) -> Option<Buffers> {
        self.buffers.take()
    }
}

impl D3d12Renderer {
    /// Culls every grouped object on the card for one pane (the rows bound at t96).
    pub(super) fn cull_on_card(&mut self, against: Against) -> Result<(), String> {
        let (n, g) = (self.instances.culling.sorted.len(), self.instances.culling.groups.len());
        if !matches!(&self.culled.buffers, Some(b) if b.objects >= n.max(1) && b.groups >= g.max(1)) {
            self.release_culling();
            let (objects, groups) = (n.max(1).next_power_of_two().max(BLOCK), g.max(1).next_power_of_two());
            self.culled.buffers = Some(self.cull_buffers(objects, groups)?);
            self.instances.culling.stale = true;
        }
        if self.culled.signature.is_none() {
            self.culled.signature = Some(self.device.draw_indexed_signature(ARGS_BYTES)?);
        }
        let b = self.culled.buffers.as_ref().expect("made above");
        let (sorted, table, rw) =
            ((b.sorted.id, b.sorted.read), (b.table.id, b.table.read), b.rw.each_ref().map(|t| (t.id, t.write)));
        if self.instances.culling.stale {
            let c = &self.instances.culling;
            for (id, bytes) in
                [(sorted.0, culling::words(&c.sorted)), (table.0, culling::words(c.table.as_flattened()))]
            {
                if bytes.is_empty() {
                    continue;
                }
                let written = self.ring.write(&self.device, &mut self.frames, bytes, 16)?;
                self.states.need(&self.frames.list, &[(id, Use::CopyTarget)]);
                self.frames.list.copy_buffer(self.states.get(id), 0, self.ring.buffer(), written.offset, written.bytes);
            }
            // What each object showed last frame (occlusion's bits) starts as nothing.
            let bits = rw[4].0;
            let zeros = self.ring.write_with::<u32>(&self.device, &mut self.frames, n.max(1), |z| z.fill(0))?;
            self.states.need(&self.frames.list, &[(bits, Use::CopyTarget)]);
            self.frames.list.copy_buffer(self.states.get(bits), 0, self.ring.buffer(), zeros.offset, zeros.bytes);
            self.instances.culling.stale = false;
        }
        let blocks = n.div_ceil(BLOCK).max(1);
        let mut constants = culling::constants(&against, n, blocks, g);
        // Occlusion's stage, if the pane culls with it (`occlusion.rs`).
        let occlusion = culling::with_occlusion(&mut constants, self.occl.plan.pane).is_some();
        self.bind_pyramid(occlusion);
        let at = self.ring.constants(&self.device, &mut self.frames, &constants)?;
        let mut accesses = [(sorted.0, Use::ShaderRead); 7];
        accesses[1] = (table.0, Use::ShaderRead);
        for (k, (id, _)) in rw.iter().enumerate() {
            accesses[2 + k] = (*id, Use::Storage);
        }
        self.states.need(&self.frames.list, &accesses);
        self.binds.srv(&self.descriptors, culling::SORTED_SLOT as usize, sorted.1);
        self.binds.srv(&self.descriptors, culling::SORTED_SLOT as usize + 1, table.1);
        for (k, (_, view)) in rw.iter().enumerate() {
            self.binds.uav(&self.descriptors, k, *view);
        }
        self.flush_compute()?;
        self.frames.list.compute_constants(culling::CONSTANTS_SLOT, at);
        let groups_of = |items: usize, size: usize| items.div_ceil(size).max(1) as u32;
        let passes = [
            ("cs_cull_mark", blocks as u32),
            ("cs_cull_blocks", PASSES as u32),
            ("cs_cull_write", blocks as u32),
            ("cs_cull_args", groups_of(PASSES * g, 64)),
        ];
        for (k, (entry, groups)) in passes.into_iter().enumerate() {
            if k > 0 {
                // Each pass reads what the one before wrote.
                self.states.need(&self.frames.list, &accesses[2..]);
            }
            let pso = self.pipes.compute(&self.device, entry)?;
            self.frames.list.pipeline(pso);
            self.frames.list.dispatch(groups, 1, 1);
        }
        for k in 0..rw.len() {
            self.binds.uav(&self.descriptors, k, None);
        }
        self.binds.srv(&self.descriptors, culling::SORTED_SLOT as usize, None);
        self.binds.srv(&self.descriptors, culling::SORTED_SLOT as usize + 1, None);
        self.bind_pyramid(false);
        self.states.need(&self.frames.list, &[(rw[2].0, Use::Vertices), (rw[3].0, Use::Indirect)]);
        Ok(())
    }

    /// Every buffer the culling passes use, for `objects` objects and `groups` groups.
    fn cull_buffers(&mut self, objects: usize, groups: usize) -> Result<Buffers, String> {
        let blocks = objects.div_ceil(BLOCK) + 1;
        let into = (&mut self.states, &mut self.descriptors);
        let read =
            |format, count: usize, element| Shape { format, element, count: count as u64, read: true, write: false };
        let rw =
            |count: usize| Shape { format: FORMAT_R32_UINT, element: 4, count: count as u64, read: false, write: true };
        let (device, (states, d)) = (&self.device, into);
        let mut make = |shape: Shape, state| Typed::new(device, (&mut *states, &mut *d), shape, state);
        let sorted = make(read(FORMAT_R32_UINT, objects, 4), STATE_COPY_DEST)?;
        let table = make(read(FORMAT_R32G32B32A32_UINT, groups, 16), STATE_COPY_DEST)?;
        let uav = STATE_UNORDERED_ACCESS;
        let rw = [
            make(rw(PASSES * objects), uav)?,
            make(rw(PASSES * blocks), uav)?,
            make(rw(PASSES * objects), uav)?,
            make(rw(PASSES * groups * 5), uav)?,
            make(rw(objects), uav)?,
        ];
        Ok(Buffers { objects, groups, sorted, table, rw })
    }

    /// Gives back the culling buffers (the renderer is going away or starting over).
    pub(super) fn release_culling(&mut self) {
        if let Some(old) = self.culled.take() {
            for t in [old.sorted, old.table].into_iter().chain(old.rw) {
                t.release(&mut self.states, &mut self.descriptors, &mut self.frames);
            }
        }
    }
}
