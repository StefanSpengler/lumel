//! One frame and one pane on Vulkan, in the order `gpu12/frame.rs` draws
//! them: uploads, then per pane the culling (on the CPU, or on the card in a
//! big world), the spot tiles (first pane), the sun's zones, the prepass and
//! mask (traced or from the maps), the lit pass or a debug view, the sky,
//! see-through objects and particles, bloom, the tone map and post. Each
//! pass first declares what it uses (`gpu12::usage::passes`).

use super::binds::{Constants, View};
use super::pipelines::{Pso, INSTANCE_STRIDE, UV_STRIDE, VERTEX_STRIDE};
use super::record::Attach;
use super::ring::Ring;
use super::VulkanRenderer;
use crate::gpu::constants::{FrameConstants, FrameInputs};
use crate::gpu::cull::Frustum;
use crate::gpu::culling::Against;
use crate::gpu::instances::{Batch, Instances, Plan, Views};
use crate::gpu12::usage::passes::{self, Target};
use crate::gpu12::usage::{ResourceId, Use};
use crate::render::cascades::{Zones, MAX_CASCADES};
use crate::render::{FrameStats, Pane, View as Shown};
use crate::scene::Scene;
use crate::sys::vulkan::*;

/// Registers of the frame's shared views (as `shaders.hlsl` names them).
const SUN_SLOT: usize = 0;
const LIGHTS_SLOT: usize = 21;
const SPOTS_SLOT: usize = 24;
const MASK_SLOT: usize = 60;
pub const LIGHT_SLOT: usize = 1;
/// Constant buffers: b0 frame, b1 images, b2 spots, b4 draw, b5 sun, b6 sun grid.
pub const FRAME_B: usize = 0;
pub const IMAGES_B: usize = 1;
pub const SPOTS_B: usize = 2;
pub const DRAW_B: usize = 4;
pub const SUN_B: usize = 5;
pub const GRID_B: usize = 6;

/// Where this pane's instances are: the numbers the CPU wrote into the ring,
/// and, culled on the card, the packed lists and the draw arguments.
#[derive(Clone, Copy)]
pub struct PaneInstances {
    pub buffer: Handle,
    pub offset: u64,
    pub culled: Option<(Handle, Handle)>,
}

impl VulkanRenderer {
    /// Draws one frame through every pane in order, as `D3d12Renderer::render_panes`.
    pub fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String> {
        if crate::gpu::gbuffer::wanted(self.settings.view) {
            return Err(format!("--vulkan doesn't draw the {:?} view yet", self.settings.view));
        }
        if self.settings.boxes {
            return Err("--vulkan doesn't draw --boxes yet".into());
        }
        self.begin_frame()?;
        let another_scene = self.meshes.sync(&mut self.gpu, scene)?;
        if another_scene {
            self.instances = Instances::default();
        }
        self.trim_taa(panes.len());
        self.taa.iter_mut().for_each(|p| p.begin_frame(another_scene));
        let traced = self.traces(scene);
        self.traced = traced;
        let bounce_rays = scene.env.bounce.active() && self.bounce_on_card();
        self.bounce.rays = bounce_rays;
        if traced || bounce_rays {
            // The structures the sun's and bounce light's rays go through, timed with the shadows:
            // refit when only placements moved. A first build waits for its compacted sizes.
            self.timer.begin(&mut self.gpu)?;
            self.structures(scene, time, (true, false))?;
        }
        self.images.sync(&mut self.gpu, scene)?;
        let tables = self.tables.as_mut().expect("made with the renderer");
        tables.sync(&mut self.gpu, &mut self.ring, scene)?;
        self.sync_sky()?;
        self.sync_bounce(scene, time, bounce_rays)?;
        self.bounce_tiles_due()?;
        let (w, h) = (self.width() as u32, self.height() as u32);
        if panes.first().and_then(|p| p.viewport.pixels(w as usize, h as usize)) != Some([0, 0, w as usize, h as usize])
        {
            let output = self.targets_ref().output;
            self.need(&[(output.id, Use::ColorTarget)])?;
            self.targets(
                Some(Attach { id: output.id, view: output.view, clear: Some([0.0, 0.0, 0.0, 1.0]) }),
                None,
                false,
            )?;
            self.end_rendering();
        }
        self.lights.place(scene, time, self.settings.shadows);
        let area = |p: &Pane| p.viewport.pixels(w as usize, h as usize);
        let drawn = panes.iter().filter(|p| area(p).is_some()).count();
        self.meter_keep(panes.len());
        if bounce_rays && drawn > 0 {
            // The probes the plan left, through the top level just built (the first pane's work).
            self.trace_bounce(scene, time)?;
        }
        for (i, (index, pane, area)) in panes.iter().enumerate().filter_map(|(k, p)| Some((k, p, area(p)?))).enumerate()
        {
            if panes.len() > 1 {
                self.kept.forget(); // each camera has zones of its own: none are kept
            }
            self.draw_pane(scene, (pane, index), area, time, (i == 0, i + 1 == drawn))?;
        }
        self.end_rendering();
        if drawn == 0 {
            if !traced && !bounce_rays {
                self.timer.begin(&mut self.gpu)?;
            }
            for m in 1..4 {
                self.timer.mark(&mut self.gpu, m)?;
            }
        }
        self.timer.mark(&mut self.gpu, 4)?;
        self.timer.end(&self.gpu);
        self.gpu.submit()?;
        self.timer.collect(&self.gpu);
        let triangles = self.instances.triangles;
        Ok(FrameStats { triangles, on_screen: 0, pixels_shaded: 0, ms: self.timer.last.unwrap_or_default() })
    }

