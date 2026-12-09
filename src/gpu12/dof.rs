//! Depth of field on Direct3D 12 (the method and the CPU's same steps:
//! `render::dof`). Five passes after temporal anti-aliasing, before bloom
//! and the tone map, with `gpu/dof.hlsl`'s shaders and [`DofConstants`]
//! (b11): the focus distance once into one texel (as the CPU works it out
//! once a frame), the setup into a half-resolution picture, its tiles, the gather
//! into the far and near layers (two targets at once), and the combine,
//! blended into the light as `light * a + rgb` so the light is never
//! copied. The half-resolution targets are the window's half, made the
//! first time a camera has depth of field and again at a new window size;
//! every pane uses them from their corner, one pane after another.

use super::pipelines::{Pso, FOCUS_FORMAT, LIGHT_FORMAT};
use super::targets::{color, Target};
use super::usage::passes::Target as Role;
use super::usage::Use;
use super::D3d12Renderer;
use crate::render::dof::{half_size, tile_size, Plan, MAX_SAMPLES};

/// The constant buffer slot of [`DofConstants`].
pub(crate) const SLOT: u32 = 11;
/// The register the focus distance's texel is read from (`focus_now`).
pub(crate) const FOCUS_SLOT: usize = 7;

/// `cbuffer Dof` in `gpu/dof.hlsl`, byte for byte.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct DofConstants {
    taps: [[f32; 4]; MAX_SAMPLES],
    origin: [f32; 2],
    size: [f32; 2],
    half_size: [f32; 2],
    tile_count: [f32; 2],
    af: f32,
    focal: f32,
    scale: f32,
    focus: f32,
    near: f32,
    far: f32,
    max: f32,
    tap_count: f32,
    focus_px: [f32; 2],
    autofocus: f32,
    pad: f32,
}

impl DofConstants {
    pub(crate) fn new(plan: &Plan, [x, y, w, h]: [u32; 4]) -> Self {
        let mut taps = [[0.0; 4]; MAX_SAMPLES];
        for (t, s) in taps.iter_mut().zip(&plan.samples) {
            *t = [s[0], s[1], s[2], 0.0];
        }
        let (hw, hh) = half_size((w as usize, h as usize));
        let (tw, th) = tile_size((w as usize, h as usize));
        let focus_px = plan.autofocus.map_or([0.0; 2], |[fx, fy]| [fx as f32, fy as f32]);
        DofConstants {
            taps,
            origin: [x as f32, y as f32],
            size: [w as f32, h as f32],
            half_size: [hw as f32, hh as f32],
            tile_count: [tw as f32, th as f32],
            af: plan.af,
            focal: plan.focal,
            scale: plan.scale,
            focus: plan.focus,
            near: plan.near,
            far: plan.far,
            max: plan.max,
            tap_count: plan.samples.len() as f32,
            focus_px,
            autofocus: plan.autofocus.is_some() as u32 as f32,
            pad: 0.0,
        }
    }
}

/// The half-resolution targets for a window of `size`: setup, tiles, far and
/// near layers, and the one-texel focus distance.
pub struct DofTargets {
    size: (u32, u32),
    made: [Target; 5],
}

