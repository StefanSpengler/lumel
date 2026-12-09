//! The graphics card renderer: draws the same picture as [`crate::render::Renderer`]
//! with Direct3D 11, so the processor only says what to draw.
//!
//! One frame, in order. First the CPU culls: it picks the objects each pass
//! can see, groups them by mesh and streams their numbers (`instances.rs`);
//! their rows stay on the card (`objects.rs`). Big worlds in a lit view cull
//! on the card instead, one indirect draw per mesh and pass (`culling.rs`).
//! Then the GPU passes, one instanced draw per mesh and pass:
//! 1. shadows: the depth of the casters in each of the sun's zones, a slice each (`sun_shadows.rs`)
//! 2. scene: the objects in the camera's view, lit by `shaders.hlsl` into the
//!    RGBA16F light target, pre-exposed as on the CPU (`pre_exposure` in the
//!    frame constants; a debug view: straight into the 8-bit colors),
//!    their images read from one texture array per size (`textures.rs`).
//!    With the prepass on, first their depth alone and the sun's shadow mask
//!    (`shadow_mask.rs`); before them, when the fog scatters light, its
//!    light volume (`fog.rs`); when a view wants them, the lit pass also writes
//!    each pixel's normal, roughness and motion (`gbuffer.rs`)
//! 3. sky: one screen-sized triangle at the far plane, only where nothing was drawn;
//!    then the see-through objects, one draw per object and side, blended over the light,
//!    with the particles between them (`particles.rs`); then the composite slot (`foundations.rs`);
//!    then a temporal camera's anti-aliasing (`taa.rs`; it drew jittered)
//! 4. tone map: auto exposure's meter if on, the bloom's levels if on (`bloom.rs`),
//!    then the light into 8-bit colors (`tone.rs`); the normals, roughness
//!    and motion views draw their numbers instead (`gbuffer.rs`)
//! 5. post: FXAA (or a plain copy) into the output: a window or an offscreen texture
//! 6. overlay: the boxes and labels, if on
//! 7. UI: menus and HUD rectangles, when asked ([`GpuRenderer::draw_ui`], `ui.rs`)
//!
//! Text goes on afterwards when the caller asks ([`GpuRenderer::draw_text`], `text.rs`).
//!
//! Several cameras in one frame ([`GpuRenderer::render_panes`], as `render::panes`
//! does on the CPU): the spot tiles once, then the sun's zones (they follow
//! the camera) and steps 2 to 6 again per camera
//! with the D3D viewport set to its part of the window, the frame constants
//! (`origin`, `width`, `height`) saying where that part is so the sky and
//! FXAA count pixels from its corner and FXAA never reads past its edge; each
//! camera's instances are culled against its own view (orthographic ones
//! too: the planes come from any view-projection) and leave out its hidden layers.
//!
//! The CPU renderer stays the exact reference: the same scene, camera and
//! settings give a picture within a few levels of it (tests/gpu.rs). Every
//! pass is timed on the card ([`GpuRenderer::times`]). Windows only.
//!
//! # The frame in detail
//!
//! `GpuRenderer::render(scene, camera, time)`. The CPU uploads new meshes
//! once (`meshes.rs`), fills the frame constant buffer, culls every object's
//! sphere against the camera's and the sun's view volumes, and writes the
//! numbers of all visible objects into one instance stream with one map
//! (`instances.rs`); each object's row (placement, pattern) stays on the
//! card and only changed rows go up (`objects.rs`, spinners `spin.rs`). Each mesh
//! is then one `DrawIndexedInstanced` per pass (StartInstanceLocation picks
//! its slice). No heap allocation per frame (a test counts them). Meshes stay
//! on the card while `Scene::meshes_id` stays the same; another scene (a
//! reloaded scene file) or an added mesh uploads them again and resets the
//! instance cache.
//!
//! 1. shadow: per sun zone, every shadow-casting object that can reach it,
//!    depth only, into its slice (`vs_sun_shadow`, the zone's grid in the
//!    frame's `light_vp` and b6: `render::sun_grid`), with the CPU's matrices (`render::cascades`).
//!    Before them, in the first pane, the spot shadow tiles whose key
//!    changed (`spot_shadows.rs`, the CPU's plan), with `vs_shadow` too.
//! 2. scene: every object in view with `vs_scene` and `ps_lit` (the same
//!    lighting as `shading::shade`, the zone lookup of `render::sun_shadows`) or `ps_debug`.
//!    Point lights and spotlights: the CPU lists them per cluster of the
//!    view (`lights.rs`), and `ps_lit` loops its pixel's cluster's list.
//! 3. sky: one screen-sized triangle at the far plane (`ps_sky`), drawn only
//!    where depth is still empty; skipped in debug views (they stay black).
//!    Then the see-through objects in the CPU's order (`render::translucent`):
//!    each its own instance, a closed one's inside (front faces culled) then
//!    its outside, `ps_lit_see` / `ps_textured_see` with its opacity in the
//!    `Draw` constants (b4), SRC_ALPHA / INV_SRC_ALPHA blending, depth tested
//!    and not written. Casters with a lighter shadow are drawn one by one
//!    after the others in the shadow and spot passes with `ps_shadow_cells`.
//! 4. tone map (lit view): with auto exposure on, `cs_meter` and `cs_adapt`
//!    (the view's ev stays on the card), then `ps_tone` reads the light and
//!    writes the 8-bit colors (`tone.rs`, the CPU's `render::tone`).
//! 5. post: `ps_fxaa` (a port of `post::fxaa`) or `ps_copy` into the output:
//!    a window's swap chain or an offscreen texture that `pixels()` reads back.
//! 6. overlay: the boxes as quads from `render::overlay::boxes`.
//!
//! Images: `textures.rs` uploads the scene's images once (again when
//! `Scene::textures` holds other `Arc`s), one array per (width, height, mip
//! count), and binds them every scene pass; each instance carries its
//! pattern, tile, layer and group (`Instance::new`), so a mesh is still one
//! draw. Matrices are uploaded as they are (`row_major` in HLSL). The vertex
//! shaders turn OpenGL-style clip z into Direct3D's with `z = (z + w) / 2`.
//! Triangles are counter-clockwise like the CPU (`FrontCounterClockwise`),
//! and screen-sized triangles draw with culling off.
//!
//! # Files
//!
//! - `mod.rs`: GpuRenderer (headless or for a window), the frame's passes, present, pixels
//! - `shaders.hlsl`: every shader: scene, shadow, sky, tone map and meter,
//!   FXAA, debug views, overlay, text, UI
//! - `constants.rs`: FrameConstants, Instance (per-object data), placement:
//!   byte-exact mirrors of the HLSL
//! - `pipeline.rs`: shader bytecode embedded from build.rs (SHADERS), input
//!   layouts, fixed states, buffers
//! - `cull.rs`: Frustum (sphere against view-volume planes), object_radius
//! - `culling.rs`: culling on the card for big worlds: groups, `cs_cull_*` passes, indirect draw arguments
//! - `cutout.rs`: alpha cutout: the shaders each pass draws cutout groups with, depth draws that switch to them
//! - `occlusion.rs`: occlusion culling on top of it: the early list, the depth pyramid, two phases
//! - `instances_card.rs`: a frame culled on the card: the single draws the CPU still lists
//! - `instances.rs`: per frame: cull, group by mesh, upload every instance in one map
//! - `lights.rs`: ViewLights: the frame's point lights and spotlights, each
//!   view's cluster lists (`render::clusters`) uploaded as typed buffers t21-t23
//! - `sun_shadows.rs`: GpuSunShadows: the sun's zones as one depth texture
//!   array (t0) and their numbers (b5), made again when the resolution changes
//! - `spot_shadows.rs`: GpuSpotShadows: the spot shadow tiles as one depth
//!   texture array (t24) and their matrices (b2), slices drawn again by key
//! - `targets.rs`: SceneTargets (light RGBA16F, colors, depth),
//!   Output (window or offscreen), read back (pixels, light)
//! - `tone.rs`: GpuTone: the Tone constants (b3), auto exposure's bins (u0)
//!   and each view's ev (u1 / t25), the meter and tone map passes
//! - `materials.rs`: GpuMaterials: every object's material row
//!   (`render::materials`, t40) and the split-sum table (`render::brdf`, t41)
//! - `taa.rs`, `taa.hlsl`: temporal anti-aliasing: each pane's two history
//!   textures, the resolve and sharpen passes (b9; `render::taa` plans them)
//! - `foundations.rs`: what the lighting's building blocks keep (the mask,
//!   the outputs, the frame before) and the composite slot
//! - `shadow_mask.rs`: the depth prepass and the sun's shadow mask (R8, t60)
//! - `ao.rs`: ambient occlusion (R8, t65) and contact shadows (into the mask) from the prepass's depth
//! - `gbuffer.rs`: each pixel's normal and roughness (R10G10B10A2, t61) and
//!   motion (RG16F, t62), the frame before (b7, vertex slots 3 and 4), their views
//! - `meshes.rs`: vertex (position, normal, UV) and index buffers and the
//!   radius per MeshId, uploaded once
//! - `textures.rs`: GpuTextures: one sRGB Texture2DArray per image size
//!   (t2..t17, at most 16), each image's (group, layer), the sizes (b1), the
//!   trilinear wrap sampler (s0)
//! - `overlay.rs`: the boxes overlay as quads (same lines and labels as `render/overlay.rs`)
//! - `particles.rs`: GpuParticles: the CPU's sprites of a pane as instances,
//!   drawn between the see-through objects with the scene's depth read at t26
//! - `text.rs`: GpuText: text::quads drawn by ps_text_zero/add (coverage
//!   target) and ps_text (blend over a copy of the picture); R8_UINT atlases,
//!   uploaded again by version
//! - `timer.rs`: GPU timestamps per pass -> PassTimes
//! - `objects.rs`: every object's instance row kept on the card, only changed rows uploaded
//! - `spin.rs`: spinning objects' placements worked out on the card from the time
//! - `warm.rs`: [`warm_up`]: the device and everything not sized by the
//!   picture, made on another thread while the program loads the scene
//! - `ui.rs`: draw_ui: a ui::Frame's parts in order, panels as alpha-blended
//!   rectangles (vs_ui/ps_ui) and text through draw_text: the same pixels as the CPU
//! - `ui_shapes.rs`: GpuShapes: the UI's rounded boxes, rings, shadows,
//!   gradients and images (vs_ui_shape/ps_ui_shape, t28-t32), and group saves
//!   and restores: `ui::shape`'s whole-number maths, to the bit
//! - `fog.rs`: GpuFog: the fog's light volume (`cs_fog_light`, `cs_fog_sum`,
//!   t74/t75, u7), built per pane after the sun's zones
//! - `atmosphere.rs`: GpuSky: the physical sky's constants (b10), the CPU's
//!   transmittance and multiple-scattering tables (t71, t72) and the
//!   sky-view table cs_sky_view marches when its inputs change (t70, u2)
//! - `bounce.rs`: GpuBounce: bounce light's probes (traced on the processor,
//!   `render::bounce`), the slice that changed uploaded (t80, t83) and made
//!   into the tiles the lit shading reads (t81, t82, `cs_bounce_atlas`)
//!
//! # When it goes wrong
//!
//! - `tests/gpu.rs` fails: the message names the view and how many pixels
//!   differ. `shot a.png --view NAME`, `shot b.png --view NAME --gpu`, then
//!   `diff a.png b.png --out red.png` and look at where. Usually the shader
//!   and the Rust code no longer do the same maths, or a constant buffer
//!   field moved on one side only.
//! - The card draws nothing or garbage: run with `LUMEL_GPU_DEBUG=1` (needs
//!   the Windows "Graphics Tools" optional feature; messages print to stderr
//!   as `gpu ...`). A shader that doesn't compile fails `cargo build` (the
//!   build script names the entry and line). Compare struct layouts and
//!   vtable slot numbers in `sys` against the Windows SDK headers.
//! - No graphics card or a broken driver: the renderer falls back to WARP by
//!   itself (`adapter` says "Microsoft Basic Render Driver"); `--software`
//!   forces it.

