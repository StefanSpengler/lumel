//! Occlusion culling on Direct3D 12, as `gpu::occlusion` does it on 11 (the
//! why and the two phases are in its notes; the choices are the shared
//! `gpu::occlusion::plan`). Per pane while it pays: the culling passes list
//! the early list too (mode bit 4), its depth is drawn alone through
//! `ExecuteIndirect` at the early pass's arguments, `cs_occl_hiz` builds the
//! pyramid from that depth (t26, moved to a shader-readable state first)
//! into one buffer of floats (u0, five levels a dispatch with a UAV barrier
//! between), and the passes run again for the scene alone against it (mode
//! bit 8, the pyramid at t25). On a probe frame the pyramid is the frame's
//! whole depth after the opaque objects. Each late run's two totals go into
//! a read-back ring of [`RING`] slots; a slot is read [`RING`] - 1 frames
//! later, after its frame's fence, so the same frames make the same choices.

use super::buffers::{Shape, Typed};
use super::frame::{PaneInstances, FRAME_B};
use super::pipelines::{Pso, SRV_TABLE, UAV_TABLE};
use super::usage::{passes, Use};
use super::D3d12Renderer;
use crate::gpu::culling::{self, Against, ARGS_BYTES, EARLY};
use crate::gpu::instances::Batch;
use crate::gpu::occlusion::plan::{shape, steps, Counts, Plan, Step};
use crate::gpu::occlusion::{Stage, DEPTH_SLOT, LEVELS_SLOT, MAX_PANES, PYRAMID_SLOT, RING, STEP_SLOT};
use crate::gpu::OcclusionCounts;
use crate::sys::d3d11::FORMAT_R32_FLOAT;
use crate::sys::d3d12::*;

/// Bytes of one read-back slot: (shown, hidden) per pane.
const SLOT_BYTES: u64 = (MAX_PANES * 8) as u64;

#[derive(Default)]
pub struct Occlusion {
    pub plan: Plan,
    /// The pyramid and the targets' size it was made for.
    pyramid: Option<(Typed, (u32, u32))>,
    /// Its dispatches' constants and groups, worked out once per size (a frame allocates nothing).
    steps: Vec<(Step, (u32, u32))>,
    /// The read-back ring, and the fence value each slot's copies signal.
    readback: Option<Resource>,
    done_at: [u64; RING],
}

impl Occlusion {
    /// The pyramid's shader view while a pane culls against it.
    pub fn pyramid(&self) -> Option<CpuHandle> {
        self.pyramid.as_ref().and_then(|p| p.0.read)
    }
}

impl D3d12Renderer {
    /// Before pane `index`'s culling (`first`: the frame's first pane): occlusion's first
    /// stage if the scene wants it, in a lit view with culling on, and it pays or this is a
    /// probe frame; else none. `area` is the pane's x, y, width, height in pixels.
    pub(super) fn occlusion_plan(
        &mut self,
        scene: &crate::scene::Scene,
        (index, first): (usize, bool),
        view_proj: &crate::math::Mat4,
        area: [u32; 4],
    ) -> Result<(), String> {
        let wanted = scene.env.occlusion_culling
            && self.settings.view == crate::render::View::Lit
            && self.cull
            && index < MAX_PANES;
        self.occl.plan.pane = None;
        if !wanted {
            return Ok(());
        }
        let targets = (self.width() as u32, self.height() as u32);
        self.occlusion_ready(targets)?;
        if first {
            let (frames, device, o) = (&self.frames, &self.device, &mut self.occl);
            let (readback, done_at) = (o.readback.as_ref().expect("made by occlusion_ready"), o.done_at);
            o.plan.begin(|s| {
                frames.wait_for(device, done_at[s])?;
                read(readback, s)
            })?;
        }
        let Some(stage) = self.occl.plan.stage(index) else { return Ok(()) };
        self.occl.plan.pane = Some(Plan::pane(index, stage, view_proj, area, targets));
        Ok(())
    }

