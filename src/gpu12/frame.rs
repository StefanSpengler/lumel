//! One frame and one pane on Direct3D 12, in the order `gpu`'s frame draws
//! them (its notes, "The frame in detail"): uploads, then per pane the
//! culling (on the CPU, or on the card in a big world: `culling.rs`), the
//! spot tiles (first pane), the sun's zones, the prepass and mask, the lit
//! pass or a debug view, the sky, see-through objects and particles, bloom,
//! the tone map and post. Each pass first declares what it uses (`usage::passes`).

use super::meshes::{UV_STRIDE, VERTEX_STRIDE};
use super::pipelines::{Pso, SRV_TABLE, UAV_TABLE, UI_TABLE};
use super::usage::passes::{self, Target};
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::gpu::constants::{FrameConstants, FrameInputs};
use crate::gpu::cull::Frustum;
use crate::gpu::culling::Against;
use crate::gpu::instances::{Batch, Instances, Plan, Views, INSTANCE_STRIDE};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::{FrameStats, Pane, View};
use crate::scene::Scene;
use crate::sys::d3d11::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32_UINT, FORMAT_R32_UINT};
use crate::sys::d3d12::*;

/// Registers of the frame's shared views (as `shaders.hlsl` names them).
const SUN_SLOT: usize = 0;
const LIGHTS_SLOT: usize = 21;
const SPOTS_SLOT: usize = 24;
const MASK_SLOT: usize = 60;
pub const LIGHT_SLOT: usize = 1;
/// Root constant views: b0 frame, b1 images, b2 spots, b4 draw, b5 sun, b6 sun grid.
pub const FRAME_B: u32 = 0;
pub const IMAGES_B: u32 = 1;
pub const SPOTS_B: u32 = 2;
pub const DRAW_B: u32 = 4;
pub const SUN_B: u32 = 5;
pub const GRID_B: u32 = 6;

/// Where this pane's instances are: the numbers the CPU wrote into the ring,
/// and, culled on the card, the packed lists and the draw arguments.
#[derive(Clone, Copy, Default)]
pub struct PaneInstances {
    pub view: VertexBufferView,
    pub culled: Option<(VertexBufferView, ResourceId)>,
}