// `pub(crate)`: the Direct3D 12 renderer (`gpu12`) shares their CPU side.
pub(crate) mod ao;
pub(crate) mod atmosphere;
pub(crate) mod bloom;
pub(crate) mod bounce;
pub(crate) mod constants;
pub(crate) mod cull;
pub(crate) mod culling;
mod cutout;
pub(crate) mod fog;
mod foundations;
pub(crate) mod gbuffer;
pub(crate) mod instances;
pub(crate) mod lights;
pub(crate) mod materials;
mod meshes;
pub(crate) mod objects;
pub(crate) mod occlusion;
pub(crate) mod overlay;
mod particles;
pub(crate) mod pipeline;
mod shadow_mask;
pub(crate) mod spin;
pub(crate) mod spot_shadows;
pub(crate) mod sun_shadows;
pub(crate) mod taa;
mod targets;
pub(crate) mod text;
pub(crate) mod textures;
mod timer;
pub(crate) mod tone;
pub(crate) mod ui;
pub(crate) mod ui_shapes;
mod warm;

pub use occlusion::OcclusionCounts;
pub use warm::{settle as settle_warm_up, warm_up};

use crate::camera::Camera;
use crate::render::cascades::Zones;
use crate::render::spot_shadows::TILE_SIZE;
use crate::render::{FrameStats, Pane, PassTimes, RenderSettings, View};
use crate::scene::Scene;
use crate::sys::d3d11::*;
use crate::sys::dxgi::STATUS_OCCLUDED;
use ao::screen_passes;
use constants::{bytes_of, FrameConstants, FrameInputs};
use cull::Frustum;
use instances::{Batch, Instances, Views, INSTANCE_STRIDE};
use meshes::Meshes;
use pipeline::{Pipeline, INSTANCE_SLOT, OVERLAY_STRIDE, SCENE_STRIDE, UV_SLOT, UV_STRIDE};
use std::ffi::c_void;
use targets::{Output, SceneTargets};
use textures::GpuTextures;
use timer::Timer;

/// How to make the device.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuOptions {
    /// Use WARP, Windows' software rasterizer, even if a graphics card works.
    pub software: bool,
    /// Turn on the Direct3D debug layer and collect its messages (slower).
    pub debug: bool,
}