    /// The pyramid at the targets' size (the old one goes first) and the read-back ring.
    fn occlusion_ready(&mut self, targets: (u32, u32)) -> Result<(), String> {
        if !matches!(&self.occl.pyramid, Some((_, t)) if *t == targets) {
            if let Some((old, _)) = self.occl.pyramid.take() {
                old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
            }
            let (_, _, texels) = shape(targets);
            let s = Shape { format: FORMAT_R32_FLOAT, element: 4, count: texels as u64, read: true, write: true };
            let into = (&mut self.states, &mut self.descriptors);
            self.occl.pyramid = Some((Typed::new(&self.device, into, s, STATE_UNORDERED_ACCESS)?, targets));
            self.occl.steps = steps(targets);
        }
        if self.occl.readback.is_none() {
            let desc = ResourceDesc::buffer(SLOT_BYTES * RING as u64, 0);
            self.occl.readback = Some(self.device.resource(HEAP_READBACK, &desc, STATE_COPY_DEST, None)?);
        }
        Ok(())
    }

    /// After the sun's zones: the early list's depth over `area`, its pyramid, and the
    /// culling again for the scene alone. Forgets the pane unless it was culled on the
    /// card (a probe goes on to [`D3d12Renderer::occlusion_after`]).
    pub(super) fn occlusion_early(
        &mut self,
        (area, frame_at): ([u32; 4], u64),
        against: Against,
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let pane = self.occl.plan.pane.filter(|_| instances.culled.is_some());
        let Some(pane) = pane.filter(|p| p.stage == Stage::Early) else {
            self.occl.plan.pane = pane;
            return Ok(());
        };
        // The early list's draws: each group's arguments in the early pass.
        let shift = self.instances.culling.args_offset(EARLY, 0);
        let [x, y, w, h] = area;
        self.declare(passes::PREPASS, false, false);
        let depth = self.targets().depth.draw;
        let list = &self.frames.list;
        list.render_targets(&[], Some(depth));
        list.clear_depth(depth, 1.0);
        list.viewport(x, y, w, h);
        list.graphics_constants(FRAME_B, frame_at);
        list.topology(4);
        self.flush()?;
        self.pso(Pso::Prepass)?;
        for i in 0..self.instances.scene.len() {
            let b = self.instances.scene[i];
            self.draw_batch(instances, &Batch { indirect: b.indirect.map(|o| o + shift), ..b });
        }
        self.build_pyramid()?;
        self.occlusion_late(pane, against)
    }

    /// After the scene's opaque objects, on a probe frame: the pyramid of the frame's
    /// whole depth and the late run against it, which counts and keeps what showed.
    pub(super) fn occlusion_after(&mut self, against: Against) -> Result<(), String> {
        let Some(pane) = self.occl.plan.pane.take() else { return Ok(()) };
        self.build_pyramid()?;
        self.occlusion_late(pane, against)
    }

    /// The late run of the culling passes against the built pyramid, and its counts kept.
    fn occlusion_late(&mut self, pane: crate::gpu::occlusion::Pane, against: Against) -> Result<(), String> {
        self.occl.plan.pane = Some(crate::gpu::occlusion::Pane { stage: Stage::Late, ..pane });
        self.cull_on_card(against)?;
        let sums = self.culled.sums();
        if let (Some(sums), Some(slot)) = (sums, self.occl.plan.keep(pane.index)) {
            let at = culling::count_offsets(self.instances.culling.sorted.len());
            self.states.need(&self.frames.list, &[(sums, Use::CopySource)]);
            let readback = self.occl.readback.as_ref().expect("made by occlusion_ready");
            let to = slot as u64 * SLOT_BYTES + pane.index as u64 * 8;
            for (k, from) in at.into_iter().enumerate() {
                self.frames.list.copy_buffer(readback, to + k as u64 * 4, self.states.get(sums), from as u64, 4);
            }
            self.occl.done_at[slot] = self.frames.pending_value();
        }
        self.occl.plan.pane = None;
        Ok(())
    }

