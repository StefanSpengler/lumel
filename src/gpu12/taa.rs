//! Temporal anti-aliasing on Direct3D 12, as `gpu::taa` does it (the method:
//! `render::taa`): per pane, two RGBA16F history targets the size of the
//! window, used in turn; `ps_taa_resolve` (light t0, history t1, depth t2,
//! constants b9) into the other one, then `ps_taa_sharpen` back into the
//! light. The targets are made the first time a pane is temporal and again
//! at a new window size (the history then starts again); the old ones are
//! released once the card is past them.

use super::frame::LIGHT_SLOT;
use super::pipelines::{Pso, LIGHT_FORMAT};
use super::targets::{color, Target};
use super::usage::passes::Target as Role;
use super::usage::Use;
use super::D3d12Renderer;
use crate::camera::Camera;
use crate::gpu::taa::{TaaConstants, SLOT};
use crate::render::taa::{History, Plan};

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
}

impl D3d12Renderer {
    /// Lets go of the histories of panes past the first `panes`: a pane that is gone keeps
    /// no targets (their views go back, the textures are retired with the frame's fence).
    pub(super) fn trim_taa(&mut self, panes: usize) {
        while self.taa.len() > panes {
            let Some(mut gone) = self.taa.pop() else { break };
            if let Some((old, _)) = gone.targets.take() {
                for t in old {
                    self.descriptors.rtvs.give(t.draw);
                    self.descriptors.views.give(t.read);
                    self.states.remove(t.id, &mut self.frames);
                }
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
            if let Some((old, _)) = pane.targets.take() {
                for t in old {
                    self.descriptors.rtvs.give(t.draw);
                    self.descriptors.views.give(t.read);
                    self.states.remove(t.id, &mut self.frames);
                }
            }
            let (device, s, d) = (&self.device, &mut self.states, &mut self.descriptors);
            let first = color(device, s, d, window, (LIGHT_FORMAT, 0))?;
            let second = color(device, s, d, window, (LIGHT_FORMAT, 0))?;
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
        let constants = self.ring.constants(&self.device, &mut self.frames, &TaaConstants::new(plan, area))?;
        let pane = &self.taa[index];
        let (targets, _) = pane.targets.as_ref().expect("made by taa_plan");
        let (old, new) = (&targets[pane.current], &targets[1 - pane.current]);
        let (old_id, old_read, new_id, new_draw, new_read) = (old.id, old.read, new.id, new.draw, new.read);
        // Resolve: the light (t0), the history (t1) and the depth (t2) into the other history.
        self.declare(&[(Role::Light, Use::ShaderRead), (Role::Depth, Use::DepthRead)], false, false);
        self.states.need(&self.frames.list, &[(old_id, Use::ShaderRead), (new_id, Use::ColorTarget)]);
        let t = self.targets();
        let (light_read, depth_read) = (t.light.read, t.depth.read);
        let list = &self.frames.list;
        list.render_targets(&[new_draw], None);
        list.viewport(x, y, w, h);
        list.graphics_constants(SLOT, constants);
        self.binds.srv(&self.descriptors, 0, Some(light_read));
        self.binds.srv(&self.descriptors, LIGHT_SLOT, Some(old_read));
        self.binds.srv(&self.descriptors, 2, Some(depth_read));
        self.flush()?;
        self.pso(Pso::TaaResolve)?;
        self.frames.list.draw(3, 1, 0, 0);
        // Sharpen: the new history (t1) back into the light.
        self.binds.srv(&self.descriptors, 0, None);
        self.binds.srv(&self.descriptors, 2, None);
        self.declare(&[(Role::Light, Use::ColorTarget)], false, false);
        self.states.need(&self.frames.list, &[(new_id, Use::ShaderRead)]);
        let light_draw = self.targets().light.draw;
        self.frames.list.render_targets(&[light_draw], None);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, Some(new_read));
        self.flush()?;
        self.pso(Pso::TaaSharpen)?;
        self.frames.list.draw(3, 1, 0, 0);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, None);
        let pane = &mut self.taa[index];
        pane.current = 1 - pane.current;
        pane.history.advance();
        Ok(())
    }
}
