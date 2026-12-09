//! The passes after the scene's opaque objects, and the prepass before
//! them, as `gpu12/passes.rs`: the depth prepass and the sun's shadow mask,
//! see-through objects with the particles between them by rank, auto
//! exposure's meter and the tone map, and FXAA or a copy into the output.

use super::binds::{Constants, View};
use super::buffers::{Shape, Typed};
use super::context::Buffer;
use super::frame::{PaneInstances, DRAW_B, FRAME_B, LIGHT_SLOT};
use super::images::upload_buffer;
use super::pipelines::{Pso, SPRITE_STRIDE};
use super::record::Attach;
use super::ring::Written;
use super::VulkanRenderer;
use crate::gpu::bloom::GLOW_SLOT;
use crate::gpu::tone::{LensConstants, ToneConstants, GRADE_SLOT, MAX_METERS, SNAP};
use crate::gpu12::usage::{passes, Use};
use crate::render::grade::{self, Grade, Lut};
use crate::render::meter::{self, Meter as Last, BINS};
use crate::sys::vulkan::*;

const TONE_B: usize = 3;
const STATE_SLOT: usize = 25;
const DEPTH_SLOT: usize = 26;
const PARTICLE_LENS_B: usize = 6;
const LENS_B: usize = crate::gpu::tone::LENS_SLOT as usize;

/// Auto exposure on the card: the 64 bins (u0) and each view's ev (u1, read as t25).
pub struct Meter {
    bins: Typed,
    pub state: Typed,
}

/// The particles' fixed corners and indices (written once), and this pane's sprites and lens.
pub struct Particles {
    corners: Buffer,
    indices: Buffer,
    sprites: Option<Written>,
    lens: Option<Written>,
}

impl Particles {
    pub fn release(self, gpu: &mut super::context::Gpu) {
        gpu.retire_buffer(self.corners);
        gpu.retire_buffer(self.indices);
    }
}

impl VulkanRenderer {
    /// The depth of the opaque objects over `area`, then (with `mask`) the sun's share per
    /// pixel: traced when `traced` gives the pane's constants, else from the shadow maps.
    pub(super) fn prepass(
        &mut self,
        (mask, traced): (bool, Option<&crate::gpu::constants::FrameConstants>),
        area: [u32; 4],
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.declare(passes::PREPASS, mask, false)?;
        let depth = self.targets_ref().depth;
        self.targets(None, Some(Attach { id: depth.id, view: depth.view, clear: Some([1.0, 0.0, 0.0, 0.0]) }), false)?;
        self.viewport(x, y, w, h)?;
        self.draw_depth(super::cutout::DepthList::Scene, (Pso::Prepass, Pso::PrepassCut), instances)?;
        if !mask {
            return Ok(());
        }
        if let Some(frame) = traced {
            return self.trace_mask(frame, area);
        }
        let target = self.targets.as_mut().expect("targets exist").mask(&mut self.gpu, &mut self.states)?;
        self.declare(passes::SHADOW_MASK, true, true)?;
        let color = Attach { id: target.id, view: target.view, clear: None };
        self.targets(Some(color), Some(Attach { id: depth.id, view: depth.view, clear: None }), true)?;
        self.viewport(x, y, w, h)?;
        self.pso(Pso::Mask)?;
        self.draw_scene(instances)
    }

    fn draw_scene(&mut self, instances: &PaneInstances) -> Result<(), String> {
        for k in 0..self.instances.scene.len() {
            let b = self.instances.scene[k];
            self.draw_batch(instances, &b)?;
        }
        Ok(())
    }

