//! Occlusion's steps in a pane's frame (the order and why: `occlusion.rs`):
//! planning the pane before its culling, the early list's depth and the
//! late run after the sun's zones, the probe after the opaque objects, and
//! the numbers read back for tests and measuring.

use super::{read, Pane, Stage, MAX_PANES, PROBE, RING};
use crate::gpu::culling::{self, Against};
use crate::gpu::GpuRenderer;

impl GpuRenderer {
    /// Before pane `index`'s culling (`first`: the frame's first pane):
    /// occlusion's first stage if the scene wants it, in a lit view with
    /// culling on, and it pays or this is a probe frame; else none.
    /// `area` is the pane's x, y, width, height in pixels.
    pub(in crate::gpu) fn occlusion_plan(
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
        let targets = (self.scene_targets.width, self.scene_targets.height);
        let o = &mut self.instances.culling.occlusion;
        o.pane = None;
        if !wanted {
            return Ok(());
        }
        o.ready(&self.device, targets)?;
        if first {
            o.begin(&self.ctx)?;
        }
        let stage = match (o.on[index], o.frame % PROBE == 1) {
            (true, _) => Stage::Early,
            (false, true) => Stage::Probe,
            (false, false) => return Ok(()),
        };
        let p = o.pyramid.as_ref().expect("made by ready");
        o.pane = Some(Pane {
            index: index as u32,
            stage,
            view_proj: crate::gpu::constants::flat(view_proj),
            area: area.map(|v| v as f32),
            size: [p.level0.0, p.level0.1, p.levels, index as u32],
        });
        Ok(())
    }

    /// After the sun's zones (steps 2 and 3 of the module notes): the early
    /// list's depth over `area`, its pyramid, and the culling again for the
    /// scene alone. Forgets the pane unless it was culled on the card (a
    /// probe goes on to [`GpuRenderer::occlusion_after`]).
    pub(in crate::gpu) fn occlusion_early(&mut self, area: [u32; 4], against: Against) -> Result<(), String> {
        let card = self.instances.scene.first().is_some_and(|b| b.indirect.is_some());
        let pane = self.instances.culling.occlusion.pane.filter(|_| card);
        let Some(pane) = pane.filter(|p| p.stage == Stage::Early) else {
            self.instances.culling.occlusion.pane = pane;
            return Ok(());
        };
        // The early list's draws: each group's arguments in the early pass.
        let culling = &self.instances.culling;
        let shift = culling.args_offset(culling::EARLY, 0);
        let [x, y, w, h] = area;
        let (ctx, depth) = (&self.ctx, &self.scene_targets.depth);
        ctx.render_targets(&[], Some(depth));
        ctx.clear_depth(depth, 1.0);
        ctx.viewport_at(x, y, w, h);
        ctx.rasterizer_state(&self.pipe.cull_back);
        ctx.depth_state(&self.pipe.depth_write);
        let vs = culling.occlusion.vs_depth.as_ref().expect("made by occlusion_plan");
        ctx.vs_shader(vs);
        ctx.ps_shader(None);
        // Cutouts through their alpha test: their holes must not hide what is behind them.
        let cut = (&self.pipe.vs_textured, &self.pipe.cut.ps_depth);
        self.draw_depth_shifted(&self.instances.scene, shift, vs, cut);
        ctx.render_targets(&[], None);
        culling.occlusion.build(ctx, &self.scene_targets.depth_texture)?;
        self.occlusion_late(pane, against)
    }

    /// After the scene's opaque objects, on a probe frame: the pyramid of the
    /// frame's whole depth and the late run against it, which counts and
    /// keeps what showed. Unbinds the targets (the tone map binds its own).
    pub(in crate::gpu) fn occlusion_after(&mut self, against: Against) -> Result<(), String> {
        let Some(pane) = self.instances.culling.occlusion.pane.take() else { return Ok(()) };
        self.ctx.render_targets(&[], None);
        self.instances.culling.occlusion.build(&self.ctx, &self.scene_targets.depth_texture)?;
        self.occlusion_late(pane, against)
    }

    /// The late run of the culling passes against the built pyramid, and its counts kept.
    fn occlusion_late(&mut self, pane: Pane, against: Against) -> Result<(), String> {
        let culling = &mut self.instances.culling;
        culling.occlusion.pane = Some(Pane { stage: Stage::Late, ..pane });
        let rows = self.instances.objects.view().expect("made by prepare");
        culling.run(&self.device, &self.ctx, rows, against)?;
        culling.keep_counts(&self.ctx);
        culling.occlusion.pane = None;
        Ok(())
    }

    /// Occlusion's newest numbers for pane `pane`, read back now: the objects
    /// the last scene pass drew from its groups (the last pane's), and the
    /// last counts; `None` before any. Waits for the card; for tests and measuring.
    pub fn occlusion_counts(&self, pane: usize) -> Result<Option<OcclusionCounts>, String> {
        let culling = &self.instances.culling;
        let o = &culling.occlusion;
        let newest = (0..RING as u64)
            .filter_map(|back| o.frame.checked_sub(back))
            .filter_map(|f| o.ring.get(f as usize % RING).filter(|s| s.frame == f && s.counted[pane]))
            .next();
        let Some(slot) = newest else { return Ok(None) };
        let (shown, hidden) = read(&self.ctx, &slot.buffer)?[pane];
        let drawn = culling.drawn(&self.device, &self.ctx)?;
        Ok(Some(OcclusionCounts { drawn, shown, hidden, on: o.on[pane], total: culling.sorted.len() as u32 }))
    }
}

/// What [`GpuRenderer::occlusion_counts`] reads back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OcclusionCounts {
    /// Objects the last scene pass drew from its groups.
    pub drawn: u32,
    /// Objects in view the last count found showing.
    pub shown: u32,
    /// Objects in view it found hidden.
    pub hidden: u32,
    /// On for the coming frames.
    pub on: bool,
    /// Objects in groups (everything but see-through ones).
    pub total: u32,
}
