//! The passes after the scene's opaque objects, and the prepass before
//! them, as `gpu` draws them: the depth prepass and the sun's shadow mask
//! (`gpu::shadow_mask`), see-through objects with the particles between them
//! by rank (`draw_see_through` in `gpu`), auto exposure's meter and the tone
//! map (`gpu::tone`), and FXAA or a copy into the output.

use super::frame::{PaneInstances, DRAW_B, FRAME_B, LIGHT_SLOT};
use super::pipelines::{Pso, SRV_TABLE, UAV_TABLE};
use super::usage::passes;
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::gpu::bloom::GLOW_SLOT;
use crate::gpu::tone::{LensConstants, ToneConstants, GRADE_SLOT, MAX_METERS, SNAP};
use crate::render::grade::{self, Grade, Lut};
use crate::render::meter::{self, Meter as Last, BINS};
use crate::sys::d3d11::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32_FLOAT, FORMAT_R32_UINT};
use crate::sys::d3d12::*;

const TONE_B: u32 = 3;
const STATE_SLOT: usize = 25;
const DEPTH_SLOT: usize = 26;
/// The particles' lens (b6, `ParticleLens`) and the film's lens (b8, `Lens`).
const PARTICLE_LENS_B: u32 = 6;
const LENS_B: u32 = crate::gpu::tone::LENS_SLOT;
const SPRITE_STRIDE: u32 = std::mem::size_of::<crate::render::particles::Sprite>() as u32;

/// Auto exposure on the card: the 64 bins (u0) and each view's ev (u1, read as t25).
pub struct Meter {
    bins: ResourceId,
    pub state: ResourceId,
    bins_view: CpuHandle,
    state_write: CpuHandle,
    state_read: CpuHandle,
}

/// The particles' fixed corners and indices (upload memory, written once), and this pane's sprites.
pub struct Particles {
    corners: Resource,
    indices: Resource,
    sprites: Option<VertexBufferView>,
    lens: u64,
}

impl D3d12Renderer {
    /// The prepass over `area`, then, with `mask`, the sun's share of each pixel into the mask.
    /// The depth of the opaque objects, then (with `mask`) the sun's share per pixel:
    /// traced when `traced` gives the pane's constants, else from the shadow maps.
    pub(super) fn prepass(
        &mut self,
        (mask, traced): (bool, Option<&crate::gpu::constants::FrameConstants>),
        area: [u32; 4],
        instances: &PaneInstances,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.declare(passes::PREPASS, mask, false);
        let depth = self.targets().depth.draw;
        let list = &self.frames.list;
        list.render_targets(&[], Some(depth));
        list.clear_depth(depth, 1.0);
        list.viewport(x, y, w, h);
        self.flush()?;
        self.draw_depth(super::cutout::DepthList::Scene, (Pso::Prepass, Pso::PrepassCut), instances)?;
        if !mask {
            return Ok(());
        }
        if let Some(frame) = traced {
            return self.trace_mask(frame, area);
        }
        self.targets.as_mut().expect("targets exist").mask(&self.device, &mut self.states, &mut self.descriptors)?;
        self.declare(passes::SHADOW_MASK, true, true);
        let t = self.targets();
        let (target, read_only) = (t.mask.as_ref().expect("made above").draw, t.depth_read_only);
        self.frames.list.render_targets(&[target], Some(read_only));
        self.pso(Pso::Mask)?;
        self.draw_scene(instances);
        Ok(())
    }

