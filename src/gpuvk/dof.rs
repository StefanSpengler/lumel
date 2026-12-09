//! Depth of field on Vulkan, as `gpu12/dof.rs` does it (the method and the
//! CPU's same steps: `render::dof`). Five passes after temporal
//! anti-aliasing, before bloom and the tone map, with `gpu/dof.hlsl`'s
//! shaders and the same constants (b11): the focus distance once into one
//! texel, the setup into a half-resolution picture, its tiles, the gather
//! into the far and near layers (two targets at once), and the combine,
//! blended into the light as `light * a + rgb` so the light is never copied.
//! The half-resolution targets are the window's half, made the first time a
//! camera has depth of field and again at a new window size; every pane uses
//! them from their corner, one pane after another, each pass declaring what
//! it reads and writes so the next pane's passes wait for the last one's reads.

use super::binds::{Constants, View};
use super::pipelines::{Pso, FOCUS_FORMAT, LIGHT_FORMAT};
use super::record::Attach;
use super::targets::{image, Target};
use super::VulkanRenderer;
use crate::gpu12::dof::{DofConstants, FOCUS_SLOT, SLOT};
use crate::gpu12::usage::passes::Target as Role;
use crate::gpu12::usage::Use;
use crate::render::dof::{half_size, tile_size, Plan};
use crate::sys::vulkan::*;

/// The half-resolution targets for a window of `size`: setup, tiles, far and
/// near layers, and the one-texel focus distance.
pub struct DofTargets {
    size: (u32, u32),
    made: [Target; 5],
}

impl DofTargets {
    pub(super) fn release(self, states: &mut super::states::States, gpu: &mut super::context::Gpu) {
        self.made.into_iter().for_each(|t| states.remove(t.id, gpu));
    }
}

impl VulkanRenderer {
    /// Makes the targets for the window's size, if they aren't there.
    fn dof_targets(&mut self) -> Result<(), String> {
        let window = (self.width() as u32, self.height() as u32);
        if self.dof.as_ref().is_some_and(|d| d.size == window) {
            return Ok(());
        }
        if let Some(old) = self.dof.take() {
            old.release(&mut self.states, &mut self.gpu);
        }
        let half = half_size((window.0 as usize, window.1 as usize));
        let tiles = tile_size((window.0 as usize, window.1 as usize));
        let sizes = [
            ((half.0 as u32, half.1 as u32), LIGHT_FORMAT),
            ((tiles.0 as u32, tiles.1 as u32), LIGHT_FORMAT),
            ((half.0 as u32, half.1 as u32), LIGHT_FORMAT),
            ((half.0 as u32, half.1 as u32), LIGHT_FORMAT),
            ((1, 1), FOCUS_FORMAT),
        ];
        let usage = IMAGE_COLOR_ATTACHMENT | IMAGE_SAMPLED;
        let mut made = Vec::with_capacity(5);
        for (size, format) in sizes {
            match image(&mut self.gpu, &mut self.states, size, format, usage) {
                Ok(t) => made.push(t),
                Err(e) => {
                    made.into_iter().for_each(|t| self.states.remove(t.id, &mut self.gpu));
                    return Err(e);
                }
            }
        }
        let made = made.try_into().map_err(|_| "five targets")?;
        self.dof = Some(DofTargets { size: window, made });
        Ok(())
    }

    /// Depth of field of one pane over `area` (x, y, width, height), with `plan`.
    pub(super) fn dof(&mut self, plan: &Plan, area: [u32; 4]) -> Result<(), String> {
        self.dof_targets()?;
        let [x, y, w, h] = area;
        let constants = self.ring.constants(&mut self.gpu, &DofConstants::new(plan, area))?;
        let (hw, hh) = half_size((w as usize, h as usize));
        let (tw, th) = tile_size((w as usize, h as usize));
        let [setup, tiles, far, near, focus] = self.dof.as_ref().expect("made above").made;
        let t = self.targets_ref();
        let (light, depth) = (t.light, t.depth);
        let read = |t: Target| View::Image(t.view, LAYOUT_SHADER_READ_ONLY);
        let attach = |t: Target| Attach { id: t.id, view: t.view, clear: None };
        self.binds.cbv(SLOT as usize, Some(Constants::ring(constants)));
        // 0. The focus distance, once (the depth t2) into one texel, read by the rest as t7.
        self.declare(&[(Role::Light, Use::ShaderRead), (Role::Depth, Use::DepthRead)], false, false)?;
        self.need(&[(focus.id, Use::ColorTarget)])?;
        self.binds.srv(2, View::Image(depth.view, LAYOUT_DEPTH_READ_ONLY));
        self.pass(Pso::DofFocus, attach(focus), [0, 0, 1, 1])?;
        // 1. Setup: the light (t0) and depth (t2) into half resolution.
        self.need(&[(setup.id, Use::ColorTarget), (focus.id, Use::ShaderRead)])?;
        self.binds.srv(0, read(light));
        self.binds.srv(FOCUS_SLOT, read(focus));
        self.pass(Pso::DofSetup, attach(setup), [0, 0, hw as u32, hh as u32])?;
        // 2. Tiles (t3 the setup).
        self.need(&[(setup.id, Use::ShaderRead), (tiles.id, Use::ColorTarget)])?;
        self.binds.srv(3, read(setup));
        self.pass(Pso::DofTiles, attach(tiles), [0, 0, tw as u32, th as u32])?;
        // 3. Gather (t4 the tiles) into the far and near layers.
        self.need(&[(tiles.id, Use::ShaderRead), (far.id, Use::ColorTarget), (near.id, Use::ColorTarget)])?;
        self.binds.srv(4, read(tiles));
        self.targets_pair(attach(far), attach(near))?;
        self.viewport(0, 0, hw as u32, hh as u32)?;
        self.pso(Pso::DofGather)?;
        self.draw(3, 1, 0, 0)?;
        // 4. Combine (t5, t6 the layers), blended into the light.
        self.binds.srv(0, View::None);
        self.declare(&[(Role::Light, Use::ColorTarget), (Role::Depth, Use::DepthRead)], false, false)?;
        self.need(&[(far.id, Use::ShaderRead), (near.id, Use::ShaderRead)])?;
        self.binds.srv(5, read(far));
        self.binds.srv(6, read(near));
        self.pass(Pso::DofCombine, attach(light), [x, y, w, h])?;
        for slot in [2, 3, 4, 5, 6, FOCUS_SLOT] {
            self.binds.srv(slot, View::None);
        }
        Ok(())
    }

    /// One screen-sized triangle of `pso` into `target` over `area`.
    fn pass(&mut self, pso: Pso, target: Attach, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.targets(Some(target), None, false)?;
        self.viewport(x, y, w, h)?;
        self.pso(pso)?;
        self.draw(3, 1, 0, 0)
    }
}