impl D3d12Renderer {
    /// Draws one frame through every pane in order, as `GpuRenderer::render_panes`.
    pub fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String> {
        self.close_frame()?;
        self.begin_frame()?;
        // Motion blur needs the frame before's placements too (`blur.rs`).
        let outputs = crate::gpu::gbuffer::wanted(self.settings.view)
            || (self.settings.view == View::Lit && panes.iter().any(|p| p.camera.film.blur.shutter > 0.0));
        self.meshes.keep_before = outputs;
        let another_scene = self.meshes.sync(&self.device, &mut self.frames, scene)?;
        if another_scene {
            self.instances = Instances::default();
        }
        self.trim_taa(panes.len());
        self.taa.iter_mut().for_each(|p| p.begin_frame(another_scene));
        let traced = self.traces(scene);
        let bounce_rays = self.bounce_traces(scene);
        if traced {
            self.rays_made()?;
        }
        if traced || bounce_rays {
            // The meshes' structures the sun's and bounce light's rays go through, timed with the
            // shadows (the top level follows the rows in the first pane). Before any ring write or
            // retire of this frame: a first build waits for its compacted sizes and opens the list again.
            self.timer.begin(&self.frames);
            self.bottom_structures(scene)?;
            self.list_state();
        }
        self.images.sync(&self.device, &mut self.frames, &mut self.descriptors, scene)?;
        self.tables.sync(&self.device, (&mut self.frames, &mut self.ring, &mut self.descriptors), scene)?;
        let into = (&mut self.frames, &mut self.ring, &mut self.descriptors, &mut self.binds);
        self.sky.sync(&self.device, into, (&self.pipes.root, &self.tables.sky))?;
        let into = (&mut self.frames, &mut self.ring, &mut self.descriptors);
        let work = (scene, &self.tables.sky, time, self.settings.threads.max(1));
        if self.bounce.sync(&self.device, into, work, bounce_rays)? {
            self.binds.changed();
        }
        let due = std::mem::take(&mut self.bounce.tiles_due);
        self.bounce_tiles(&due)?;
        let (w, h) = (self.width(), self.height());
        if panes.first().and_then(|p| p.viewport.pixels(w, h)) != Some([0, 0, w, h]) {
            let output = (self.targets().output.id, self.targets().output.draw);
            self.states.need(&self.frames.list, &[(output.0, Use::ColorTarget)]);
            self.frames.list.clear_target(output.1, [0.0, 0.0, 0.0, 1.0]);
        }
        self.lights.place(scene, time, self.settings.shadows);
        self.outputs.motion.begin(scene, time, outputs);
        let area = |p: &Pane| p.viewport.pixels(w, h);
        let drawn = panes.iter().filter(|p| area(p).is_some()).count();
        self.meter_keep(panes.len());
        for (i, (index, pane, area)) in panes.iter().enumerate().filter_map(|(k, p)| Some((k, p, area(p)?))).enumerate()
        {
            if panes.len() > 1 {
                self.kept.forget(); // each camera has zones of its own: none are kept
            }
            self.draw_pane(scene, (pane, index), area, time, (i == 0, i + 1 == drawn))?;
        }
        if drawn == 0 {
            if !traced && !bounce_rays {
                self.timer.begin(&self.frames);
            }
            (1..4).for_each(|m| self.timer.mark(&self.frames, m));
        }
        self.outputs.motion.end(outputs);
        self.traced = traced;
        // The post time stays open for the UI and text drawn over it (`close_frame`).
        self.frame_open = Some(true);
        let triangles = self.instances.triangles;
        Ok(FrameStats { triangles, on_screen: 0, pixels_shaded: 0, ms: self.timer.last.unwrap_or_default() })
    }

    /// True when this frame traces the sun's shadow: it's on, and the lit view draws sun shadows.
    /// Asked for by the scene (`sun-shadow-rays on`) or `--ray-shadows`, and possible
    /// here: elsewhere the sun's maps draw it, as on any card.
    fn traces(&self, scene: &Scene) -> bool {
        let asked = self.force_rays || scene.env.sun_shadow_rays;
        let drawn = self.settings.view == View::Lit && self.settings.shadows && scene.env.sun_shadows;
        asked && drawn && self.can_trace_shadows()
    }

    /// True when this frame's bounce light probes are traced on the card (`bounce_rays.rs`).
    fn bounce_traces(&self, scene: &Scene) -> bool {
        scene.env.bounce.active() && self.bounce_on_card()
    }