    fn draw_scene(&self, instances: &PaneInstances) {
        for b in &self.instances.scene {
            self.draw_batch(instances, b);
        }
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
        self.sprites.prepare(scene, camera, size, time, hide, &self.tables.sky);
        self.sprites.rank(&self.see_order);
        let Some(lens) = self.sprites.lens.filter(|_| !self.sprites.sprites.is_empty()) else { return Ok(()) };
        if self.particles.is_none() {
            let corners: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
            let indices: [u32; 6] = [0, 1, 2, 2, 1, 3];
            let corners = super::images::upload_buffer(&self.device, super::as_bytes(&corners))?;
            let indices = super::images::upload_buffer(&self.device, super::as_bytes(&indices))?;
            self.particles = Some(Particles { corners, indices, sprites: None, lens: 0 });
        }
        let w = self.ring.write(&self.device, &mut self.frames, super::as_bytes(&self.sprites.sprites), 16)?;
        let numbers = [if lens.orthographic { 1.0 } else { 0.0 }, lens.m22, lens.m23, 0.0f32];
        let lens = self.ring.constants(&self.device, &mut self.frames, &numbers)?;
        let p = self.particles.as_mut().expect("made above");
        p.sprites = Some(VertexBufferView { location: w.address, size: w.bytes as u32, stride: SPRITE_STRIDE });
        p.lens = lens;
        Ok(())
    }

    /// Draws the particle groups from `*next` whose rank is at most `rank`; true if it drew any.
    fn particles_until(&mut self, next: &mut usize, rank: usize) -> Result<bool, String> {
        let Some(p) = self.particles.as_ref().filter(|_| !self.sprites.is_empty()) else { return Ok(false) };
        let Some(sprites) = p.sprites else { return Ok(false) };
        let first = *next;
        while self.sprites.groups.get(*next).is_some_and(|g| g.rank <= rank) {
            *next += 1;
        }
        if *next == first {
            return Ok(false);
        }
        let corners = VertexBufferView { location: p.corners.address(), size: 32, stride: 8 };
        let indices = IndexBufferView { location: p.indices.address(), size: 24, format: FORMAT_R32_UINT };
        let lens = p.lens;
        let t = self.targets();
        let (light, depth_read) = (t.light.draw, t.depth.read);
        self.frames.list.render_targets(&[light], None);
        self.binds.srv(&self.descriptors, DEPTH_SLOT, Some(depth_read));
        self.flush()?;
        self.pso(Pso::Particles)?;
        let list = &self.frames.list;
        list.graphics_constants(PARTICLE_LENS_B, lens);
        list.vertex_buffers(0, &[corners, sprites]);
        list.index_buffer(&indices);
        for g in &self.sprites.groups[first..*next] {
            list.draw_indexed(6, (g.end - g.start) as u32, g.start as u32);
        }
        self.binds.srv(&self.descriptors, DEPTH_SLOT, None);
        let read_only = self.targets().depth_read_only;
        self.frames.list.render_targets(&[light], Some(read_only));
        Ok(true)
    }

    /// The see-through objects over the light in drawing order, the particles between them by rank.
    pub(super) fn draw_see_through(&mut self, instances: &PaneInstances, _zones: bool) -> Result<(), String> {
        if self.instances.see.is_empty() && self.sprites.is_empty() {
            return Ok(());
        }
        self.flush()?;
        let (mut next, mut rank) = (0, 0);
        for k in 0..self.instances.see.len() {
            let d = self.instances.see[k];
            while self.see_order.get(rank).is_some_and(|t| t.index as u32 != d.object) {
                rank += 1;
            }
            if self.particles_until(&mut next, rank)? {
                self.flush()?;
            }
            let at = self.ring.constants(&self.device, &mut self.frames, &[d.opacity, 0.0, 0.0, 0.0f32])?;
            self.frames.list.graphics_constants(DRAW_B, at);
            let (inside, outside) = match d.batch.textured {
                true => (Pso::SeeTexturedInside, Pso::SeeTextured),
                false => (Pso::SeeLitInside, Pso::SeeLit),
            };
            if d.closed {
                self.pso(inside)?;
                self.draw_batch(instances, &d.batch);
            }
            self.pso(outside)?;
            self.draw_batch(instances, &d.batch);
        }
        self.particles_until(&mut next, usize::MAX)?;
        Ok(())
    }

    /// Forgets the views from `panes` on, so a pane that comes back snaps (as `GpuTone::keep`).
    pub(super) fn meter_keep(&mut self, panes: usize) {
        for last in self.meter_last.iter_mut().skip(panes) {
            *last = None;
        }
    }