    /// The pane's particles (lit view only), worked out as the CPU does and put in the ring.
    pub(super) fn prepare_particles(
        &mut self,
        scene: &crate::scene::Scene,
        (camera, hide): (&crate::camera::Camera, crate::scene::Layers),
        size: (usize, usize),
        time: f32,
    ) -> Result<(), String> {
        self.sprites.groups.clear();
        if self.settings.view != crate::render::View::Lit || scene.particles.is_empty() {
            return Ok(());
        }
        let sky = &self.tables.as_ref().expect("made with the renderer").sky;
        self.sprites.prepare(scene, camera, size, time, hide, sky);
        self.sprites.rank(&self.see_order);
        let Some(lens) = self.sprites.lens.filter(|_| !self.sprites.sprites.is_empty()) else { return Ok(()) };
        if self.particles.is_none() {
            let corners: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
            let indices: [u32; 6] = [0, 1, 2, 2, 1, 3];
            let corners = upload_buffer(&mut self.gpu, super::as_bytes(&corners), BUFFER_VERTEX)?;
            let indices = upload_buffer(&mut self.gpu, super::as_bytes(&indices), BUFFER_INDEX)?;
            self.particles = Some(Particles { corners, indices, sprites: None, lens: None });
        }
        let w = self.ring.write(&mut self.gpu, super::as_bytes(&self.sprites.sprites), 16)?;
        let numbers = [if lens.orthographic { 1.0 } else { 0.0 }, lens.m22, lens.m23, 0.0f32];
        let lens = self.ring.constants(&mut self.gpu, &numbers)?;
        let p = self.particles.as_mut().expect("made above");
        (p.sprites, p.lens) = (Some(w), Some(lens));
        Ok(())
    }

    /// Draws the particle groups from `*next` whose rank is at most `rank`.
    fn particles_until(&mut self, next: &mut usize, rank: usize) -> Result<(), String> {
        let Some(p) = self.particles.as_ref().filter(|_| !self.sprites.is_empty()) else { return Ok(()) };
        let (Some(sprites), Some(lens)) = (p.sprites, p.lens) else { return Ok(()) };
        let first = *next;
        while self.sprites.groups.get(*next).is_some_and(|g| g.rank <= rank) {
            *next += 1;
        }
        if *next == first {
            return Ok(());
        }
        let (corners, indices) = (p.corners.handle, p.indices.handle);
        let t = self.targets_ref();
        let (light, depth) = (t.light, t.depth);
        self.targets(Some(Attach { id: light.id, view: light.view, clear: None }), None, false)?;
        self.binds.srv(DEPTH_SLOT, View::Image(depth.view, LAYOUT_DEPTH_READ_ONLY));
        self.binds.cbv(PARTICLE_LENS_B, Some(Constants::ring(lens)));
        self.pso(Pso::Particles)?;
        self.vertex_buffers(&[(corners, 0, 8), (sprites.buffer, sprites.offset, SPRITE_STRIDE)])?;
        self.index_buffer(indices, 0)?;
        for k in first..*next {
            let g = &self.sprites.groups[k];
            let (count, start) = ((g.end - g.start) as u32, g.start as u32);
            self.draw_indexed(6, count, start)?;
        }
        self.binds.srv(DEPTH_SLOT, View::None);
        let (l, d) = (
            Attach { id: light.id, view: light.view, clear: None },
            Attach { id: depth.id, view: depth.view, clear: None },
        );
        self.targets(Some(l), Some(d), true)
    }

    /// The see-through objects over the light in drawing order, the particles between them by rank.
    pub(super) fn draw_see_through(&mut self, instances: &PaneInstances) -> Result<(), String> {
        if self.instances.see.is_empty() && self.sprites.is_empty() {
            return Ok(());
        }
        let (mut next, mut rank) = (0, 0);
        for k in 0..self.instances.see.len() {
            let d = self.instances.see[k];
            while self.see_order.get(rank).is_some_and(|t| t.index as u32 != d.object) {
                rank += 1;
            }
            self.particles_until(&mut next, rank)?;
            let at = self.ring.constants(&mut self.gpu, &[d.opacity, 0.0, 0.0, 0.0f32])?;
            self.binds.cbv(DRAW_B, Some(Constants::ring(at)));
            let (inside, outside) = match d.batch.textured {
                true => (Pso::SeeTexturedInside, Pso::SeeTextured),
                false => (Pso::SeeLitInside, Pso::SeeLit),
            };
            if d.closed {
                self.pso(inside)?;
                self.draw_batch(instances, &d.batch)?;
            }
            self.pso(outside)?;
            self.draw_batch(instances, &d.batch)?;
        }
        self.particles_until(&mut next, usize::MAX)
    }

    /// Forgets the views from `panes` on, so a pane that comes back snaps.
    pub(super) fn meter_keep(&mut self, panes: usize) {
        for last in self.meter_last.iter_mut().skip(panes) {
            *last = None;
        }
    }