    /// The resource a role names this pane, if it exists.
    fn role(&self, t: Target, zones: bool, masked: bool) -> Option<ResourceId> {
        let targets = self.targets();
        match t {
            Target::SunMaps => self.sun.as_ref().filter(|_| zones).map(|s| s.id),
            Target::SpotMaps => self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty()).map(|s| s.id),
            Target::Depth => Some(targets.depth.id),
            Target::Mask => targets.mask.as_ref().filter(|_| masked).map(|m| m.id),
            Target::Light => Some(targets.light.id),
            Target::Colors => Some(targets.colors.id),
            Target::Meter => self.meter.as_ref().map(|m| m.state),
            Target::Output => Some(targets.output.id),
            Target::AoRaw => targets.ao.as_ref().map(|a| a.0.id),
            Target::Ao => targets.ao.as_ref().map(|a| a.1.id),
        }
    }

    /// Records the barriers a pass's declaration needs.
    pub(super) fn declare(&mut self, decl: &[(Target, Use)], zones: bool, masked: bool) {
        let mut accesses = [(ResourceId(0), Use::ShaderRead); 8];
        let mut n = 0;
        for &(t, u) in decl {
            if let Some(id) = self.role(t, zones, masked) {
                accesses[n] = (id, u);
                n += 1;
            }
        }
        self.states.need(&self.frames.list, &accesses[..n]);
    }

    /// Sets the descriptor tables for the current bindings.
    pub(super) fn flush(&mut self) -> Result<(), String> {
        let t = self.binds.tables(&self.device, &mut self.descriptors, &mut self.frames)?;
        self.frames.list.graphics_table(SRV_TABLE, t.srv);
        self.frames.list.graphics_table(UAV_TABLE, t.uav);
        self.frames.list.graphics_table(UI_TABLE, t.ui);
        Ok(())
    }

    pub(super) fn pso(&mut self, p: Pso) -> Result<(), String> {
        let pso = self.pipes.get(&self.device, p)?;
        self.frames.list.pipeline(pso);
        Ok(())
    }

    /// One instanced draw: every object of one mesh in one pass.
    pub(super) fn draw_batch(&self, instances: &PaneInstances, b: &Batch) {
        let m = self.meshes.meshes[b.mesh].as_ref().expect("only meshes with triangles are batched");
        let uvs = match &m.uvs {
            Some(u) => VertexBufferView { location: u.address, size: u.bytes as u32, stride: UV_STRIDE },
            None => {
                let z = self.meshes.no_uvs.as_ref().expect("made by sync");
                VertexBufferView { location: z.address, size: 8, stride: 0 }
            }
        };
        let size = m.vertices.bytes as u32;
        let vertices = VertexBufferView { location: m.vertices.address, size, stride: VERTEX_STRIDE };
        let list = &self.frames.list;
        list.index_buffer(&IndexBufferView {
            location: m.indices.address,
            size: m.indices.bytes as u32,
            format: FORMAT_R32_UINT,
        });
        match (b.indirect, instances.culled, self.culled.signature.as_ref()) {
            // Culled on the card: its numbers and counts are in the card's lists (`culling.rs`).
            (Some(offset), Some((lists, args)), Some(signature)) => {
                list.vertex_buffers(0, &[vertices, lists, uvs]);
                list.execute_indirect(signature, 1, self.states.get(args), offset as u64);
            }
            _ => {
                list.vertex_buffers(0, &[vertices, instances.view, uvs]);
                list.draw_indexed(m.index_count, b.count, b.start);
            }
        }
    }

    /// One pane, as `GpuRenderer::draw_pane`.
    fn draw_pane(
        &mut self,
        scene: &Scene,
        (pane, index): (&Pane, usize),
        area: [usize; 4],
        time: f32,
        (first, last): (bool, bool),
    ) -> Result<(), String> {
        // Past the first panes, without auto exposure (as on the CPU), which also sets the pre-exposure.
        let base =
            &crate::camera::Camera { film: crate::render::meter::film_of(&pane.camera.film, index), ..pane.camera };
        let [x, y, w, h] = area.map(|v| v as u32);
        let aspect = w as f32 / h as f32;
        // A temporal camera draws jittered (`taa.rs`); its sun zones come from the camera as it is.
        let temporal = self.settings.antialias
            && self.settings.view == View::Lit
            && base.film.antialiasing == crate::render::taa::Method::Taa;
        let taa_plan = match temporal {
            true => Some(self.taa_plan(index, base, (w as usize, h as usize))?),
            false => None,
        };
        let seen = taa_plan.map(|p| crate::render::taa::jittered(base, p.jitter, (w as usize, h as usize)));
        let camera = seen.as_ref().unwrap_or(base);
        let view_proj = camera.projection(aspect) * camera.view();
        let mut zones = (self.settings.shadows && scene.env.sun_shadows).then(|| Zones::plan(&scene.env, base, aspect));
        let spots = if first { self.lights.shadowed_spheres() } else { Vec::new() };
        let view = self.settings.view;
        // Motion blur (`blur.rs`): this camera against the one it had the frame before, without jitter.
        let blur_plan = (view == View::Lit).then(|| self.blur_plan(index, base, (w as usize, h as usize))).flatten();
        match view {
            View::Lit => crate::render::translucent::order(scene, camera, time, pane.hide, &mut self.see_order),
            _ => self.see_order.clear(),
        }
        self.prepare_particles(scene, (camera, pane.hide), (w as usize, h as usize), time)?;
        // The traced shadow fills the mask, so it draws with the prepass whatever the scene says,
        // and the lit pass reads the mask: the sun's zones are drawn only for the see-through
        // objects, which still sample them (particles and the sky never do). Until some are
        // drawn the maps (64 MB at the default size) aren't even made.
        let traced = self.traces(scene);
        // The fog's light volume reads the maps too (`fog.rs`).
        let fog = crate::gpu::constants::fog_volume_on(&scene.env, camera, view);
        let need_zones = !traced || !self.see_order.is_empty() || (fog && scene.env.fog.lit());
        if traced && self.see_order.is_empty() && need_zones {
            // Only the fog reads them: its own few small zones (`fog::shadow_zones`).
            let held = self.sun.as_ref().map(|s| s.size as usize);
            zones = zones.map(|_| super::fog::shadow_zones(&scene.env, camera, aspect, held));
        }
        let mut redraw = [true; MAX_CASCADES];
        match zones.as_mut() {
            Some(z) if need_zones => {
                if !matches!(&self.sun, Some(s) if s.size as usize == z.size) {
                    if let Some(old) = self.sun.take() {
                        old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
                    }
                    let (device, states, d) = (&self.device, &mut self.states, &mut self.descriptors);
                    self.sun = Some(super::shadows::SunMaps::new(device, states, d, z.size as u32)?);
                    self.sun_maps_made += 1;
                    self.kept.forget();
                }
                redraw = self.kept.plan(z, scene.env.step);
            }
            Some(_) => self.kept.forget(), // the maps aren't drawn this frame, so none can be kept
            None => {}
        }
        let sun_drawn = need_zones && zones.is_some();
        self.occlusion_plan(scene, (index, first), &view_proj, [x, y, w, h])?;
        let frustum = Frustum::new(&view_proj);
        let sun = zones.as_ref().filter(|_| need_zones);
        let views = Views {
            camera: &frustum,
            sun,
            redraw,
            cull: self.cull,
            hide: pane.hide,
            spots: &spots,
            see: &self.see_order,
            lit: view == View::Lit,
            outputs: crate::gpu::gbuffer::wanted(view) || blur_plan.is_some(),
        };
        let plan = self.instances.plan(scene, &self.meshes, &self.images.slots, time, &views);
        // Every object's row on the card first: the numbers below point at them.
        self.sync_objects(time)?;
        let bounce_rays = self.bounce_traces(scene);
        if (traced || bounce_rays) && first {
            // The top level from the rows just made current: refit when only placements moved.
            self.top_from_rows(scene)?;
            if bounce_rays {
                self.trace_bounce(scene, time)?;
            }
        }
        let instances = &mut self.instances;
        let written = match plan {
            Plan::Cpu(total) => {
                self.ring.write_with::<u32>(&self.device, &mut self.frames, total, |out| instances.write(scene, out))?
            }
            Plan::Card => {
                let singles = instances.singles();
                self.ring.write_with::<u32>(&self.device, &mut self.frames, singles, |out| {
                    instances.write_singles_into(out)
                })?
            }
        };
        let mut pane_instances = PaneInstances {
            view: VertexBufferView { location: written.address, size: written.bytes as u32, stride: INSTANCE_STRIDE },
            culled: None,
        };
        if plan == Plan::Card {
            self.cull_on_card(Against { planes: frustum.planes(), zones: sun, redraw, hide: pane.hide })?;
            let (lists, bytes, args) = self.culled.lists().expect("made by cull_on_card");
            let location = self.states.get(lists).address();
            let lists = VertexBufferView { location, size: bytes as u32, stride: INSTANCE_STRIDE };
            pane_instances.culled = Some((lists, args));
        }
        let grid = self.lights.grid(camera, aspect);
        let ring = (&mut self.ring, &mut self.frames, &self.device);
        upload_lights(grid, ring, (&mut self.binds, &self.descriptors, &self.pane_views))?;
        let inputs = FrameInputs {
            env: &scene.env,
            camera,
            view_proj,
            shadow: zones.is_some(),
            view,
            size: (w as usize, h as usize),
            origin: (x as usize, y as usize),
            lights: grid,
            sky: &self.tables.sky,
        };
        // Ambient occlusion and contact shadows need it too (not contact with traced shadows: `gpu::ao`).
        let screen = crate::gpu::ao::screen_passes(scene, view, zones.is_some() && !traced);
        let screened = screen.ao || screen.contact;
        let prepass = ((scene.env.depth_prepass || traced) && view == View::Lit) || screened;
        let masked = prepass && zones.is_some() && view == View::Lit;
        let mut frame = FrameConstants { mask_on: masked as u32 as f32, ..FrameConstants::new(&inputs) };
        frame.ambient[3] = (screen.ao && view == View::Lit) as u32 as f32;
        let frame_at = self.ring.constants(&self.device, &mut self.frames, &frame)?;
        if first {
            if !traced && !bounce_rays {
                self.timer.begin(&self.frames); // a traced frame began it before its structures
            }
            self.draw_spot_tiles(&pane_instances)?;
        }
        // 1. The sun's zones.
        if let Some(z) = zones.as_ref().filter(|_| sun_drawn) {
            self.draw_sun_zones(z, &redraw, &frame, &pane_instances)?;
        }
        if first {
            self.timer.mark(&self.frames, 1);
        }
        // 1b. Occlusion: the early list's depth, its pyramid, the scene culled again (`occlusion.rs`).
        let against = || Against { planes: frustum.planes(), zones: sun, redraw, hide: pane.hide };
        self.occlusion_early(([x, y, w, h], frame_at), against(), &pane_instances)?;
        // 2. The scene: every register the lit shaders read.
        let list = &self.frames.list;
        list.graphics_constants(FRAME_B, frame_at);
        list.graphics_constants(IMAGES_B, self.images.sizes());
        list.topology(4);
        self.bind_scene_views(sun_drawn);
        // 2a. The fog's light volume, lit by the zones just drawn and the lamps (`fog.rs`).
        if fog {
            self.declare(passes::FOG, sun_drawn, masked);
            let grid = crate::render::fog_volume::grid(&scene.env, (w as usize, h as usize));
            let whole = crate::render::fog_volume::grid(&scene.env, (self.width(), self.height()));
            let whole = whole.0 * whole.1 * (whole.2 + 1);
            let constants = super::fog::FogConstants {
                frame: frame_at,
                sun: self.sun.as_ref().filter(|_| sun_drawn).map(|s| s.constants),
                spots: self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty()).map(|s| s.constants),
            };
            let into = (&mut self.frames, &mut self.descriptors, &mut self.binds);
            self.fog.build(&self.device, into, &self.pipes.root, ((grid.0, grid.1, grid.2), whole), constants)?;
        } else if !scene.env.fog.volume(scene.env.fog_density) {
            // No volume for this fog: its buffers go back (`fog.rs`).
            self.fog.release(&mut self.frames, &mut self.descriptors);
        }
        if prepass {
            self.prepass((masked, traced.then_some(&frame)), [x, y, w, h], &pane_instances)?;
        }
        match screened {
            true => self.screen_shadows((&scene.env, camera), [x, y, w, h], screen, (masked, &pane_instances))?,
            false => self.binds.srv(&self.descriptors, super::ao::AO_SLOT, None),
        }
        let lit = view == View::Lit;
        let decl = if lit { passes::LIT } else { passes::DEBUG_VIEW };
        self.declare(decl, sun_drawn, masked);
        let targets = self.targets();
        let drawn =
            if lit { (targets.light.draw, targets.light.read) } else { (targets.colors.draw, targets.colors.read) };
        let depth = targets.depth.draw;
        let list = &self.frames.list;
        list.render_targets(&[drawn.0], Some(depth));
        list.clear_target(drawn.0, [0.0, 0.0, 0.0, 1.0]);
        if !prepass {
            list.clear_depth(depth, 1.0);
        }
        list.viewport(x, y, w, h);
        let mask_view = self.targets().mask.as_ref().filter(|_| masked).map(|m| m.read);
        self.binds.srv(&self.descriptors, MASK_SLOT, mask_view);
        self.flush()?;
        let mut current = None;
        // The normals, roughness and motion views draw the scene with its outputs instead (`outputs.rs`).
        let outputs = crate::gpu::gbuffer::wanted(view);
        let batches = if outputs { 0 } else { self.instances.scene.len() };
        for i in 0..batches {
            let b = self.instances.scene[i];
            let pso = match (lit, b.textured, prepass) {
                (false, _, false) if b.cutout => Pso::DebugCut,
                (false, _, true) if b.cutout => Pso::DebugCutEqual,
                (true, _, false) if b.cutout => Pso::TexturedCut,
                (true, _, true) if b.cutout => Pso::TexturedCutEqual,
                (false, _, false) => Pso::Debug,
                (false, _, true) => Pso::DebugEqual,
                (true, false, false) => Pso::Lit,
                (true, true, false) => Pso::Textured,
                (true, false, true) => Pso::LitEqual,
                (true, true, true) => Pso::TexturedEqual,
            };
            if current != Some(pso) {
                self.pso(pso)?;
                current = Some(pso);
            }
            self.draw_batch(&pane_instances, &b);
        }
        if outputs {
            self.draw_outputs(&pane_instances, (index, view_proj), [x, y, w, h])?;
        }
        if last {
            self.timer.mark(&self.frames, 2);
        }
        // 3. The sky, then the see-through objects and particles over the light.
        if lit {
            self.declare(passes::OVER_LIGHT, sun_drawn, masked);
            let list = &self.frames.list;
            list.render_targets(&[drawn.0], Some(self.targets().depth_read_only));
            self.pso(Pso::Sky)?;
            self.frames.list.draw(3, 1, 0, 0);
            self.draw_see_through(&pane_instances, sun_drawn)?;
            // What moved in the world, for motion blur (`blur.rs`).
            if let Some(plan) = blur_plan.as_ref().filter(|p| Self::blur_wants_objects(p)) {
                self.blur_objects(&pane_instances, plan, [x, y, w, h])?;
            }
        }
        // 3b. Occlusion's probe while it is off: what shows, and is it worth it (`occlusion.rs`).
        self.occlusion_after(against())?;
        if last {
            self.timer.mark(&self.frames, 3);
        }
        // 3b. Temporal anti-aliasing: the light into the history and back (`taa.rs`).
        if let Some(plan) = &taa_plan {
            self.taa_resolve(index, plan, [x, y, w, h])?;
        }
        // 3c. Depth of field (`dof.rs`).
        if let Some(plan) = crate::render::dof::Plan::of(camera, (w as usize, h as usize)).filter(|_| lit) {
            self.dof(&plan, [x, y, w, h])?;
        }
        // 3d. Motion blur (`blur.rs`).
        if let Some(plan) = &blur_plan {
            self.blur(plan, [x, y, w, h])?;
        }
        // 4. Tone map (auto exposure's meter and the bloom's levels first).
        if lit {
            let film = camera.film;
            let lens = crate::render::lens::View::of(&film.lens, (w as usize, h as usize), camera.fov_y, time);
            self.tone_map(&film, lens.as_ref(), (index, time), [x, y, w, h], frame_at)?;
        } else if outputs {
            self.show_outputs([x, y, w, h])?;
        }
        // 5. FXAA or a copy into the output.
        let fxaa = self.settings.antialias && lit && camera.film.antialiasing == crate::render::taa::Method::Fxaa;
        self.post(if fxaa { Pso::Fxaa } else { Pso::Copy }, [x, y, w, h])?;
        // 6. The boxes and marks over the pane (`ui.rs`).
        self.pane_overlay(scene, &view_proj, time, [x, y, w, h])
    }

    /// Binds what every scene pass reads: the sun's zones, the spot tiles, images, tables, lights.
    fn bind_scene_views(&mut self, zones: bool) {
        let d = &self.descriptors;
        let b = &mut self.binds;
        b.srv(d, SUN_SLOT, self.sun.as_ref().filter(|_| zones).map(|s| s.read));
        let spots = self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty());
        b.srv(d, SPOTS_SLOT, spots.map(|s| s.read));
        for g in 0..16 {
            let views = self.images.group_views(g);
            b.srv(d, super::images::FIRST_SLOT + g, views.map(|v| v.0));
            b.srv(d, super::images::DATA_SLOT + g, views.map(|v| v.1));
        }
        b.srv(d, super::images::PLACES_SLOT, self.images.places_view());
        let (rows, dfg) = self.tables.views();
        b.srv(d, super::tables::SLOT, rows);
        b.srv(d, super::tables::SLOT + 1, Some(dfg));
        for (k, view) in self.bounce.views().into_iter().enumerate() {
            b.srv(d, super::bounce::SLOT + k, view);
        }
        let list = &self.frames.list;
        if let Some(sun) = self.sun.as_ref().filter(|_| zones) {
            list.graphics_constants(SUN_B, sun.constants);
        }
        if let Some(s) = spots {
            list.graphics_constants(SPOTS_B, s.constants);
        }
    }
}