pub struct GpuRenderer {
    pub settings: RenderSettings,
    device: Device,
    ctx: Context,
    pipe: Pipeline,
    scene_targets: SceneTargets,
    /// The sun's zones, made the first time they are drawn (`sun_shadows.rs`).
    sun: Option<sun_shadows::GpuSunShadows>,
    /// What each zone's slice was drawn as, for zones that keep it (`render::zone_keep`).
    kept: crate::render::zone_keep::Kept,
    output: Option<Output>,
    meshes: Meshes,
    instances: Instances,
    textures: GpuTextures,
    /// Every object's material and the split-sum table (`materials.rs`).
    materials: materials::GpuMaterials,
    cull: bool,
    timer: Timer,
    /// A frame's timestamps are open: its post time goes on through the UI
    /// and text drawn after it, until the frame is shown, read or a new one starts.
    timing: bool,
    overlay: Option<(Buffer, usize)>,
    /// The UI's vertex buffer and its size in bytes ([`GpuRenderer::draw_ui`]).
    ui: Option<(Buffer, usize)>,
    upload: Option<(Texture2d, ShaderView, u32, u32)>,
    /// Made the first time text is drawn.
    text: Option<text::GpuText>,
    /// Made the first time the UI draws a shape or a group (`ui_shapes.rs`).
    shapes: Option<ui_shapes::GpuShapes>,
    adapter: String,
    software: bool,
    /// Point lights and spotlights: where they are and each view's lists (`lights.rs`).
    lights: lights::ViewLights,
    /// The spot shadow tiles, made the first time a spot casts shadows (`spot_shadows.rs`).
    spots: Option<spot_shadows::GpuSpotShadows>,
    /// The tone map pass and each view's auto exposure (`tone.rs`).
    tone: tone::GpuTone,
    /// The glow's levels, made the first time a film has bloom (`bloom.rs`).
    bloom: Option<bloom::GpuBloom>,
    /// The pane's see-through objects in drawing order (`render::translucent::order`), kept.
    see_order: Vec<crate::render::translucent::Translucent>,
    /// The pane's particles as the CPU works them out (`render::particles`), kept.
    sprites: crate::render::particles::Prepared,
    /// Made the first time a pane has particles (`particles.rs`).
    particles: Option<particles::GpuParticles>,
    /// The prepass, the sun's shadow mask, the per-pixel outputs (`foundations.rs`).
    found: foundations::Foundations,
    /// The physical sky's constants and tables (`atmosphere.rs`).
    sky: atmosphere::GpuSky,
    /// Temporal anti-aliasing's history per pane (`taa.rs`).
    taa: taa::GpuTaa,
    /// The fog's light volume, made the first time a view builds one (`fog.rs`).
    fog: Option<fog::GpuFog>,
    /// Bounce light's probes, traced on the processor and uploaded (`bounce.rs`).
    bounce: bounce::GpuBounce,
}

impl GpuRenderer {
    /// A renderer whose frames stay on the card until [`GpuRenderer::pixels`] reads them.
    pub fn headless(
        width: usize,
        height: usize,
        settings: RenderSettings,
        options: GpuOptions,
    ) -> Result<Self, String> {
        Self::new(settings, options, width, height, |device| Output::offscreen(device, width as u32, height as u32))
    }

    /// A renderer that shows its frames on the window `hwnd` (see [`GpuRenderer::present`]).
    ///
    /// # Safety
    /// `hwnd` must be a window that stays open as long as the renderer.
    pub unsafe fn for_window(
        hwnd: *mut c_void,
        width: usize,
        height: usize,
        settings: RenderSettings,
        options: GpuOptions,
    ) -> Result<Self, String> {
        Self::new(settings, options, width, height, |device| unsafe {
            Output::window(device, hwnd, width as u32, height as u32)
        })
    }

    fn new(
        settings: RenderSettings,
        options: GpuOptions,
        width: usize,
        height: usize,
        output: impl FnOnce(&Device) -> Result<Output, String>,
    ) -> Result<Self, String> {
        assert!(width > 0 && height > 0, "the picture needs at least one pixel");
        // Started early by `warm_up` if the program asked for it (`warm.rs`).
        let core = warm::take(options).unwrap_or_else(|| kept_core(options))?;
        let warm::Core { device, ctx, software, adapter, pipe, timer, textures, materials, tone } = core;
        Ok(GpuRenderer {
            settings,
            scene_targets: SceneTargets::new(&device, width as u32, height as u32)?,
            sun: None,
            kept: Default::default(),
            output: Some(output(&device)?),
            timer,
            timing: false,
            meshes: Meshes::default(),
            instances: Instances::default(),
            textures,
            materials,
            cull: true,
            overlay: None,
            ui: None,
            upload: None,
            text: None,
            shapes: None,
            lights: lights::ViewLights::default(),
            spots: None,
            tone,
            bloom: None,
            see_order: Vec::new(),
            sprites: Default::default(),
            particles: None,
            found: Default::default(),
            sky: atmosphere::GpuSky::new(&device)?,
            taa: Default::default(),
            fog: None,
            bounce: Default::default(),
            pipe,
            adapter,
            software,
            device,
            ctx,
        })
    }

    pub fn width(&self) -> usize {
        self.scene_targets.width as usize
    }

    pub fn height(&self) -> usize {
        self.scene_targets.height as usize
    }

    /// The graphics card's name ("Microsoft Basic Render Driver" for WARP).
    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    /// Bounce light's probes traced so far (on the processor; tests hold the update rules to it).
    pub fn bounce_traced(&self) -> usize {
        self.bounce.probes.traced
    }

    /// True when drawing on WARP, Windows' software rasterizer.
    pub fn software(&self) -> bool {
        self.software
    }

    /// Times of each pass of the newest frame the card has finished
    /// (`geometry` is 0: it is part of the scene pass, in `pixels`).
    pub fn times(&self) -> Option<PassTimes> {
        self.timer.last
    }

    /// Waits until the card has finished every frame and returns the last one's
    /// times. Fails if the card stops answering (for example after a driver reset).
    pub fn finish(&mut self) -> Result<Option<PassTimes>, String> {
        self.close_timing();
        self.timer.wait(&self.ctx)?;
        Ok(self.timer.last)
    }

    /// How many frames have been drawn: the newest one's number.
    pub fn frames_drawn(&self) -> u64 {
        self.timer.begun
    }

    /// Sends every frame drawn so far to the card, as a window's present
    /// does, then waits until it has finished frame number `frame` (and
    /// older ones), so a timed run keeps at most one frame in flight, as the
    /// window does. Without the send, a headless frame's commands could sit
    /// half sent and its timestamps would count the wait.
    pub fn wait_for_frame(&mut self, frame: u64) -> Result<(), String> {
        self.ctx.flush();
        self.timer.wait_for(&self.ctx, frame)
    }

    /// Each finished frame's whole time on the card since the last call:
    /// (frame number, ms), oldest first; only the newest 64 are kept.
    pub fn take_frame_times(&mut self) -> Vec<(u64, f32)> {
        self.timer.take_done()
    }

    /// The average pass times of every frame finished since the last call.
    pub fn take_average_times(&mut self) -> Option<PassTimes> {
        self.timer.take_average()
    }

    /// Ends the open frame's timestamps: its post time ran from the tone
    /// map through post, boxes, UI and text, up to here.
    fn close_timing(&mut self) {
        if std::mem::take(&mut self.timing) {
            self.timer.mark(&self.ctx, 4);
            self.timer.end(&self.ctx);
        }
    }