    /// Auto exposure (if on), the bloom's levels (if on) and the tone map over `area`.
    pub(super) fn tone_map(
        &mut self,
        film: &crate::render::Film,
        lens: Option<&crate::render::lens::View>,
        (index, time): (usize, f32),
        area: [u32; 4],
        frame_at: Written,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        let window = (self.width() as u32, self.height() as u32);
        if film.bloom > 0.0 && !self.bloom.as_ref().is_some_and(|b| b.fits(window)) {
            if let Some(old) = self.bloom.take() {
                old.release(&mut self.states, &mut self.gpu);
            }
            self.bloom = Some(super::bloom::Bloom::new(&mut self.gpu, &mut self.states, window)?);
        }
        let glow = match film.bloom > 0.0 {
            true => Some(self.draw_bloom(((x, y), (w, h)), film.bloom_radius)?),
            false => None,
        };
        let slot = index.min(MAX_METERS - 1);
        let last = self.meter_last[slot].map(|step| Last { ev: 0.0, step });
        let steps = meter::steps_since(last, time).unwrap_or(SNAP);
        if let Some(last) = self.meter_last.get_mut(index) {
            *last = film.auto.on.then(|| meter::step_of(time));
        }
        let constants = ToneConstants::new(film, slot, steps, glow.map(|g| g.2));
        let tone = self.ring.constants(&mut self.gpu, &constants)?;
        let lens = self.ring.constants(&mut self.gpu, &LensConstants::new(lens))?;
        let grade = self.grade_view(&film.grade)?;
        self.meter_made()?;
        let light = self.targets_ref().light;
        if film.auto.on {
            self.meter_pass(light.view, (w, h), frame_at, tone)?;
        }
        self.declare(passes::TONE, false, false)?;
        if let Some((_, id, _)) = glow {
            self.need(&[(id, Use::ShaderRead)])?;
        }
        let colors = self.targets_ref().colors;
        let state = self.meter.as_ref().map(|m| m.state.view);
        self.targets(Some(Attach { id: colors.id, view: colors.view, clear: None }), None, false)?;
        self.viewport(x, y, w, h)?;
        self.binds.cbv(TONE_B, Some(Constants::ring(tone)));
        self.binds.cbv(LENS_B, Some(Constants::ring(lens)));
        self.binds.srv(LIGHT_SLOT, View::Image(light.view, LAYOUT_SHADER_READ_ONLY));
        self.binds.srv(STATE_SLOT, state.map_or(View::None, View::Texel));
        self.binds.srv(GLOW_SLOT as usize, glow.map_or(View::None, |g| View::Image(g.0, LAYOUT_SHADER_READ_ONLY)));
        self.binds.srv(GRADE_SLOT as usize, grade.map_or(View::None, View::Texel));
        self.pso(Pso::Tone)?;
        self.draw(3, 1, 0, 0)?;
        for slot in [LIGHT_SLOT, GLOW_SLOT as usize, GRADE_SLOT as usize] {
            self.binds.srv(slot, View::None);
        }
        Ok(())
    }

    /// The view of `grade`'s table (t35), baked and uploaded only if it isn't kept already.
    fn grade_view(&mut self, grade: &Grade) -> Result<Option<Handle>, String> {
        if grade.is_none() {
            return Ok(None);
        }
        let kept = match self.grades.iter().position(|g| g.0 == *grade) {
            Some(i) => self.grades.remove(i),
            None => {
                let lut = Lut::bake(grade);
                let nodes: Vec<[f32; 4]> = lut.nodes.iter().map(|n| [n[0], n[1], n[2], 0.0]).collect();
                let buffer = upload_buffer(&mut self.gpu, super::as_bytes(&nodes), BUFFER_UNIFORM_TEXEL)?;
                let bytes = (nodes.len() * 16) as u64;
                let view = match self.gpu.device.buffer_view(buffer.handle, FORMAT_R32G32B32A32_SFLOAT, 0, bytes) {
                    Ok(v) => v,
                    Err(e) => {
                        self.gpu.free_buffer(buffer);
                        return Err(e);
                    }
                };
                (*grade, buffer, view)
            }
        };
        self.grades.push(kept);
        if self.grades.len() > grade::KEEP {
            let (_, buffer, view) = self.grades.remove(0);
            self.gpu.retire(Kind::BufferView, view);
            self.gpu.retire_buffer(buffer);
        }
        Ok(self.grades.last().map(|g| g.2))
    }