/// Uploads a pane's light lists into the ring and binds them (t21..t23); unbinds them without lights.
fn upload_lights(
    grid: Option<&crate::render::clusters::LightGrid>,
    (ring, frames, device): (&mut super::ring::Ring, &mut super::frames::Frames, &Device),
    (binds, d, pane_views): (&mut super::descriptors::Binds, &super::descriptors::Descriptors, &[CpuHandle; 3]),
) -> Result<(), String> {
    let Some(grid) = grid else {
        for r in 0..3 {
            binds.srv(d, LIGHTS_SLOT + r, None);
        }
        return Ok(());
    };
    // The three lists share one reservation, so the views all land in the buffer they were
    // written to: were the ring to grow between separate writes, the earlier offsets would
    // point into the new buffer.
    let items: &[u32] = if grid.items.is_empty() { &[0] } else { &grid.items };
    let cells = super::as_bytes(&grid.cells);
    let bytes = [grid.lamps.len() as u64 * 64, cells.len() as u64, items.len() as u64 * 4];
    let starts = [0, bytes[0].next_multiple_of(16), (bytes[0].next_multiple_of(16) + bytes[1]).next_multiple_of(16)];
    let total = (starts[2] + bytes[2]) as usize;
    let written = ring.write_with::<u8>(device, frames, total, |out| {
        for (l, lamp) in grid.lamps.iter().enumerate() {
            let rows = crate::gpu::lights::rows(lamp);
            out[l * 64..l * 64 + 64].copy_from_slice(super::as_bytes(&rows));
        }
        out[starts[1] as usize..][..cells.len()].copy_from_slice(cells);
        out[starts[2] as usize..][..items.len() * 4].copy_from_slice(super::as_bytes(items));
    })?;
    let buffer = ring.buffer();
    let lists = [(FORMAT_R32G32B32A32_FLOAT, 16), (FORMAT_R32G32_UINT, 8), (FORMAT_R32_UINT, 4)];
    for (i, (format, size)) in lists.into_iter().enumerate() {
        let desc = SrvDesc::buffer(format, (written.offset + starts[i]) / size, (bytes[i] / size).max(1) as u32);
        device.shader_view(Some(buffer), &desc, pane_views[i]);
        binds.srv(d, LIGHTS_SLOT + i, Some(pane_views[i]));
    }
    // The views were rewritten in place: tables made from them before are stale.
    binds.changed();
    Ok(())
}