    /// Culling (on unless turned off) skips objects wholly outside the
    /// camera's view or a sun zone's map. Off draws every object: the
    /// same picture, slower; for tests and for measuring what culling saves.
    pub fn set_culling(&mut self, on: bool) {
        self.cull = on;
    }

    /// Errors and warnings from the debug layer since the last call (empty without it).
    pub fn debug_messages(&self) -> Vec<String> {
        self.device.messages()
    }

    /// Draws one frame of `scene` from `camera` at animation `time` into the
    /// output. The card doesn't count triangles on screen or pixels shaded,
    /// so those are 0 in the stats; `ms` is the newest finished frame's times.
    pub fn render(&mut self, scene: &Scene, camera: &Camera, time: f32) -> Result<FrameStats, String> {
        self.render_panes(scene, &[Pane::full(*camera)], time)
    }

    /// Draws one frame through every pane in order, as
    /// `Renderer::render_panes` does: the spot tiles once for the frame, then
    /// per pane its sun zones, the scene, sky, post and boxes inside its viewport (post
    /// reads only that viewport's pixels), later panes over earlier ones,
    /// black where none draws. With several panes, `ms.pixels` and `ms.post`
    /// span from the shadow pass to the last pane's scene and post.
    pub fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> Result<FrameStats, String> {
        self.close_timing();
        let another_scene = self.meshes.sync(&self.device, &self.ctx, scene)?;
        if another_scene {
            // Another scene (a reloaded scene file): what was kept of the old one is no use.
            self.instances = Instances::default();
        }
        self.taa.begin_frame(another_scene);
        let (w, h) = (self.scene_targets.width, self.scene_targets.height);
        self.textures.sync(&self.device, scene)?;
        self.materials.sync(&self.device, &self.ctx, scene)?;
        self.sky.sync(&self.ctx, &self.materials.sky)?;
        let work = (scene, &self.materials.sky, time, self.settings.threads.max(1));
        self.bounce.sync(&self.device, &self.ctx, work)?;
        let full = [0, 0, w as usize, h as usize];
        if panes.first().and_then(|p| p.viewport.pixels(w as usize, h as usize)) != Some(full) {
            let output = self.output.as_ref().expect("an output exists outside resize");
            self.ctx.clear_target(output.view(), [0.0, 0.0, 0.0, 1.0]);
        }
        self.lights.place(scene, time, self.settings.shadows);
        let outputs = gbuffer::wanted(self.settings.view);
        self.found.motion.begin(scene, time, outputs);
        let area = |p: &Pane| p.viewport.pixels(w as usize, h as usize);
        let drawn = panes.iter().filter(|p| area(p).is_some()).count();
        self.tone.keep(panes.len());
        for (i, (index, pane, area)) in panes.iter().enumerate().filter_map(|(k, p)| Some((k, p, area(p)?))).enumerate()
        {
            if panes.len() > 1 {
                self.kept.forget(); // each camera has zones of its own: none are kept
            }
            self.draw_pane(scene, (pane, index), area, time, (i == 0, i + 1 == drawn))?;
        }
        if drawn == 0 {
            self.timer.begin(&self.ctx)?;
            self.timer.mark(&self.ctx, 1);
            self.timer.mark(&self.ctx, 2);
            self.timer.mark(&self.ctx, 3);
        }
        self.ctx.ps_shader_views(0, &[None, None]);
        self.found.motion.end(outputs);
        // The post time stays open for the UI and text (`close_timing`).
        self.timing = true;

        let triangles = self.instances.triangles;
        Ok(FrameStats { triangles, on_screen: 0, pixels_shaded: 0, ms: self.timer.last.unwrap_or_default() })
    }

    /// One pane (and its place in the frame's list, which keeps its auto
    /// exposure): culls and uploads its instances, then (the frame's `first`
    /// pane only) the spot tiles, then its sun zones, scene, sky, tone map, post and boxes
    /// inside `area` (x, y, width, height in pixels). The pass timestamps are
    /// taken once a frame: the shadow's in the first pane (later panes' zones
    /// count in the scene's), the scene's and sky's in the `last`.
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
        let view_proj = camera.projection(w as f32 / h as f32) * camera.view();
        // The sun's zones follow this pane's camera: the CPU's plan, as it is,
        // and the same zones kept from earlier steps (`render::zone_keep`).
        let mut zones = (self.settings.shadows && scene.env.sun_shadows)
            .then(|| Zones::plan(&scene.env, base, w as f32 / h as f32));
        let mut redraw = [true; crate::render::cascades::MAX_CASCADES];
        if let Some(z) = &mut zones {
            if !matches!(&self.sun, Some(s) if s.size as usize == z.size) {
                self.sun = None; // the old array goes before the new one is made
                self.sun = Some(sun_shadows::GpuSunShadows::new(&self.device, z.size as u32)?);
                self.kept.forget();
            }
            redraw = self.kept.plan(z, scene.env.step);
        }
        // The spot tiles are drawn once a frame, in the first pane.
        let spots = if first { self.lights.shadowed_spheres() } else { Vec::new() };
        let view = self.settings.view;
        match view {
            View::Lit => crate::render::translucent::order(scene, camera, time, pane.hide, &mut self.see_order),
            _ => self.see_order.clear(),
        }
        self.prepare_particles(scene, (camera, pane.hide), (w as usize, h as usize), time)?;
        self.occlusion_plan(scene, (index, first), &view_proj, [x, y, w, h])?;
        let frustum = Frustum::new(&view_proj);
        let views = Views {
            camera: &Frustum::new(&view_proj),
            sun: zones.as_ref(),
            redraw,
            cull: self.cull,
            hide: pane.hide,
            spots: &spots,
            see: &self.see_order,
            lit: view == View::Lit,
            outputs: gbuffer::wanted(view),
        };
        let images = &self.textures.slots;
        self.instances.prepare(&self.device, &self.ctx, scene, &self.meshes, images, time, views)?;
        self.ctx.vs_shader_views(objects::SLOT, &[self.instances.objects.view()]);
        let lights = self.lights.view(&self.device, &self.ctx, camera, w as f32 / h as f32)?;
        let inputs = FrameInputs {
            env: &scene.env,
            camera,
            view_proj,
            shadow: zones.is_some(),
            view,
            size: (w as usize, h as usize),
            origin: (x as usize, y as usize),
            lights,
            sky: &self.materials.sky,
        };
        // A lit view draws the depth first if the prepass is on, and with
        // the sun's zones the lit pass then reads their shadow from the mask.
        // Ambient occlusion and contact shadows need it too (`ao.rs`); their views show their pictures.
        let passes = screen_passes(&scene.env, view, zones.is_some());
        let screen = passes.ao || passes.contact;
        let prepass = (scene.env.depth_prepass && view == View::Lit) || screen;
        let masked = prepass && zones.is_some() && view == View::Lit;
        let mut frame = FrameConstants { mask_on: masked as u32 as f32, ..FrameConstants::new(&inputs) };
        frame.ambient[3] = (passes.ao && view == View::Lit) as u32 as f32;
        self.ctx.write_buffer(&self.pipe.frame, bytes_of(&frame))?;
        if first {
            // The frame's clock starts once the first uploads are made, as it always did.
            self.timer.begin(&self.ctx)?;
            // 0. Spot shadow tiles whose key changed (they write their own
            // matrices into the frame's constants, so those go back after).
            if self.draw_spot_tiles()? {
                self.ctx.write_buffer(&self.pipe.frame, bytes_of(&frame))?;
            }
        }
        let ctx = &self.ctx;
        ctx.ps_shader_views(0, &[None, None]);
        ctx.vs_constant_buffers(0, &[&self.pipe.frame]);
        ctx.ps_constant_buffers(0, &[&self.pipe.frame]);
        ctx.input_layout(Some(&self.pipe.scene_layout));
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.blend_state(None);
        if let Some(buffer) = self.instances.buffer() {
            ctx.vertex_buffer(INSTANCE_SLOT, buffer, INSTANCE_STRIDE);
        }