    /// Auto exposure (if on), the bloom's levels (if on) and the tone map over
    /// `area`, with pane `index`'s film and lens at `time`, as `GpuRenderer::tone_map`.
    pub(super) fn tone_map(
        &mut self,
        film: &crate::render::Film,
        lens: Option<&crate::render::lens::View>,
        (index, time): (usize, f32),
        area: [u32; 4],
        frame_at: u64,
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        let window = (self.width() as u32, self.height() as u32);
        if film.bloom > 0.0 && !self.bloom.as_ref().is_some_and(|b| b.fits(window)) {
            // The old levels go before the new ones are made.
            if let Some(old) = self.bloom.take() {
                old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
            }
            let into = (&mut self.states, &mut self.descriptors);
            self.bloom = Some(super::bloom::Bloom::new(&self.device, into, window)?);
        }
        // Bloom 0 (or below) draws no glow and mixes none in.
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
        let tone = self.ring.constants(&self.device, &mut self.frames, &constants)?;
        let lens = self.ring.constants(&self.device, &mut self.frames, &LensConstants::new(lens))?;
        let grade = self.grade_view(&film.grade)?;
        self.meter_made()?;
        let light_read = self.targets().light.read;
        if film.auto.on {
            self.meter_pass(light_read, (w, h), frame_at, tone)?;
        }
        self.declare(passes::TONE, false, false);
        if let Some((_, id, _)) = glow {
            self.states.need(&self.frames.list, &[(id, Use::ShaderRead)]);
        }
        let colors = self.targets().colors.draw;
        let state = self.meter.as_ref().map(|m| m.state_read);
        let list = &self.frames.list;
        list.render_targets(&[colors], None);
        list.viewport(x, y, w, h);
        list.graphics_constants(TONE_B, tone);
        list.graphics_constants(LENS_B, lens);
        let d = &self.descriptors;
        self.binds.srv(d, LIGHT_SLOT, Some(light_read));
        self.binds.srv(d, STATE_SLOT, state);
        self.binds.srv(d, GLOW_SLOT as usize, glow.map(|g| g.0));
        self.binds.srv(d, GRADE_SLOT as usize, grade);
        self.flush()?;
        self.pso(Pso::Tone)?;
        self.frames.list.draw(3, 1, 0, 0);
        for slot in [LIGHT_SLOT, GLOW_SLOT as usize, GRADE_SLOT as usize] {
            self.binds.srv(&self.descriptors, slot, None);
        }
        Ok(())
    }