    /// Starts a frame: the next slot (once the card is done with it), its ring part and descriptor pools.
    pub(super) fn begin_frame(&mut self) -> Result<(), String> {
        self.end_rendering();
        self.gpu.begin()?;
        self.rec = Default::default();
        self.ring.begin(self.gpu.frames.slot);
        self.binds.begin(&self.gpu, self.gpu.frames.slot)
    }

    /// True when this frame traces the sun's shadow: it's on, and the lit view draws sun shadows.
    fn traces(&self, scene: &Scene) -> bool {
        let asked = self.force_rays || scene.env.sun_shadow_rays;
        let drawn = self.settings.view == Shown::Lit && self.settings.shadows && scene.env.sun_shadows;
        asked && drawn && self.can_trace_shadows()
    }

    /// The resource a role names this pane, if it exists.
    fn role(&self, t: Target, zones: bool, masked: bool) -> Option<ResourceId> {
        let targets = self.targets_ref();
        match t {
            Target::SunMaps => self.sun.as_ref().filter(|_| zones).map(|s| s.maps.id),
            Target::SpotMaps => self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty()).map(|s| s.maps.id),
            Target::Depth => Some(targets.depth.id),
            Target::Mask => targets.mask.as_ref().filter(|_| masked).map(|m| m.id),
            Target::Light => Some(targets.light.id),
            Target::Colors => Some(targets.colors.id),
            Target::Meter => self.meter.as_ref().map(|m| m.state.id),
            Target::Output => Some(targets.output.id),
            Target::AoRaw => targets.ao.map(|a| a.0.id),
            Target::Ao => targets.ao.map(|a| a.1.id),
        }
    }

    /// Records the barriers a pass's declaration needs.
    pub(super) fn declare(&mut self, decl: &[(Target, Use)], zones: bool, masked: bool) -> Result<(), String> {
        let mut accesses = [(ResourceId(0), Use::ShaderRead); 8];
        let mut n = 0;
        for &(t, u) in decl {
            if let Some(id) = self.role(t, zones, masked) {
                accesses[n] = (id, u);
                n += 1;
            }
        }
        self.need(&accesses[..n])
    }

    /// One instanced draw: every object of one mesh in one pass.
    pub(super) fn draw_batch(&mut self, instances: &PaneInstances, b: &Batch) -> Result<(), String> {
        let m = self.meshes.meshes[b.mesh].as_ref().expect("only meshes with triangles are batched");
        let uvs = match &m.uvs {
            Some(u) => (u.handle, 0, UV_STRIDE),
            None => (self.meshes.no_uvs.as_ref().expect("made by sync").handle, 0, 0),
        };
        let (vertices, indices, count) = ((m.vertices.handle, 0, VERTEX_STRIDE), m.indices.handle, m.index_count);
        self.index_buffer(indices, 0)?;
        match (b.indirect, instances.culled) {
            // Culled on the card: its numbers and counts are in the card's lists (`culling.rs`).
            (Some(offset), Some((lists, args))) => {
                self.vertex_buffers(&[vertices, (lists, 0, INSTANCE_STRIDE), uvs])?;
                self.draw_indexed_indirect(args, offset as u64)
            }
            _ => {
                self.vertex_buffers(&[vertices, (instances.buffer, instances.offset, INSTANCE_STRIDE), uvs])?;
                self.draw_indexed(count, b.count, b.start)
            }
        }
    }

    /// One pane, as `D3d12Renderer::draw_pane`.
    fn draw_pane(
        &mut self,
        scene: &Scene,
        (pane, index): (&Pane, usize),
        area: [usize; 4],
        time: f32,
        (first, last): (bool, bool),
    ) -> Result<(), String> {
        let base =
            &crate::camera::Camera { film: crate::render::meter::film_of(&pane.camera.film, index), ..pane.camera };
        let [x, y, w, h] = area.map(|v| v as u32);
        let aspect = w as f32 / h as f32;
        // A temporal camera draws jittered (`taa.rs`); its sun zones come from the camera as it is.
        let temporal = self.settings.antialias
            && self.settings.view == Shown::Lit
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
        match view {
            Shown::Lit => crate::render::translucent::order(scene, camera, time, pane.hide, &mut self.see_order),
            _ => self.see_order.clear(),
        }
        self.prepare_particles(scene, (camera, pane.hide), (w as usize, h as usize), time)?;
        // The traced shadow fills the mask, so the sun's zones are drawn only for the
        // see-through objects, which still sample them.
        let traced = self.traces(scene);
        // The fog's light volume reads the maps too (`fog.rs`).
        let fog = crate::gpu::constants::fog_volume_on(&scene.env, camera, view);
        let need_zones = !traced || !self.see_order.is_empty() || (fog && scene.env.fog.lit());
        if traced && self.see_order.is_empty() && need_zones {
            // Only the fog reads them: its own few small zones (`gpu12::fog::shadow_zones`).
            let held = self.sun.as_ref().map(|s| s.size as usize);
            zones = zones.map(|_| crate::gpu12::fog::shadow_zones(&scene.env, camera, aspect, held));
        }
        let mut redraw = [true; MAX_CASCADES];
        match zones.as_mut() {
            Some(z) if need_zones => {
                if !matches!(&self.sun, Some(s) if s.size as usize == z.size) {
                    if let Some(old) = self.sun.take() {
                        old.release(&mut self.states, &mut self.gpu);
                    }
                    self.sun = Some(super::shadows::SunMaps::new(&mut self.gpu, &mut self.states, z.size as u32)?);
                    self.sun_maps_made += 1;
                    self.kept.forget();
                }
                redraw = self.kept.plan(z, scene.env.step);
            }
            Some(_) => self.kept.forget(),
            None => {}
        }
        let sun_drawn = need_zones && zones.is_some();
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
            lit: view == Shown::Lit,
            outputs: false,
        };
        let plan = self.instances.plan(scene, &self.meshes, &self.images.slots, time, &views);
        // Every object's row on the card first: the numbers below point at them.
        self.sync_objects(time)?;
        let instances = &mut self.instances;
        let written = match plan {
            Plan::Cpu(total) => {
                self.ring.write_with::<u32>(&mut self.gpu, total, 16, |out| instances.write(scene, out))?
            }
            Plan::Card => {
                let singles = instances.singles();
                self.ring.write_with::<u32>(&mut self.gpu, singles, 16, |out| instances.write_singles_into(out))?
            }
        };
        let mut pane_instances = PaneInstances { buffer: written.buffer, offset: written.offset, culled: None };
        if plan == Plan::Card {
            self.cull_on_card(Against { planes: frustum.planes(), zones: sun, redraw, hide: pane.hide })?;
            let (lists, _, args) = self.culled.lists().expect("made by cull_on_card");
            pane_instances.culled = Some((self.states.buffer(lists).handle, self.states.buffer(args).handle));
        }
        let grid = self.lights.grid(camera, aspect);
        let align = self.gpu.limits.min_texel_buffer_offset_alignment.max(16);
        upload_lights(grid, (&mut self.ring, &mut self.gpu, &mut self.binds), align)?;
        let inputs = FrameInputs {
            env: &scene.env,
            camera,
            view_proj,
            shadow: zones.is_some(),
            view,
            size: (w as usize, h as usize),
            origin: (x as usize, y as usize),
            lights: grid,
            sky: &self.tables.as_ref().expect("made with the renderer").sky,
        };
        // Ambient occlusion and contact shadows need it too (not contact with traced shadows: `gpu::ao`).
        let screen = crate::gpu::ao::screen_passes(scene, view, zones.is_some() && !traced);
        let screened = screen.ao || screen.contact;
        let prepass = ((scene.env.depth_prepass || traced) && view == Shown::Lit) || screened;
        let masked = prepass && zones.is_some() && view == Shown::Lit;
        let mut frame = FrameConstants { mask_on: masked as u32 as f32, ..FrameConstants::new(&inputs) };
        frame.ambient[3] = (screen.ao && view == Shown::Lit) as u32 as f32;
        let frame = frame;
        let frame_at = self.ring.constants(&mut self.gpu, &frame)?;
        if first {
            if !traced && !self.bounce.rays {
                self.end_rendering();
                self.timer.begin(&mut self.gpu)?; // a traced frame began it before its structures
            }
            self.draw_spot_tiles(&pane_instances)?;
        }
        // 1. The sun's zones.
        if let Some(z) = zones.as_ref().filter(|_| sun_drawn) {
            self.draw_sun_zones(z, &redraw, &frame, &pane_instances)?;
        }
        if first {
            self.timer.mark(&mut self.gpu, 1)?;
        }
        // 2. The scene: every register the lit shaders read.
        self.binds.cbv(FRAME_B, Some(Constants::ring(frame_at)));
        self.binds.cbv(IMAGES_B, self.images.sizes());
        self.bind_scene_views(sun_drawn);
        // 2a. The fog's light volume, lit by the zones just drawn and the lamps (`fog.rs`).
        if fog {
            self.declare(passes::FOG, sun_drawn, masked)?;
            let grid = crate::render::fog_volume::grid(&scene.env, (w as usize, h as usize));
            let whole = crate::render::fog_volume::grid(&scene.env, (self.width(), self.height()));
            self.build_fog((grid.0, grid.1, grid.2), whole.0 * whole.1 * (whole.2 + 1))?;
        } else if !scene.env.fog.volume(scene.env.fog_density) {
            // No volume for this fog: its buffers go back (`fog.rs`).
            self.release_fog();
        }
        if prepass {
            self.prepass((masked, traced.then_some(&frame)), [x, y, w, h], &pane_instances)?;
        }
        match screened {
            true => self.screen_shadows((&scene.env, camera), [x, y, w, h], screen, masked)?,
            false => self.binds.srv(super::ao::AO_SLOT, View::None),
        }
        let lit = view == Shown::Lit;
        self.declare(if lit { passes::LIT } else { passes::DEBUG_VIEW }, sun_drawn, masked)?;
        let t = self.targets_ref();
        let (drawn, depth) = (if lit { t.light } else { t.colors }, t.depth);
        let color = Attach { id: drawn.id, view: drawn.view, clear: Some([0.0, 0.0, 0.0, 1.0]) };
        let depth_clear = (!prepass).then_some([1.0, 0.0, 0.0, 0.0]);
        self.targets(Some(color), Some(Attach { id: depth.id, view: depth.view, clear: depth_clear }), false)?;
        self.viewport(x, y, w, h)?;
        let mask_view = self.targets_ref().mask.filter(|_| masked).map(|m| m.view);
        self.binds.srv(MASK_SLOT, mask_view.map_or(View::None, |v| View::Image(v, LAYOUT_SHADER_READ_ONLY)));
        let mut current = None;
        for i in 0..self.instances.scene.len() {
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
            self.draw_batch(&pane_instances, &b)?;
        }
        if last {
            self.timer.mark(&mut self.gpu, 2)?;
        }
        // 3. The sky, then the see-through objects and particles over the light.
        if lit {
            self.declare(passes::OVER_LIGHT, sun_drawn, masked)?;
            let (l, d) = (Attach { clear: None, ..color }, Attach { id: depth.id, view: depth.view, clear: None });
            self.targets(Some(l), Some(d), true)?;
            self.viewport(x, y, w, h)?;
            self.pso(Pso::Sky)?;
            self.draw(3, 1, 0, 0)?;
            self.draw_see_through(&pane_instances)?;
        }
        if last {
            self.timer.mark(&mut self.gpu, 3)?;
        }
        // 3b. Temporal anti-aliasing: the light into the history and back (`taa.rs`).
        if let Some(plan) = &taa_plan {
            self.taa_resolve(index, plan, [x, y, w, h])?;
        }
        // 3c. Depth of field (`dof.rs`).
        if let Some(plan) = crate::render::dof::Plan::of(camera, (w as usize, h as usize)).filter(|_| lit) {
            self.dof(&plan, [x, y, w, h])?;
        }
        // 4. Tone map (auto exposure's meter and the bloom's levels first).
        if lit {
            let film = camera.film;
            let lens = crate::render::lens::View::of(&film.lens, (w as usize, h as usize), camera.fov_y, time);
            self.tone_map(&film, lens.as_ref(), (index, time), [x, y, w, h], frame_at)?;
        }
        // 5. FXAA or a copy into the output.
        let fxaa = self.settings.antialias && lit && camera.film.antialiasing == crate::render::taa::Method::Fxaa;
        self.post(if fxaa { Pso::Fxaa } else { Pso::Copy }, [x, y, w, h])
    }

    /// Binds what every scene pass reads: the sun's zones, the spot tiles, images, tables, lights.
    fn bind_scene_views(&mut self, zones: bool) {
        let depth = |v: Handle| View::Image(v, LAYOUT_DEPTH_READ_ONLY);
        let sun = self.sun.as_ref().filter(|_| zones);
        self.binds.srv(SUN_SLOT, sun.map_or(View::None, |s| depth(s.maps.read)));
        self.binds.cbv(SUN_B, sun.and_then(|s| s.constants).map(Constants::ring));
        let spots = self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty());
        self.binds.srv(SPOTS_SLOT, spots.map_or(View::None, |s| depth(s.maps.read)));
        self.binds.cbv(SPOTS_B, spots.and_then(|s| s.constants).map(Constants::ring));
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        for g in 0..16 {
            let views = self.images.group_views(g);
            self.binds.srv(super::images::FIRST_SLOT + g, views.map_or(View::None, |v| read(v.0)));
            self.binds.srv(super::images::DATA_SLOT + g, views.map_or(View::None, |v| read(v.1)));
        }
        self.binds.srv(super::images::PLACES_SLOT, self.images.places_view().map_or(View::None, View::Texel));
        let (rows, dfg) = self.tables.as_ref().expect("made with the renderer").views();
        self.binds.srv(super::tables::SLOT, rows.map_or(View::None, View::Texel));
        self.binds.srv(super::tables::SLOT + 1, View::Texel(dfg));
        self.bind_bounce();
    }
}

