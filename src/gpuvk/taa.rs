//! Temporal anti-aliasing on Vulkan, as `gpu12/taa.rs` does it (the method:
//! `render::taa`): per pane, two RGBA16F history targets the size of the
//! window, used in turn; `ps_taa_resolve` (light t0, history t1, depth t2,
//! constants b9) into the other one, then `ps_taa_sharpen` back into the
//! light. The targets are made the first time a pane is temporal and again
//! at a new window size (the history then starts again); the old ones are
//! retired, destroyed once the card is past them. Both targets are in the
//! state table, so each pass's declaration gives the barrier between one
//! frame's last read of a history and the next frame's write into it.

use super::binds::{Constants, View};
use super::frame::LIGHT_SLOT;
use super::pipelines::{Pso, LIGHT_FORMAT};
use super::record::Attach;
use super::targets::{image, Target};
use super::VulkanRenderer;
use crate::camera::Camera;
use crate::gpu::taa::{TaaConstants, SLOT};
use crate::gpu12::usage::passes::Target as Role;
use crate::gpu12::usage::Use;
use crate::render::taa::{History, Plan};
use crate::sys::vulkan::*;

/// One pane: its history, its two targets and their size, and which holds the frames before.
#[derive(Default)]
pub struct PaneTaa {
    history: History,
    targets: Option<([Target; 2], (u32, u32))>,
    current: usize,
}

impl PaneTaa {
    /// At the start of a frame (`History::begin_frame`).
    pub(super) fn begin_frame(&mut self, another_scene: bool) {
        self.history.begin_frame(another_scene);
    }

    /// Hands the targets back (the renderer is going).
    pub(super) fn release(&mut self, states: &mut super::states::States, gpu: &mut super::context::Gpu) {
        if let Some((old, _)) = self.targets.take() {
            old.into_iter().for_each(|t| states.remove(t.id, gpu));
        }
    }
}

impl VulkanRenderer {
    /// Lets go of the histories of panes past the first `panes`: a pane that is gone keeps
    /// no targets (they are retired, destroyed once the card is past this frame).
    pub(super) fn trim_taa(&mut self, panes: usize) {
        while self.taa.len() > panes {
            if let Some(mut gone) = self.taa.pop() {
                gone.release(&mut self.states, &mut self.gpu);
            }
        }
    }

    /// Frames blended into pane `index`'s history since it last started again (0 without one).
    pub fn taa_frames(&self, index: usize) -> u64 {
        self.taa.get(index).map_or(0, |p| p.history.frames())
    }

    /// Pane `index`'s plan for this frame of `camera` (without jitter) on a
    /// `size` pane; makes its targets, starting the history again if new.
    pub(super) fn taa_plan(&mut self, index: usize, camera: &Camera, size: (usize, usize)) -> Result<Plan, String> {
        let window = (self.width() as u32, self.height() as u32);
        if self.taa.len() <= index {
            self.taa.resize_with(index + 1, Default::default);
        }
        let pane = &mut self.taa[index];
        if !pane.targets.as_ref().is_some_and(|t| t.1 == window) {
            pane.release(&mut self.states, &mut self.gpu);
            let usage = IMAGE_COLOR_ATTACHMENT | IMAGE_SAMPLED;
            let first = image(&mut self.gpu, &mut self.states, window, LIGHT_FORMAT, usage)?;
            let second = image(&mut self.gpu, &mut self.states, window, LIGHT_FORMAT, usage)
                .inspect_err(|_| self.states.remove(first.id, &mut self.gpu))?;
            pane.targets = Some(([first, second], window));
            pane.current = 0;
            pane.history.reset();
        }
        Ok(pane.history.plan(camera, size))
    }

    /// Pane `index`'s resolve and sharpen over `area`: the light into the
    /// history, the sharpened history into the light.
    pub(super) fn taa_resolve(&mut self, index: usize, plan: &Plan, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        let constants = self.ring.constants(&mut self.gpu, &TaaConstants::new(plan, area))?;
        let pane = &self.taa[index];
        let (targets, _) = pane.targets.as_ref().expect("made by taa_plan");
        let (old, new) = (targets[pane.current], targets[1 - pane.current]);
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        // Resolve: the light (t0), the history (t1) and the depth (t2) into the other history.
        self.declare(&[(Role::Light, Use::ShaderRead), (Role::Depth, Use::DepthRead)], false, false)?;
        self.need(&[(old.id, Use::ShaderRead), (new.id, Use::ColorTarget)])?;
        let t = self.targets_ref();
        let (light, depth) = (t.light, t.depth);
        self.targets(Some(Attach { id: new.id, view: new.view, clear: None }), None, false)?;
        self.viewport(x, y, w, h)?;
        self.binds.cbv(SLOT as usize, Some(Constants::ring(constants)));
        self.binds.srv(0, read(light.view));
        self.binds.srv(LIGHT_SLOT, read(old.view));
        self.binds.srv(2, View::Image(depth.view, LAYOUT_DEPTH_READ_ONLY));
        self.pso(Pso::TaaResolve)?;
        self.draw(3, 1, 0, 0)?;
        // Sharpen: the new history (t1) back into the light.
        self.binds.srv(0, View::None);
        self.binds.srv(2, View::None);
        self.declare(&[(Role::Light, Use::ColorTarget)], false, false)?;
        self.need(&[(new.id, Use::ShaderRead)])?;
        self.targets(Some(Attach { id: light.id, view: light.view, clear: None }), None, false)?;
        self.viewport(x, y, w, h)?;
        self.binds.srv(LIGHT_SLOT, read(new.view));
        self.pso(Pso::TaaSharpen)?;
        self.draw(3, 1, 0, 0)?;
        self.binds.srv(LIGHT_SLOT, View::None);
        let pane = &mut self.taa[index];
        pane.current = 1 - pane.current;
        pane.history.advance();
        Ok(())
    }
}