        // 1. The sun's zones, each through its matrix into its slice (the
        // frame's constants go back after).
        if let Some(z) = &zones {
            self.draw_sun_zones(z, &redraw, &frame)?;
        }
        if first {
            self.timer.mark(&self.ctx, 1);
        }
        // 1b. Occlusion: the early list's depth, its pyramid, the scene culled again (`occlusion.rs`).
        let against = culling::Against { planes: frustum.planes(), zones: zones.as_ref(), redraw, hide: pane.hide };
        self.occlusion_early([x, y, w, h], against)?;

        // 2. The scene: light for the tone map, or a debug view's colors as they are.
        // The zones' maps are read from here on: they must not stay bound as the depth target.
        self.ctx.render_targets(&[], None);
        let sun = self.sun.as_ref().filter(|_| zones.is_some());
        self.ctx.ps_shader_views(0, &[sun.map(|s| &s.view)]);
        if let Some(sun) = sun {
            self.ctx.ps_constant_buffers(sun_shadows::CONSTANTS_SLOT, &[&sun.constants]);
        }
        // 2a. The fog's light volume, lit by the zones just drawn and the lamps (`fog.rs`).
        if constants::fog_volume_on(&scene.env, camera, view) {
            self.build_fog(&scene.env, (w as usize, h as usize))?;
        } else {
            self.drop_fog_unless(&scene.env);
        }
        // 2b. The depth prepass and the sun's shadow mask (`shadow_mask.rs`).
        if prepass {
            self.prepass(masked, [x, y, w, h])?;
        }
        // 2b. Ambient occlusion and contact shadows from that depth (`ao.rs`).
        if screen {
            self.screen_shadows(&scene.env, camera, [x, y, w, h], passes)?;
        }
        // The normals, roughness and motion views: the lit pass writes its outputs too (`gbuffer.rs`).
        let outputs = gbuffer::wanted(view);
        if outputs {
            self.bind_outputs(&gbuffer::PaneOutputs { index, view_proj })?;
        }
        let ctx = &self.ctx;
        let targets = &self.scene_targets;
        let drawn = if view == View::Lit || outputs { &targets.light_target } else { &targets.color_target };
        if !outputs {
            ctx.render_targets(&[drawn], Some(&targets.depth));
        }
        ctx.clear_target(drawn, [0.0, 0.0, 0.0, 1.0]);
        if !prepass {
            ctx.clear_depth(&self.scene_targets.depth, 1.0);
        }
        ctx.viewport_at(x, y, w, h);
        ctx.rasterizer_state(&self.pipe.cull_back);
        match self.found.pipe.as_ref().filter(|_| prepass) {
            Some(p) => ctx.depth_state(&p.depth_equal),
            None => ctx.depth_state(&self.pipe.depth_write),
        }
        if let Some(mask) = self.found.mask.as_ref().filter(|_| masked) {
            ctx.ps_shader_views(shadow_mask::SLOT, &[Some(&mask.view)]);
        }
        ctx.vs_shader(&self.pipe.vs_scene);
        ctx.ps_shader(Some(if view == View::Lit { &self.pipe.ps_lit } else { &self.pipe.ps_debug }));
        if let Some(spots) = self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty()) {
            ctx.ps_shader_views(spot_shadows::SLOT, &[Some(&spots.view)]);
            ctx.ps_constant_buffers(spot_shadows::CONSTANTS_SLOT, &[&spots.constants]);
        }
        ctx.ps_shader_views(textures::FIRST_SLOT, &self.textures.views());
        ctx.ps_shader_views(materials::SLOT, &self.materials.views());
        ctx.ps_shader_views(textures::PLACES_SLOT, &self.textures.places_view());
        ctx.ps_shader_views(textures::DATA_SLOT, &self.textures.data_views());
        ctx.ps_constant_buffers(1, &[&self.textures.sizes]);
        ctx.ps_samplers(0, &[&self.textures.sampler]);
        // Textured and cutout groups switch to their shaders and back (debug
        // views draw all alike, but cutouts through their alpha test).
        let mut kind = (false, false);
        if outputs {
            self.draw_with_outputs();
        }
        for b in self.instances.scene.iter().filter(|_| !outputs) {
            let wants = (b.textured && view == View::Lit, b.cutout);
            if wants != kind {
                kind = wants;
                let (pipe, lit) = (&self.pipe, view == View::Lit);
                let (vs, ps) = match kind {
                    (_, true) => (&pipe.vs_textured, if lit { &pipe.cut.ps_lit } else { &pipe.cut.ps_debug }),
                    (true, false) => (&pipe.vs_textured, &pipe.ps_textured),
                    (false, false) => (&pipe.vs_scene, if lit { &pipe.ps_lit } else { &pipe.ps_debug }),
                };
                self.ctx.vs_shader(vs);
                self.ctx.ps_shader(Some(ps));
            }
            self.draw_batch(b);
        }
        if last {
            self.timer.mark(&self.ctx, 2);
        }

        // 3. The sky, where nothing was drawn (debug views keep black).
        let ctx = &self.ctx;
        if view == View::Lit {
            ctx.depth_state(&self.pipe.depth_empty);
            // The screen-sized triangle winds clockwise; it must not be culled.
            ctx.rasterizer_state(&self.pipe.cull_none);
            ctx.input_layout(None);
            ctx.vs_shader(&self.pipe.vs_full);
            ctx.ps_shader(Some(&self.pipe.ps_sky));
            ctx.draw(3, 0);
            // 3b. See-through objects, over the sky (`render::translucent`).
            self.draw_see_through()?;
        }
        // 3c. Occlusion's probe while it is off: what shows, and is it worth it (`occlusion.rs`).
        let against = culling::Against { planes: frustum.planes(), zones: zones.as_ref(), redraw, hide: pane.hide };
        self.occlusion_after(against)?;
        if last {
            self.timer.mark(&self.ctx, 3);
        }

        // 3c. The composite slot: lighting pictures into the light (`foundations.rs`; none yet).
        if view == View::Lit {
            self.composite();
        }
        // 3d. Temporal anti-aliasing: the light into the history and back (`taa.rs`).
        if let Some(plan) = &taa_plan {
            self.taa_resolve(index, plan, [x, y, w, h])?;
        }

        // 4. Tone map: the light (and auto exposure's meter) into display colors;
        // the outputs' views show their numbers instead (`gbuffer.rs`).
        if view == View::Lit {
            let film = camera.film;
            let lens = crate::render::lens::View::of(&film.lens, (w as usize, h as usize), camera.fov_y, time);
            self.tone_map(&film, lens.as_ref(), index, time, [x, y, w, h])?;
        } else if outputs {
            self.show_outputs([x, y, w, h]);
        }

        // 5. Anti-aliasing (or a copy) into the output.
        let fxaa = self.settings.antialias
            && view == View::Lit
            && camera.film.antialiasing == crate::render::taa::Method::Fxaa;
        self.post(if fxaa { Post::Fxaa } else { Post::Copy }, [x, y, w, h]);

        // 6. Boxes (the viewport is still the pane's).
        if self.settings.boxes {
            let overlay = crate::render::overlay::boxes(scene, &view_proj, time, w as usize, h as usize);
            self.draw_overlay(&overlay::vertices(&overlay, w as usize, h as usize))?;
        }
        if !scene.marks.is_empty() {
            let marks = crate::render::overlay::marks(&scene.marks, &view_proj, w as usize, h as usize);
            self.draw_overlay(&overlay::vertices(&marks, w as usize, h as usize))?;
        }
        // The next pane draws into the picture post just read.
        self.ctx.ps_shader_views(0, &[None, None]);
        Ok(())
    }

    /// Shows a finished picture made elsewhere (the CPU renderer's
    /// `0x00RRGGBB` pixels, `width` x `height`) in the output.
    pub fn show_pixels(&mut self, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
        assert_eq!(pixels.len(), width * height, "picture has the wrong size");
        let (w, h) = (width as u32, height as u32);
        if !matches!(self.upload, Some((_, _, uw, uh)) if (uw, uh) == (w, h)) {
            let (tex, view) = targets::upload_texture(&self.device, w, h)?;
            self.upload = Some((tex, view, w, h));
        }
        let (tex, _, _, _) = self.upload.as_ref().expect("made above");
        let bytes = unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), pixels.len() * 4) };
        self.ctx.update_texture(tex, bytes, w * 4)?;
        self.post(Post::Upload, [0, 0, w, h]);
        self.ctx.ps_shader_views(0, &[None, None]);
        Ok(())
    }

    /// Draws text over the output's finished picture (after [`GpuRenderer::render`]
    /// or [`GpuRenderer::show_pixels`], before [`GpuRenderer::present`]): the
    /// same pixels as `Renderer::draw_text` (the rule is in `text::draw`).
    pub fn draw_text(
        &mut self,
        glyphs: &mut crate::text::Glyphs,
        items: &[crate::text::TextDraw],
    ) -> Result<(), String> {
        if self.text.is_none() {
            self.text = Some(text::GpuText::new(&self.device)?);
        }
        let output = self.output.as_ref().expect("an output exists outside resize");
        // The output is always the size of the scene targets (see `resize`).
        let size = (self.scene_targets.width, self.scene_targets.height);
        let states = (&self.pipe.cull_none, &self.pipe.depth_off);
        let text = self.text.as_mut().expect("made above");
        text.draw(&self.device, &self.ctx, (output.texture(), output.view()), size, states, glyphs, items)
    }

    /// How many glyph atlases the card holds (no more than the `Glyphs` drawn last keeps).
    pub fn text_atlases(&self) -> usize {
        self.text.as_ref().map_or(0, text::GpuText::atlases)
    }

    /// Waits until the window can take another frame (at most 100 ms), so the
    /// next frame starts, and reads input, as late as possible: one frame of
    /// lag, not three. Returns at once for a headless renderer.
    pub fn wait_for_window(&self) {
        if let Some(Output::Window { chain, .. }) = &self.output {
            chain.wait(100);
        }
    }

    /// The window's newest shown frame: its present number and the clock time
    /// (`sys::win32::qpc_now`) of the refresh that showed it.
    pub fn last_shown(&self) -> Option<(u32, i64)> {
        match &self.output {
            Some(Output::Window { chain, .. }) => chain.last_shown(),
            _ => None,
        }
    }

    /// How many frames the window has presented (the newest one's number).
    pub fn present_count(&self) -> Option<u32> {
        match &self.output {
            Some(Output::Window { chain, .. }) => chain.present_count(),
            _ => None,
        }
    }

    /// Puts the frame on the window. `vsync` waits for the monitor's next
    /// refresh. `Ok(false)` when the window can't be seen (minimized or
    /// covered). Offscreen: nothing to do.
    pub fn present(&mut self, vsync: bool) -> Result<bool, String> {
        self.close_timing();
        let Some(Output::Window { chain, .. }) = &self.output else { return Ok(true) };
        match chain.present(vsync as u32, 0) {
            STATUS_OCCLUDED => Ok(false),
            hr if hr < 0 => Err(format!(
                "the graphics card stopped drawing (error 0x{:08X}, reason 0x{:08X})",
                hr as u32,
                self.device.removed_reason() as u32
            )),
            _ => Ok(true),
        }
    }

    /// The output's pixels, `0x00RRGGBB`, row by row from the top. Waits for the card.
    pub fn pixels(&mut self) -> Result<Vec<u32>, String> {
        self.close_timing();
        let output = self.output.as_ref().expect("an output exists outside resize");
        targets::read_pixels(
            &self.device,
            &self.ctx,
            output.texture(),
            self.scene_targets.width,
            self.scene_targets.height,
        )
    }

    /// The last lit frame's light before the tone map, four halves a pixel,
    /// pre-exposed (as [`crate::render::Renderer::light`]). Waits for the card.
    pub fn light(&mut self) -> Result<Vec<u64>, String> {
        self.close_timing();
        let t = &self.scene_targets;
        targets::read_light(&self.device, &self.ctx, &t.light, t.width, t.height)
    }

    /// Changes the picture size (the window was resized).
    pub fn resize(&mut self, width: usize, height: usize) -> Result<(), String> {
        let (w, h) = (width.max(1) as u32, height.max(1) as u32);
        if (w, h) == (self.scene_targets.width, self.scene_targets.height) {
            return Ok(());
        }
        self.ctx.clear_state();
        let output = self.output.take().expect("an output exists outside resize");
        self.output = Some(output.resize(&self.device, w, h)?);
        self.scene_targets = SceneTargets::new(&self.device, w, h)?;
        Ok(())
    }

    /// One instanced draw: every object of one mesh in one pass.
    /// Draws the spot shadow tiles whose key changed (`render::spot_shadows`),
    /// each with every caster near a shadowed spot. True if it drew any
    /// (the frame's constants then hold the last tile's matrix).
    fn draw_spot_tiles(&mut self) -> Result<bool, String> {
        let tiles = self.lights.tiles();
        if tiles.is_empty() {
            return Ok(false);
        }
        if self.spots.is_none() {
            self.spots = Some(spot_shadows::GpuSpotShadows::new(&self.device)?);
        }
        let stale = self.spots.as_mut().expect("made above").update(&self.ctx, tiles)?;
        if stale.is_empty() {
            return Ok(false);
        }
        let (ctx, spots, size) = (&self.ctx, self.spots.as_ref().expect("made above"), TILE_SIZE as u32);
        ctx.ps_shader_views(spot_shadows::SLOT, &[None]);
        ctx.vs_constant_buffers(0, &[&self.pipe.frame]);
        ctx.input_layout(Some(&self.pipe.scene_layout));
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        if let Some(buffer) = self.instances.buffer() {
            ctx.vertex_buffer(INSTANCE_SLOT, buffer, INSTANCE_STRIDE);
        }
        ctx.viewport(size, size);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.depth_state(&self.pipe.depth_write);
        ctx.vs_shader(&self.pipe.vs_shadow);
        ctx.ps_shader(None);
        let cut = (&self.pipe.cut.vs_shadow, &self.pipe.cut.ps_shadow);
        for t in stale {
            let constants = FrameConstants { light_vp: constants::flat(&tiles[t].light_vp), ..Default::default() };
            ctx.write_buffer(&self.pipe.frame, bytes_of(&constants))?;
            ctx.render_targets(&[], Some(spots.slice(t)));
            ctx.clear_depth(spots.slice(t), 1.0);
            self.draw_depth(&self.instances.spot, &self.pipe.vs_shadow, cut);
            self.draw_cells(&self.instances.spot_cells)?;
        }
        Ok(true)
    }

    /// The casters with a lighter shadow into the bound depth map, one by
    /// one: each writes only the pattern cells it covers (`ps_shadow_cells`).
    fn draw_cells(&self, draws: &[instances::CellsDraw]) -> Result<(), String> {
        if draws.is_empty() {
            return Ok(());
        }
        let (ctx, see) = (&self.ctx, &self.pipe.see);
        ctx.ps_shader(Some(&see.ps_cells));
        ctx.ps_constant_buffers(pipeline::DRAW_SLOT, &[&see.draw]);
        for d in draws {
            ctx.write_buffer(&see.draw, bytes_of(&[0.0, d.cells as f32, 0.0, 0.0f32]))?;
            self.draw_batch(&d.batch);
        }
        ctx.ps_shader(None);
        Ok(())
    }

    /// The see-through objects in view over the light, in drawing order:
    /// each closed one's inside, then its outside, blended, depth tested
    /// and not written. The scene pass's targets, views and samplers are still bound.
    fn draw_see_through(&self) -> Result<(), String> {
        if self.instances.see.is_empty() && self.sprites.is_empty() {
            return Ok(());
        }
        let (ctx, see) = (&self.ctx, &self.pipe.see);
        let bind = || {
            ctx.input_layout(Some(&self.pipe.scene_layout));
            if let Some(buffer) = self.instances.buffer() {
                ctx.vertex_buffer(INSTANCE_SLOT, buffer, INSTANCE_STRIDE);
            }
            ctx.depth_state(&see.depth_test);
            ctx.blend_state(Some(&see.over));
            ctx.ps_constant_buffers(pipeline::DRAW_SLOT, &[&see.draw]);
        };
        bind();
        // Particles go between the objects by their rank: the object's place in `see_order`.
        let (mut next, mut rank) = (0, 0);
        for d in &self.instances.see {
            while self.see_order.get(rank).is_some_and(|t| t.index as u32 != d.object) {
                rank += 1;
            }
            if self.particles_until(&mut next, rank) {
                bind();
            }
            let (vs, ps) = match d.batch.textured {
                true => (&self.pipe.vs_textured, &see.ps_textured),
                false => (&self.pipe.vs_scene, &see.ps_lit),
            };
            ctx.vs_shader(vs);
            ctx.ps_shader(Some(ps));
            ctx.write_buffer(&see.draw, bytes_of(&[d.opacity, 0.0, 0.0, 0.0f32]))?;
            if d.closed {
                ctx.rasterizer_state(&see.cull_front);
                self.draw_batch(&d.batch);
            }
            ctx.rasterizer_state(&self.pipe.cull_back);
            self.draw_batch(&d.batch);
        }
        self.particles_until(&mut next, usize::MAX);
        ctx.blend_state(None);
        Ok(())
    }

    fn draw_batch(&self, batch: &Batch) {
        let mesh = self.meshes.meshes[batch.mesh].as_ref().expect("only meshes with triangles are batched");
        self.ctx.vertex_buffer(0, &mesh.vertices, SCENE_STRIDE);
        match &mesh.uvs {
            Some(uvs) => self.ctx.vertex_buffer(UV_SLOT, uvs, UV_STRIDE),
            None => self.ctx.vertex_buffer(UV_SLOT, self.meshes.no_uvs.as_ref().expect("made by sync"), 0),
        }
        self.ctx.index_buffer(&mesh.indices, FORMAT_R32_UINT);
        match (batch.indirect, self.instances.culling.lists()) {
            // Culled on the card: its numbers and counts are in the card's lists (`culling.rs`).
            (Some(offset), Some((lists, args))) => {
                self.ctx.vertex_buffer(INSTANCE_SLOT, lists, INSTANCE_STRIDE);
                self.ctx.draw_indexed_instanced_indirect(args, offset);
                if let Some(buffer) = self.instances.buffer() {
                    self.ctx.vertex_buffer(INSTANCE_SLOT, buffer, INSTANCE_STRIDE);
                }
            }
            _ => self.ctx.draw_indexed_instanced(mesh.index_count, batch.count, batch.start),
        }
    }

    /// The tone map pass over `area` (x, y, width, height): the light target
    /// into the display colors with `film` (pane `index`'s auto exposure at `time`).
    fn tone_map(
        &mut self,
        film: &crate::render::Film,
        lens: Option<&crate::render::lens::View>,
        index: usize,
        time: f32,
        area: [u32; 4],
    ) -> Result<(), String> {
        let [x, y, w, h] = area;
        let window = (self.scene_targets.width, self.scene_targets.height);
        if film.bloom > 0.0 && !self.bloom.as_ref().is_some_and(|b| b.fits(window)) {
            self.bloom = None; // the old levels go before the new ones are made
            self.bloom = Some(bloom::GpuBloom::new(&self.device, window)?);
        }
        let (ctx, targets) = (&self.ctx, &self.scene_targets);
        // The light is read from here on: it must not stay bound as a target.
        ctx.render_targets(&[&targets.color_target], None);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.input_layout(None);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_full);
        // Bloom 0 (or below) draws no glow and mixes none in.
        let glow = match self.bloom.as_ref().filter(|_| film.bloom > 0.0) {
            Some(b) => Some(b.draw(ctx, &targets.light_view, ((x, y), (w, h)), film.bloom_radius)?),
            None => None,
        };
        ctx.render_targets(&[&targets.color_target], None);
        let frame_and_light = (&self.pipe.frame, &targets.light_view);
        let view = (film, lens, index, time);
        let shader = self.tone.prepare(&self.device, ctx, frame_and_light, view, (w, h), glow.map(|g| g.1))?;
        ctx.viewport_at(x, y, w, h);
        ctx.ps_shader_views(1, &[Some(&targets.light_view)]);
        ctx.ps_shader_views(bloom::GLOW_SLOT, &[glow.map(|g| g.0)]);
        ctx.ps_shader(Some(shader));
        ctx.draw(3, 0);
        ctx.ps_shader_views(1, &[None]);
        ctx.ps_shader_views(bloom::GLOW_SLOT, &[None]);
        ctx.ps_shader_views(tone::STATE_SLOT, &[None]);
        ctx.ps_shader_views(tone::GRADE_SLOT, &[None]);
        Ok(())
    }

    /// A pass over `area` (x, y, width, height) from a texture into the
    /// same pixels of the output.
    fn post(&self, kind: Post, area: [u32; 4]) {
        let ctx = &self.ctx;
        let output = self.output.as_ref().expect("an output exists outside resize");
        let (source, shader) = match kind {
            Post::Fxaa => (&self.scene_targets.color_view, &self.pipe.ps_fxaa),
            Post::Copy => (&self.scene_targets.color_view, &self.pipe.ps_copy),
            Post::Upload => (&self.upload.as_ref().expect("uploaded").1, &self.pipe.ps_copy),
        };
        let [x, y, w, h] = area;
        ctx.render_targets(&[output.view()], None);
        ctx.viewport_at(x, y, w, h);
        ctx.ps_shader_views(1, &[Some(source)]);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.input_layout(None);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_full);
        ctx.ps_shader(Some(shader));
        ctx.draw(3, 0);
    }

    fn draw_overlay(&mut self, vertices: &[f32]) -> Result<(), String> {
        if vertices.is_empty() {
            return Ok(());
        }
        let bytes = unsafe { std::slice::from_raw_parts(vertices.as_ptr().cast::<u8>(), vertices.len() * 4) };
        if !matches!(&self.overlay, Some((_, capacity)) if *capacity >= bytes.len()) {
            let capacity = bytes.len().next_power_of_two();
            let desc = BufferDesc {
                byte_width: capacity as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.overlay = Some((self.device.buffer(&desc, None)?, capacity));
        }
        let (buffer, _) = self.overlay.as_ref().expect("made above");
        let m = self.ctx.map(&buffer.0, MAP_WRITE_DISCARD)?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.data.cast::<u8>(), bytes.len()) };
        self.ctx.unmap(&buffer.0);
        let ctx = &self.ctx;
        ctx.input_layout(Some(&self.pipe.overlay_layout));
        ctx.vertex_buffer(0, buffer, OVERLAY_STRIDE);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&self.pipe.vs_overlay);
        ctx.ps_shader(Some(&self.pipe.ps_overlay));
        ctx.draw(overlay::count(vertices), 0);
        Ok(())
    }
}