    /// `cs_occl_hiz` over the scene's depth, up to five levels a dispatch.
    fn build_pyramid(&mut self) -> Result<(), String> {
        let Some((pyramid, _)) = self.occl.pyramid.as_ref() else { return Ok(()) };
        let (id, write) = (pyramid.id, pyramid.write);
        let depth = (self.targets().depth.id, self.targets().depth.read);
        self.frames.list.render_targets(&[], None);
        self.states.need(&self.frames.list, &[(depth.0, Use::DepthRead), (id, Use::Storage)]);
        self.binds.srv(&self.descriptors, DEPTH_SLOT as usize, Some(depth.1));
        self.binds.uav(&self.descriptors, LEVELS_SLOT as usize, write);
        let (srv, uav) = self.binds.tables(&self.device, &mut self.descriptors)?;
        self.frames.list.compute_table(SRV_TABLE, srv);
        self.frames.list.compute_table(UAV_TABLE, uav);
        let pso = self.pipes.compute(&self.device, "cs_occl_hiz")?;
        self.frames.list.pipeline(pso);
        for k in 0..self.occl.steps.len() {
            let (step, groups) = self.occl.steps[k];
            if k > 0 {
                // Each dispatch reads the levels the one before wrote.
                self.states.need(&self.frames.list, &[(id, Use::Storage)]);
            }
            let at = self.ring.constants(&self.device, &mut self.frames, &step)?;
            self.frames.list.compute_constants(STEP_SLOT, at);
            self.frames.list.dispatch(groups.0, groups.1, 1);
        }
        self.binds.srv(&self.descriptors, DEPTH_SLOT as usize, None);
        self.binds.uav(&self.descriptors, LEVELS_SLOT as usize, None);
        self.states.need(&self.frames.list, &[(id, Use::ShaderRead)]);
        Ok(())
    }

    /// Binds the pyramid at t25 for a culling run that tests against it (unbinds otherwise).
    pub(super) fn bind_pyramid(&mut self, on: bool) {
        let view = self.occl.pyramid().filter(|_| on);
        if let (Some((p, _)), true) = (&self.occl.pyramid, on) {
            self.states.need(&self.frames.list, &[(p.id, Use::ShaderRead)]);
        }
        self.binds.srv(&self.descriptors, PYRAMID_SLOT as usize, view);
    }

    /// Occlusion's newest numbers for pane `pane`, as `GpuRenderer::occlusion_counts`:
    /// the objects the last scene pass drew from its groups (the last pane's) and the last
    /// counts; `None` before any. Waits for the card; for tests and measuring.
    pub fn occlusion_counts(&mut self, pane: usize) -> Result<Option<OcclusionCounts>, String> {
        let Some(slot) = self.occl.plan.newest(pane) else { return Ok(None) };
        self.finish()?;
        let (shown, hidden) = read(self.occl.readback.as_ref().expect("made with the counts"), slot)?[pane];
        let groups = self.instances.culling.groups.len();
        let drawn = match self.culled.lists() {
            Some((_, _, args)) => {
                let bytes = self.read_buffer(args, (groups * ARGS_BYTES as usize).max(4) as u64)?;
                bytes.chunks_exact(20).map(|a| u32::from_le_bytes([a[4], a[5], a[6], a[7]])).sum()
            }
            None => 0,
        };
        let (on, total) = (self.occl.plan.on[pane], self.instances.culling.sorted.len() as u32);
        Ok(Some(OcclusionCounts { drawn, shown, hidden, on, total }))
    }
}

/// The (shown, hidden) counts of every pane in read-back slot `slot` (its frame finished).
fn read(readback: &Resource, slot: usize) -> Result<Counts, String> {
    let data = readback.map(true)?;
    let mut n = [0u32; MAX_PANES * 2];
    // SAFETY: the buffer holds RING slots of MAX_PANES pairs of numbers.
    unsafe {
        std::ptr::copy_nonoverlapping(data.add(slot * SLOT_BYTES as usize).cast::<u32>(), n.as_mut_ptr(), n.len())
    };
    readback.unmap();
    Ok(std::array::from_fn(|p| (n[p * 2], n[p * 2 + 1])))
}
