//! Alpha cutout on Vulkan, as `gpu12/cutout.rs` does it: the depth-only
//! passes (sun zones, spot tiles, the prepass) draw their cutout groups
//! through the alpha-testing pipelines (`Pso::SunZoneCut`, `SpotTileCut`,
//! `PrepassCut`), with the images, their sizes, the material table and the
//! sampler bound first (the sampler is part of every pipeline's set layout);
//! the lit pass and debug views pick `TexturedCut`, `TexturedCutEqual`,
//! `DebugCut` or `DebugCutEqual` (`frame.rs`). The pipelines are made the first
//! time a cutout is drawn, so a scene without one makes none.

use super::binds::View;
use super::frame::{PaneInstances, IMAGES_B};
use super::pipelines::Pso;
use super::VulkanRenderer;
use crate::gpu::instances::Batch;
use crate::sys::vulkan::*;

/// Which pass's draws [`VulkanRenderer::draw_depth`] makes.
#[derive(Clone, Copy)]
pub(super) enum DepthList {
    /// A sun zone's casters.
    Zone(usize),
    /// The spot tiles' casters.
    Spots,
    /// The scene's objects (the depth prepass).
    Scene,
}

impl VulkanRenderer {
    fn depth_list(&self, l: DepthList) -> &[Batch] {
        match l {
            DepthList::Zone(z) => &self.instances.shadow[z],
            DepthList::Spots => &self.instances.spot,
            DepthList::Scene => &self.instances.scene,
        }
    }

    /// Binds what an alpha test reads: the images, their sizes and the material table.
    fn bind_cut_views(&mut self) {
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        for g in 0..16 {
            let views = self.images.group_views(g);
            self.binds.srv(super::images::FIRST_SLOT + g, views.map_or(View::None, |v| read(v.0)));
        }
        let (rows, dfg) = self.tables.as_ref().expect("made with the renderer").views();
        self.binds.srv(super::tables::SLOT, rows.map_or(View::None, View::Texel));
        self.binds.srv(super::tables::SLOT + 1, View::Texel(dfg));
        self.binds.cbv(IMAGES_B, self.images.sizes());
    }

    /// Draws list `l` depth only (its target and viewport set): plain groups through
    /// `plain`, cutouts through `cut`.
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
                }
                self.pso(pso)?;
                current = Some(pso);
            }
            self.draw_batch(instances, &b)?;
        }
        Ok(())
    }
}