impl GpuRenderer {
    /// Draws a UI frame over the picture in the output, its parts in order
    /// (after [`GpuRenderer::render`] or [`GpuRenderer::show_pixels`], before
    /// `pixels` or `present`): the same pixels as `ui::draw_frame` on the CPU.
    pub fn draw_ui(&mut self, frame: &crate::ui::Frame, glyphs: &mut crate::text::Glyphs) -> Result<(), String> {
        glyphs.next_frame();
        if let Some(t) = &mut self.text {
            t.forget_dropped(glyphs);
        }
        for part in &frame.parts {
            match part {
                crate::ui::Part::Panels(quads) => self.draw_ui_panels(quads)?,
                crate::ui::Part::Text(texts) => {
                    let items: Vec<crate::text::TextDraw> = texts.iter().map(crate::ui::Text::draw).collect();
                    self.draw_text(glyphs, &items)?;
                }
                other => self.draw_ui_part(other, &frame.atlas)?,
            }
        }
        Ok(())
    }

    /// Draws UI rectangles over the frame in the output, in order, blended
    /// as `ui::paint` does on the CPU.
    pub fn draw_ui_panels(&mut self, quads: &[crate::ui::Quad]) -> Result<(), String> {
        let vertices = ui::vertices(quads, self.width(), self.height());
        if vertices.is_empty() {
            return Ok(());
        }
        let bytes = unsafe { std::slice::from_raw_parts(vertices.as_ptr().cast::<u8>(), vertices.len() * 4) };
        if !matches!(&self.ui, Some((_, capacity)) if *capacity >= bytes.len()) {
            let capacity = bytes.len().next_power_of_two();
            let desc = BufferDesc {
                byte_width: capacity as u32,
                usage: USAGE_DYNAMIC,
                bind_flags: BIND_VERTEX_BUFFER,
                cpu_access_flags: CPU_ACCESS_WRITE,
                ..Default::default()
            };
            self.ui = Some((self.device.buffer(&desc, None)?, capacity));
        }
        let (buffer, _) = self.ui.as_ref().expect("made above");
        let m = self.ctx.map(&buffer.0, MAP_WRITE_DISCARD)?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.data.cast::<u8>(), bytes.len()) };
        self.ctx.unmap(&buffer.0);
        let (ctx, ui) = (&self.ctx, &self.pipe.ui);
        let output = self.output.as_ref().expect("an output exists outside resize");
        ctx.render_targets(&[output.view()], None);
        ctx.viewport(self.scene_targets.width, self.scene_targets.height);
        ctx.depth_state(&self.pipe.depth_off);
        ctx.rasterizer_state(&self.pipe.cull_none);
        ctx.input_layout(Some(&ui.layout));
        ctx.vertex_buffer(0, buffer, pipeline::UI_STRIDE);
        ctx.topology(TOPOLOGY_TRIANGLELIST);
        ctx.vs_shader(&ui.vs);
        ctx.ps_shader(Some(&ui.ps));
        ctx.blend_state(Some(&ui.blend));
        ctx.draw((vertices.len() / ui::FLOATS) as u32, 0);
        ctx.blend_state(None);
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Post {
    Fxaa,
    Copy,
    Upload,
}