    /// The view of `grade`'s table (t35), baked and uploaded only if it isn't
    /// kept already (the last [`grade::KEEP`] used are); `None` for no grade.
    fn grade_view(&mut self, grade: &Grade) -> Result<Option<CpuHandle>, String> {
        if grade.is_none() {
            return Ok(None);
        }
        let kept = match self.grades.iter().position(|g| g.0 == *grade) {
            Some(i) => self.grades.remove(i),
            None => {
                let lut = Lut::bake(grade);
                let nodes: Vec<[f32; 4]> = lut.nodes.iter().map(|n| [n[0], n[1], n[2], 0.0]).collect();
                let buffer = super::images::upload_buffer(&self.device, super::as_bytes(&nodes))?;
                let view = self.descriptors.views.take()?;
                let desc = SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, 0, nodes.len() as u32);
                self.device.shader_view(Some(&buffer), &desc, view);
                (*grade, buffer, view)
            }
        };
        self.grades.push(kept);
        if self.grades.len() > grade::KEEP {
            let (_, buffer, view) = self.grades.remove(0);
            self.descriptors.views.give(view);
            self.frames.retire(buffer.0);
        }
        Ok(self.grades.last().map(|g| g.2))
    }

    /// The meter's buffers, made the first time.
    fn meter_made(&mut self) -> Result<(), String> {
        if self.meter.is_some() {
            return Ok(());
        }
        let device = &self.device;
        let uav = RESOURCE_ALLOW_UNORDERED_ACCESS;
        let bins =
            device.resource(HEAP_DEFAULT, &ResourceDesc::buffer((BINS * 4) as u64, uav), STATE_COPY_DEST, None)?;
        let state = device.resource(
            HEAP_DEFAULT,
            &ResourceDesc::buffer((MAX_METERS * 4) as u64, uav),
            STATE_UNORDERED_ACCESS,
            None,
        )?;
        let d = &mut self.descriptors;
        let (bins_view, state_write, state_read) = (d.views.take()?, d.views.take()?, d.views.take()?);
        let typed =
            |format, count: usize| UavDesc { format, dimension: UAV_BUFFER, count: count as u32, ..Default::default() };
        device.unordered_view(Some(&bins), &typed(FORMAT_R32_UINT, BINS), bins_view);
        device.unordered_view(Some(&state), &typed(FORMAT_R32_FLOAT, MAX_METERS), state_write);
        device.shader_view(Some(&state), &SrvDesc::buffer(FORMAT_R32_FLOAT, 0, MAX_METERS as u32), state_read);
        let bins = self.states.add(bins, STATE_COPY_DEST);
        let state = self.states.add(state, STATE_UNORDERED_ACCESS);
        self.meter = Some(Meter { bins, state, bins_view, state_write, state_read });
        Ok(())
    }

    /// `cs_meter` over the light (its bins cleared first), then `cs_adapt` on one thread.
    fn meter_pass(&mut self, light: CpuHandle, (w, h): (u32, u32), frame_at: u64, tone: u64) -> Result<(), String> {
        let m = self.meter.as_ref().expect("made by meter_made");
        let (bins, state, bins_view, state_write) = (m.bins, m.state, m.bins_view, m.state_write);
        let zeros = self.ring.write(&self.device, &mut self.frames, &[0u8; BINS * 4], 16)?;
        self.states.need(&self.frames.list, &[(bins, Use::CopyTarget)]);
        self.frames.list.copy_buffer(self.states.get(bins), 0, self.ring.buffer(), zeros.offset, zeros.bytes);
        self.declare(passes::METER, false, false);
        self.states.need(&self.frames.list, &[(bins, Use::Storage)]);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, Some(light));
        self.binds.uav(&self.descriptors, 0, Some(bins_view));
        self.binds.uav(&self.descriptors, 1, Some(state_write));
        let (srv, uav) = self.binds.tables(&self.device, &mut self.descriptors)?;
        let (meter, adapt) = self.pipes.meter(&self.device)?;
        let list = &self.frames.list;
        list.compute_table(SRV_TABLE, srv);
        list.compute_table(UAV_TABLE, uav);
        list.compute_constants(FRAME_B, frame_at);
        list.compute_constants(TONE_B, tone);
        list.pipeline(meter);
        list.dispatch(w.div_ceil(16), h.div_ceil(16), 1);
        // The bins are complete before cs_adapt reads them.
        self.states.need(&self.frames.list, &[(bins, Use::Storage), (state, Use::Storage)]);
        self.frames.list.pipeline(adapt);
        self.frames.list.dispatch(1, 1, 1);
        self.binds.uav(&self.descriptors, 0, None);
        self.binds.uav(&self.descriptors, 1, None);
        Ok(())
    }

    /// FXAA or a plain copy of the colors over `area` into the output.
    pub(super) fn post(&mut self, pso: Pso, area: [u32; 4]) -> Result<(), String> {
        let [x, y, w, h] = area;
        self.declare(passes::POST, false, false);
        let t = self.targets();
        let (output, colors) = (t.output.draw, t.colors.read);
        let list = &self.frames.list;
        list.render_targets(&[output], None);
        list.viewport(x, y, w, h);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, Some(colors));
        self.flush()?;
        self.pso(pso)?;
        self.frames.list.draw(3, 1, 0, 0);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, None);
        Ok(())
    }
}