/// Uploads a pane's light lists into the ring and binds them (t21..t23) through typed views
/// made on the ring for this frame; unbinds them without lights.
fn upload_lights(
    grid: Option<&crate::render::clusters::LightGrid>,
    (ring, gpu, binds): (&mut Ring, &mut super::context::Gpu, &mut super::binds::Binds),
    align: u64,
) -> Result<(), String> {
    let Some(grid) = grid else {
        for r in 0..3 {
            binds.srv(LIGHTS_SLOT + r, View::None);
        }
        return Ok(());
    };
    // The three lists share one reservation, so the views all land in the buffer they were
    // written to (a growing ring moves later writes into a new buffer).
    let items: &[u32] = if grid.items.is_empty() { &[0] } else { &grid.items };
    let cells = super::as_bytes(&grid.cells);
    let bytes = [grid.lamps.len().max(1) as u64 * 64, cells.len().max(8) as u64, items.len() as u64 * 4];
    let starts =
        [0, bytes[0].next_multiple_of(align), (bytes[0].next_multiple_of(align) + bytes[1]).next_multiple_of(align)];
    let total = (starts[2] + bytes[2]) as usize;
    let written = ring.write_with::<u8>(gpu, total, align, |out| {
        out.fill(0);
        for (l, lamp) in grid.lamps.iter().enumerate() {
            let rows = crate::gpu::lights::rows(lamp);
            out[l * 64..l * 64 + 64].copy_from_slice(super::as_bytes(&rows));
        }
        out[starts[1] as usize..][..cells.len()].copy_from_slice(cells);
        out[starts[2] as usize..][..items.len() * 4].copy_from_slice(super::as_bytes(items));
    })?;
    let lists = [(FORMAT_R32G32B32A32_SFLOAT, 16), (FORMAT_R32G32_UINT, 8), (FORMAT_R32_UINT, 4)];
    for (i, (format, size)) in lists.into_iter().enumerate() {
        let range = (bytes[i] / size).max(1) * size;
        let view = gpu.device.buffer_view(written.buffer, format, written.offset + starts[i], range)?;
        gpu.retire(Kind::BufferView, view); // destroyed once this frame is done with it
        binds.srv(LIGHTS_SLOT + i, View::Texel(view));
    }
    Ok(())
}