/// A device kept for the next renderer: (asked for `software`, device, context, is WARP).
type Kept = (bool, Device, Context, bool);

thread_local! {
    /// While [`sharing_device`] runs on this thread: the device the last
    /// renderer made, if any.
    static KEPT: std::cell::RefCell<Option<Option<Kept>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with the renderers it makes on this thread on one device:
/// opening one takes the driver about 200 ms (`warm.rs`), and `lumel
/// batch` makes one per command. The device is let go before this
/// returns: one still held as the process exits makes it exit with an error.
pub fn sharing_device<T>(f: impl FnOnce() -> T) -> T {
    struct LetGo;
    impl Drop for LetGo {
        fn drop(&mut self) {
            KEPT.set(None);
        }
    }
    KEPT.set(Some(None));
    let _let_go = LetGo;
    f()
}

/// A renderer's device and size-free parts: inside [`sharing_device`], on
/// the last renderer's device while it works (not with the debug layer:
/// its messages are per device); otherwise all new.
fn kept_core(options: GpuOptions) -> Result<warm::Core, String> {
    if options.debug || KEPT.with_borrow(Option::is_none) {
        return warm::Core::new(options);
    }
    let kept = KEPT.with_borrow(|k| {
        k.iter()
            .flatten()
            .find(|(software, device, ..)| *software == options.software && device.removed_reason() == 0)
            .map(|(_, d, c, s)| (d.clone(), c.clone(), *s))
    });
    if let Some((device, ctx, software)) = kept {
        ctx.clear_state();
        return warm::Core::on(device, ctx, software);
    }
    let core = warm::Core::new(options)?;
    KEPT.set(Some(Some((options.software, core.device.clone(), core.ctx.clone(), core.software))));
    Ok(core)
}

/// A device on the graphics card, or on WARP when asked or when no card
/// works. With `debug`, falls back to no debug layer where it isn't installed.
fn open_device(options: GpuOptions) -> Result<(Device, Context, bool), String> {
    let try_driver = |driver| {
        create_device(driver, options.debug)
            .or_else(|e| if options.debug { create_device(driver, false) } else { Err(e) })
    };
    if !options.software {
        if let Ok((d, c)) = try_driver(DriverType::Hardware) {
            return Ok((d, c, false));
        }
    }
    let (d, c) = try_driver(DriverType::Warp)?;
    Ok((d, c, true))
}
