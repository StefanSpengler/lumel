//! Culling on the card for big worlds, as `gpu12/culling.rs` (the same CPU
//! half and the same four passes): `cs_cull_mark`, `cs_cull_blocks`,
//! `cs_cull_write`, `cs_cull_args`, a barrier between them; then the packed
//! lists are the culled draws' instance stream and the arguments their
//! indirect draws (`vkCmdDrawIndexedIndirect`, one per group and pass: the
//! card writes Vulkan's five numbers in Direct3D's order, which is the same).

use super::binds::{Constants, View};
use super::buffers::{Shape, Typed};
use super::VulkanRenderer;
use crate::gpu::culling::{self, Against, BLOCK, PASSES};
use crate::gpu12::usage::{ResourceId, Use};
use crate::sys::vulkan::*;

/// The card's buffers, sized for `objects` objects and `groups` groups.
pub struct Buffers {
    objects: usize,
    groups: usize,
    sorted: Typed,
    table: Typed,
    /// Prefix, block sums, lists, arguments, bits: u0..u4.
    rw: [Typed; 5],
}

#[derive(Default)]
pub struct CardCulling {
    buffers: Option<Buffers>,
}

impl CardCulling {
    /// The packed lists (the culled draws' instance stream) and their size, and the arguments.
    pub fn lists(&self) -> Option<(ResourceId, u64, ResourceId)> {
        self.buffers.as_ref().map(|b| (b.rw[2].id, b.rw[2].bytes, b.rw[3].id))
    }
}

impl VulkanRenderer {
    /// Culls every grouped object on the card for one pane (the rows bound at t96).
    pub(super) fn cull_on_card(&mut self, against: Against) -> Result<(), String> {
        let (n, g) = (self.instances.culling.sorted.len(), self.instances.culling.groups.len());
        if !matches!(&self.culled.buffers, Some(b) if b.objects >= n.max(1) && b.groups >= g.max(1)) {
            self.release_culling();
            let (objects, groups) = (n.max(1).next_power_of_two().max(BLOCK), g.max(1).next_power_of_two());
            self.culled.buffers = Some(self.cull_buffers(objects, groups)?);
            self.instances.culling.stale = true;
        }
        let b = self.culled.buffers.as_ref().expect("made above");
        let (sorted, table, rw) = (b.sorted, b.table, b.rw);
        if self.instances.culling.stale {
            let c = &self.instances.culling;
            let uploads = [
                (sorted.id, culling::words(&c.sorted).to_vec()),
                (table.id, culling::words(c.table.as_flattened()).to_vec()),
            ];
            for (id, bytes) in uploads {
                if bytes.is_empty() {
                    continue;
                }
                let written = self.ring.write(&mut self.gpu, &bytes, 16)?;
                self.need(&[(id, Use::CopyTarget)])?;
                let to = self.states.buffer(id).handle;
                self.copy_buffer((to, 0), (written.buffer, written.offset), written.bytes)?;
            }
            self.instances.culling.stale = false;
        }
        let blocks = n.div_ceil(BLOCK).max(1);
        let constants = culling::constants(&against, n, blocks, g);
        let at = self.ring.constants(&mut self.gpu, &constants)?;
        let mut accesses = [(sorted.id, Use::ShaderRead); 7];
        accesses[1] = (table.id, Use::ShaderRead);
        for (k, t) in rw.iter().enumerate() {
            accesses[2 + k] = (t.id, Use::Storage);
        }
        self.need(&accesses)?;
        self.binds.srv(culling::SORTED_SLOT as usize, View::Texel(sorted.view));
        self.binds.srv(culling::SORTED_SLOT as usize + 1, View::Texel(table.view));
        for (k, t) in rw.iter().enumerate() {
            self.binds.uav(k, View::Texel(t.view));
        }
        self.binds.cbv(culling::CONSTANTS_SLOT as usize, Some(Constants::ring(at)));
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
                self.need(&accesses[2..])?;
            }
            self.compute(entry)?;
            self.dispatch(groups, 1, 1)?;
        }
        for k in 0..rw.len() {
            self.binds.uav(k, View::None);
        }
        self.binds.srv(culling::SORTED_SLOT as usize, View::None);
        self.binds.srv(culling::SORTED_SLOT as usize + 1, View::None);
        self.need(&[(rw[2].id, Use::Vertices), (rw[3].id, Use::Indirect)])
    }

    /// Every buffer the culling passes use, for `objects` objects and `groups` groups.
    fn cull_buffers(&mut self, objects: usize, groups: usize) -> Result<Buffers, String> {
        let blocks = objects.div_ceil(BLOCK) + 1;
        let read =
            |format, count: usize, element| Shape { format, element, count: count as u64, write: false, draws: false };
        let rw =
            |count: usize| Shape { format: FORMAT_R32_UINT, element: 4, count: count as u64, write: true, draws: true };
        let shapes = [
            read(FORMAT_R32_UINT, objects, 4),
            read(FORMAT_R32G32B32A32_UINT, groups, 16),
            rw(PASSES * objects),
            rw(PASSES * blocks),
            rw(PASSES * objects),
            rw(PASSES * groups * 5),
            rw(objects),
        ];
        let mut made = Vec::with_capacity(shapes.len());
        for s in shapes {
            match Typed::new(&mut self.gpu, &mut self.states, s) {
                Ok(t) => made.push(t),
                Err(e) => {
                    made.into_iter().for_each(|t| t.release(&mut self.states, &mut self.gpu));
                    return Err(e);
                }
            }
        }
        Ok(Buffers {
            objects,
            groups,
            sorted: made[0],
            table: made[1],
            rw: [made[2], made[3], made[4], made[5], made[6]],
        })
    }

    /// Retires the culling buffers.
    pub(super) fn release_culling(&mut self) {
        if let Some(old) = self.culled.buffers.take() {
            for t in [old.sorted, old.table].into_iter().chain(old.rw) {
                t.release(&mut self.states, &mut self.gpu);
            }
        }
    }
}