impl D3d12Renderer {
    /// Depth of field of one pane over `area` (x, y, width, height), with `plan`.
    pub(super) fn dof(&mut self, plan: &Plan, area: [u32; 4]) -> Result<(), String> {
        let window = (self.width() as u32, self.height() as u32);
        if !self.dof.as_ref().is_some_and(|d| d.size == window) {
            if let Some(old) = self.dof.take() {
                for t in old.made {
                    self.descriptors.rtvs.give(t.draw);
                    self.descriptors.views.give(t.read);
                    self.states.remove(t.id, &mut self.frames);
                }
            }
            let half = half_size((window.0 as usize, window.1 as usize));
            let tiles = tile_size((window.0 as usize, window.1 as usize));
            let (half, tiles) = ((half.0 as u32, half.1 as u32), (tiles.0 as u32, tiles.1 as u32));
            let (device, s, d) = (&self.device, &mut self.states, &mut self.descriptors);
            let made = [
                color(device, s, d, half, (LIGHT_FORMAT, 0))?,
                color(device, s, d, tiles, (LIGHT_FORMAT, 0))?,
                color(device, s, d, half, (LIGHT_FORMAT, 0))?,
                color(device, s, d, half, (LIGHT_FORMAT, 0))?,
                color(device, s, d, (1, 1), (FOCUS_FORMAT, 0))?,
            ];
            self.dof = Some(DofTargets { size: window, made });
        }
        let [x, y, w, h] = area;
        let constants = self.ring.constants(&self.device, &mut self.frames, &DofConstants::new(plan, area))?;
        let (hw, hh) = half_size((w as usize, h as usize));
        let (tw, th) = tile_size((w as usize, h as usize));
        let m = &self.dof.as_ref().expect("made above").made;
        let [setup, tiles, far, near, focus] = [0, 1, 2, 3, 4].map(|i| (m[i].id, m[i].draw, m[i].read));
        let t = self.targets();
        let (light, depth) = ((t.light.id, t.light.draw, t.light.read), t.depth.read);
        // 0. The focus distance, once (the depth t2) into one texel, read by the rest as t7.
        self.declare(&[(Role::Light, Use::ShaderRead), (Role::Depth, Use::DepthRead)], false, false);
        self.states.need(&self.frames.list, &[(focus.0, Use::ColorTarget)]);
        self.frames.list.graphics_constants(SLOT, constants);
        self.binds.srv(&self.descriptors, 2, Some(depth));
        self.pass(Pso::DofFocus, &[focus.1], [0, 0, 1, 1])?;
        // 1. Setup: the light (t0) and depth (t2) into half resolution.
        self.states.need(&self.frames.list, &[(setup.0, Use::ColorTarget), (focus.0, Use::ShaderRead)]);
        self.binds.srv(&self.descriptors, 0, Some(light.2));
        self.binds.srv(&self.descriptors, FOCUS_SLOT, Some(focus.2));
        self.pass(Pso::DofSetup, &[setup.1], [0, 0, hw as u32, hh as u32])?;
        // 2. Tiles (t3 the setup).
        self.states.need(&self.frames.list, &[(setup.0, Use::ShaderRead), (tiles.0, Use::ColorTarget)]);
        self.binds.srv(&self.descriptors, 3, Some(setup.2));
        self.pass(Pso::DofTiles, &[tiles.1], [0, 0, tw as u32, th as u32])?;
        // 3. Gather (t4 the tiles) into the far and near layers.
        let need = [(tiles.0, Use::ShaderRead), (far.0, Use::ColorTarget), (near.0, Use::ColorTarget)];
        self.states.need(&self.frames.list, &need);
        self.binds.srv(&self.descriptors, 4, Some(tiles.2));
        self.pass(Pso::DofGather, &[far.1, near.1], [0, 0, hw as u32, hh as u32])?;
        // 4. Combine (t5, t6 the layers), blended into the light.
        self.states.need(&self.frames.list, &[(far.0, Use::ShaderRead), (near.0, Use::ShaderRead)]);
        self.binds.srv(&self.descriptors, 0, None);
        self.declare(&[(Role::Light, Use::ColorTarget), (Role::Depth, Use::DepthRead)], false, false);
        self.binds.srv(&self.descriptors, 5, Some(far.2));
        self.binds.srv(&self.descriptors, 6, Some(near.2));
        self.pass(Pso::DofCombine, &[light.1], [x, y, w, h])?;
        for slot in [2, 3, 4, 5, 6, FOCUS_SLOT] {
            self.binds.srv(&self.descriptors, slot, None);
        }
        Ok(())
    }

    /// One screen-sized triangle of `pso` into `targets` over `area`.
    fn pass(&mut self, pso: Pso, targets: &[crate::sys::d3d12::CpuHandle], area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.frames.list.render_targets(targets, None);
        self.frames.list.viewport(x, y, w, h);
        self.flush()?;
        self.pso(pso)?;
        self.frames.list.draw(3, 1, 0, 0);
        Ok(())
    }
}