    /// The meter's buffers, made the first time.
    fn meter_made(&mut self) -> Result<(), String> {
        if self.meter.is_some() {
            return Ok(());
        }
        let shape = |format, count: usize| Shape { format, element: 4, count: count as u64, write: true, draws: false };
        let bins = Typed::new(&mut self.gpu, &mut self.states, shape(FORMAT_R32_UINT, BINS))?;
        let state = match Typed::new(&mut self.gpu, &mut self.states, shape(FORMAT_R32_SFLOAT, MAX_METERS)) {
            Ok(s) => s,
            Err(e) => {
                bins.release(&mut self.states, &mut self.gpu);
                return Err(e);
            }
        };
        // Each view's ev starts at zero, as a fresh Direct3D buffer does.
        self.need(&[(state.id, Use::CopyTarget)])?;
        let cmd = self.cmd()?;
        // SAFETY: the whole buffer, outside rendering (need ended it).
        unsafe { (self.gpu.device.fns.vkCmdFillBuffer)(cmd, self.states.buffer(state.id).handle, 0, WHOLE_SIZE, 0) };
        self.meter = Some(Meter { bins, state });
        Ok(())
    }

    /// `cs_meter` over the light (its bins cleared first), then `cs_adapt` on one thread.
    fn meter_pass(
        &mut self,
        light: Handle,
        (w, h): (u32, u32),
        frame_at: Written,
        tone: Written,
    ) -> Result<(), String> {
        let m = self.meter.as_ref().expect("made by meter_made");
        let (bins, state) = (m.bins, m.state);
        self.need(&[(bins.id, Use::CopyTarget)])?;
        let cmd = self.cmd()?;
        // SAFETY: the whole bins buffer, outside rendering.
        unsafe { (self.gpu.device.fns.vkCmdFillBuffer)(cmd, self.states.buffer(bins.id).handle, 0, WHOLE_SIZE, 0) };
        self.declare(passes::METER, false, false)?;
        self.need(&[(bins.id, Use::Storage)])?;
        self.binds.srv(LIGHT_SLOT, View::Image(light, LAYOUT_SHADER_READ_ONLY));
        self.binds.uav(0, View::Texel(bins.view));
        self.binds.uav(1, View::Texel(state.view));
        self.binds.cbv(FRAME_B, Some(Constants::ring(frame_at)));
        self.binds.cbv(TONE_B, Some(Constants::ring(tone)));
        self.compute("cs_meter")?;
        self.dispatch(w.div_ceil(16), h.div_ceil(16), 1)?;
        // The bins are complete before cs_adapt reads them.
        self.need(&[(bins.id, Use::Storage), (state.id, Use::Storage)])?;
        self.compute("cs_adapt")?;
        self.dispatch(1, 1, 1)?;
        self.binds.uav(0, View::None);
        self.binds.uav(1, View::None);
        Ok(())
    }

    /// FXAA or a plain copy of the colors over `area` into the output.
    pub(super) fn post(&mut self, pso: Pso, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.declare(passes::POST, false, false)?;
        let t = self.targets_ref();
        let (output, colors) = (t.output, t.colors);
        self.targets(Some(Attach { id: output.id, view: output.view, clear: None }), None, false)?;
        self.viewport(x, y, w, h)?;
        self.binds.srv(LIGHT_SLOT, View::Image(colors.view, LAYOUT_SHADER_READ_ONLY));
        self.pso(pso)?;
        self.draw(3, 1, 0, 0)?;
        self.binds.srv(LIGHT_SLOT, View::None);
        Ok(())
    }

    /// Retires the meter's buffers, the particles' and the kept grade tables.
    pub(super) fn release_passes(&mut self) {
        if let Some(m) = self.meter.take() {
            m.bins.release(&mut self.states, &mut self.gpu);
            m.state.release(&mut self.states, &mut self.gpu);
        }
        if let Some(p) = self.particles.take() {
            p.release(&mut self.gpu);
        }
        for (_, buffer, view) in self.grades.drain(..) {
            self.gpu.retire(Kind::BufferView, view);
            self.gpu.retire_buffer(buffer);
        }
    }
}
