//! Alpha cutout on Direct3D 12, as `gpu::cutout` does it on Direct3D 11:
//! the depth-only passes (sun zones, spot tiles, the prepass) draw their
//! cutout groups through the alpha-testing pipelines (`Pso::SunZoneCut`,
//! `SpotTileCut`, `PrepassCut`), with the images and the material table
//! bound first; the lit pass and debug views pick `TexturedCut`,
//! `TexturedCutEqual` or `DebugCut` (`frame.rs`). The pipelines are made the
//! first time a cutout is drawn, so a scene without one makes none.

use super::frame::{PaneInstances, IMAGES_B};
use super::pipelines::Pso;
use super::D3d12Renderer;
use crate::gpu::instances::Batch;

/// Which pass's draws [`D3d12Renderer::draw_depth`] makes.
#[derive(Clone, Copy)]
pub(super) enum DepthList {
    /// A sun zone's casters.
    Zone(usize),
    /// The spot tiles' casters.
    Spots,
    /// The scene's objects (the depth prepass).
    Scene,
}

impl D3d12Renderer {
    fn depth_list(&self, l: DepthList) -> &[Batch] {
        match l {
            DepthList::Zone(z) => &self.instances.shadow[z],
            DepthList::Spots => &self.instances.spot,
            DepthList::Scene => &self.instances.scene,
        }
    }

    /// Binds what an alpha test reads: the images, their sizes and the material table.
    pub(super) fn bind_cut_views(&mut self) {
        let d = &self.descriptors;
        let b = &mut self.binds;
        for g in 0..16 {
            b.srv(d, super::images::FIRST_SLOT + g, self.images.group_views(g).map(|v| v.0));
        }
        let (rows, dfg) = self.tables.views();
        b.srv(d, super::tables::SLOT, rows);
        b.srv(d, super::tables::SLOT + 1, Some(dfg));
        self.frames.list.graphics_constants(IMAGES_B, self.images.sizes());
    }

    /// Draws list `l` depth only (its target, viewport and tables set):
    /// plain groups through `plain`, cutouts through `cut`.
    pub(super) fn draw_depth(
        &mut self,
        l: DepthList,
        (plain, cut): (Pso, Pso),
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let mut current = None;
        for k in 0..self.depth_list(l).len() {
            let b = self.depth_list(l)[k];
            let pso = if b.cutout { cut } else { plain };
            if current != Some(pso) {
                if b.cutout {
                    self.bind_cut_views();
                    self.flush()?;
                }
                self.pso(pso)?;
                current = Some(pso);
            }
            self.draw_batch(instances, &b);
        }
        Ok(())
    }
}
