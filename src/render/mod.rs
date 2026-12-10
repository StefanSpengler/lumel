//! The renderer: turns a [`Scene`] seen by a [`Camera`] into pixels. It is
//! exact and the reference: the graphics card (`gpu`) draws the same frame.
//!
//! One frame, `Renderer::render(scene, camera, time)`, in order (each step is
//! its own module):
//! 1. the model matrix of every object at `time`
//! 2. `lights::place` puts the point lights and spotlights where they are
//!    (only in a scene that has some), `spot_shadows` draws the tiles of
//!    shadowed spots whose view changed, and per camera `clusters` lists
//!    which of them each part of its view shades (`shading` adds them up)
//! 3. per camera, if shadows are on, the sun's zones (`cascades` plans
//!    them, `casters` picks what each draws, `sun_shadows` draws them):
//!    each zone's view becomes a depth-only `TriangleList`, filled into its
//!    `shadow` map, one band per task. Then `geometry`: the camera's
//!    `TriangleList`. Clipping, culling and projection happen once here, not
//!    per band, in runs on every thread joined in draw order
//! 4. triangles are sorted into bands once (`Bins`). With ambient occlusion
//!    or contact shadows on (or their views), the opaque triangles' depth
//!    first, then their pictures from it (`screen_shadows`), which shading
//!    reads at each pixel. Per band, in parallel
//!    (`parallel`, `target`): clear depth, `raster::fill_quads` every
//!    triangle of that band with `surface::albedo4` and `shading::shade4`,
//!    four pixels at a time (`lanes`), the light stored as halves
//!    (`half::pack4`, rounded toward zero like the card's RGBA16F target)
//!    in `Framebuffer::hdr`, pre-exposed: times the film's whole stops
//!    (`Film::pre_stops`), so sunlight in real units fits. An object showing an
//!    image takes `raster::fill_textured` and `surface::textured` instead
//!    (images read by `sample`; see the `texture` module). A debug [`View`]
//!    swaps shading for `debug::color`. Before them, when the fog scatters
//!    light, `fog_volume` builds this view's light volume, which shading
//!    and the sky read. Then `sky::fill_background` paints
//!    the pixels nothing covered, four at a time (black in a debug view).
//!    Then, lit, the see-through objects (opacity below 1), sorted far to
//!    near, blended over the light (`translucent`; listed with the geometry in step 3),
//!    with the particles between them by the same keys (`particles`), then
//!    the composite slot (`composite`, empty for now), then, for a temporal
//!    camera, its anti-aliasing (`taa`; the camera was jittered for the
//!    frame). The normals,
//!    roughness and motion views draw each pixel's stored numbers (`gbuffer`).
//! 5. `tone`: the camera's [`Film`] turns light into 8-bit sRGB
//!    (`Framebuffer::color`): auto exposure's meter if on (`meter`), with
//!    bloom on its glow's levels (`bloom`) mixed in, the white balance and
//!    exposure matrix (`film`), the curve. A debug view's colors are copied
//!    as they are. **From here on the image is 8-bit sRGB**: effects that
//!    need real light values (like bloom) go before the curve.
//! 6. `post`: `fxaa` reads the display colors and writes the output image, or a
//!    plain copy when anti-aliasing is off or a debug view is on
//! 7. `overlay`: if boxes are on, every object's box and index on top
//! 8. UI (only with a UI, outside `render`): `ui::frame` turns the laid-out
//!    screens into a `Frame` (runs of rectangles and of text, in element
//!    order) and `ui::draw_frame` draws it on the picture (`pixels_mut`, text
//!    through `text::draw`); the card draws the same frame with
//!    `GpuRenderer::draw_ui`, same pixels.
//!
//! Steps 1 and 2 are the frame's; 3 to 7 are one camera's. Several cameras
//! in one frame (viewports, hidden layers) are `panes` ([`Renderer::render_panes`]).
//!
//! Text goes on afterwards, when the caller asks ([`Renderer::draw_text`]).
//! [`FrameStats`] returns counts and [`PassTimes`] (ms per step).
//! [`Renderer::inspect`] draws the same `TriangleList` into an object-id
//! buffer instead of colors, plus each object alone, to count what is hidden.
//!
//! Output pixels are `0x00RRGGBB`. The result is identical for any thread count.
//! Only [`Renderer`], its settings and stats, and [`View`] are public; the
//! steps are internal so the compiler flags anything left unused.
//!
//! # Files
//!
//! - `mod.rs`: Renderer and the frame pipeline, `Renderer::inspect`; public:
//!   Renderer, RenderSettings, FrameStats, PassTimes, View, Inspection,
//!   ObjectReport, PixelReport
//! - `geometry.rs`: vertex stage -> TriangleList, in runs of whole objects on
//!   several threads, joined in draw order (same triangles for any thread
//!   count), and each run's band lists; `geometry/setup.rs`: one triangle's
//!   setup (clip, cull, project)
//! - `raster.rs`: fill / fill_quads: the pixels of one triangle in one band, depth test;
//!   blend_quads (no depth write, see-through), fill_cells (a lighter shadow's texels);
//!   `raster/edges.rs`: EdgeFn (shared edges watertight: no holes, no double
//!   pixels), row_span (the exact columns of a row inside a triangle);
//!   `raster/textured.rs`: fill_textured, TexLane: also each pixel's steps
//!   across and down (2x2 blocks, like ddx_fine/ddy_fine), for picking mip levels
//! - `surface.rs`: a pixel's base color from the material's pattern: albedo4
//!   (plain, checker), textured (images: triplanar in the object's frame, or
//!   UVs; missing checker), LocalFrame
//! - `sample.rs`: reading an image like D3D11's trilinear wrap sampler on an
//!   _SRGB view: srgb_to_linear, usable, level_of_detail, sample, bilinear
//! - `lanes.rs`: F4, Mask4: four f32 lanes, SSE2 on x86_64 (scalar fallback
//!   elsewhere), every op the same bits as the one-pixel code; `lanes/vec3.rs`: Vec3x4
//! - `shading.rs`: lighting: shade4 (four pixels, pure), shade (one pixel, test-only reference)
//! - `lights.rs`: point lights and spotlights: Lamp (one placed for the
//!   frame), place, falloff, cone, shine (what one adds to one pixel)
//! - `clusters.rs`: LightGrid: the lights each cluster of a view shades
//!   (16x9 tiles, 24 depth slices), the caps and what is left out past them;
//!   `clusters_tests.rs`
//! - `half.rs`: float16 as the card stores it (round toward zero), pack4, unpack, blend
//! - `translucent.rs`: see-through objects: order (the sort), TranslucentPass
//!   (their triangles, insides first, blended per band), the 3x3 shadow
//!   pattern for lighter shadows (PATTERN, covers)
//! - `particles.rs`: the particles of a view as Sprites (both renderers'
//!   shared part: place, curves, light, fog, shape, order among the
//!   see-through objects); `particles/draw.rs`: the CPU's pixels of them
//! - `film.rs`: Film (exposure, Curve, white balance, tint, Auto), its matrix
//!   (Kelvin to the locus, Bradford); public
//! - `tone.rs`: tone_map, Look, encode4: light -> matrix -> grade -> curve -> 8-bit sRGB pixel
//! - `grade.rs`: the colour grade (Grade: CDL, contrast, lift/gamma/gain, tints,
//!   split toning, saturation) baked into a 33^3 Lut, Luts (kept until a value changes)
//! - `lens.rs`: Lens (vignettes, chromatic aberration, grain, distortion,
//!   Panini) and its View: where each pixel reads its light, its vignette, its grain
//! - `curves.rs`: the tone curves four colors at once (Neutral, AgX, ACES), their sources
//! - `bloom.rs`: Bloom: the glow's levels (13-tap down, tent up), level_count, UP; read by `tone`
//! - `meter.rs`: auto exposure: histogram, target_ev, adapt, Meter (per pane, kept between frames)
//! - `sky.rs`: sky_color4 / haze_color4 (and test-only one-pixel versions), background pass;
//!   haze4 / sky4 pick the gradient or the physical sky
//! - `atmosphere.rs`: the physical sky's air (Rayleigh, Mie, ozone), Lut,
//!   the transmittance and multiple-scattering tables, the march;
//!   `sky_view.rs`: the sky-view table, PhysicalSky (haze, sun disc);
//!   `aerial.rs`: aerial perspective (the air between eye and surface);
//!   `atmosphere_tests.rs`, `aerial_tests.rs`
//! - `fog.rs`: the fog as one medium (height, noise, phase, optical depth)
//!   and a surface seen through it; `fog_volume.rs`: FogVolume, the light
//!   the fog scatters toward the eye per column and slice (shafts);
//!   `fog_tests.rs`
//! - `cascades.rs`: Zones: the sun's shadow zones of one view (fixed splits,
//!   sphere fit, texel snap, band, fade, filter width and offsets per zone);
//!   `cascades_tests.rs`
//! - `sun_grid.rs`: Grid: where a zone's map lies on the sun's fixed texel
//!   grid, its fixed depth range, and the snapped drawing that gives the same
//!   bits wherever the map lies
//! - `sun_shadows.rs`: SunShadows: a map per zone, the lookup that picks,
//!   blends and fades (four lanes); `sun_shadows_tests.rs`
//! - `still.rs`: Still: which casters hold still, and the spheres of those
//!   that join or leave them
//! - `still_plan.rs`: the shadow cache's plan (shadow-cache): per zone a
//!   layer of still casters' depth, the pages and strips to draw again, which
//!   casters go where; `still_plan_tests.rs`
//! - `still_layer.rs`: Layer: the CPU's layer, and a zone drawn from it;
//!   `still_tests.rs`: cached maps against fresh ones, step by step
//! - `shadow_wrap.rs`: maps stored by place on the sun's grid (wrapping),
//!   cut into bands and runs
//! - `casters.rs`: which casters each zone draws (Zones::casts: its slice of
//!   the view, padded; shadow-min-caster), the caster sphere both renderers
//!   use; `casters_tests.rs`: culled against unculled, every lookup
//! - `zone_keep.rs`: Kept: zones that keep their map for later steps
//!   (shadow-zone-refresh), by step number
//! - `shadow.rs`: ShadowMap: depth from a light, soft lookup (four lanes),
//!   the widened lookup; clears only the columns the last build drew into;
//!   `shadow_tests.rs`
//! - `spot_shadows.rs`: SpotShadows: a 512x512 tile per shadowed spot (up to
//!   8), plan (which spot gets which tile, its view, casters and key), drawn
//!   again only when the key changes; `spot_shadows_tests.rs`
//! - `post.rs`: full-image effects on the 8-bit image: fxaa
//! - `dof.rs`: depth of field: Dof, Plan (the lens, the samples), the half-resolution gather; `dof_tests.rs`
//! - `blur.rs`: motion blur: Blur, Plan, the velocity, tile and gather maths; `blur_apply.rs` its passes,
//!   `blur_objects.rs` the objects' motion drawn once more; `blur_tests.rs`
//! - `taa.rs`: temporal anti-aliasing: Method, jitter, History (per pane, kept), Plan, resolve; `taa_tests.rs`
//! - `debug.rs`: View (lit, depth, normals, shadow, objects, cascades, roughness, motion): debug pixel colors, object palette
//! - `gbuffer.rs`: each pixel's normal, roughness and motion as the card
//!   stores them (octahedral normal, float16 motion), the frame before (Motion, Before), their views
//! - `composite.rs`: the composite slot, where lighting pictures join the light before the tone map
//! - `screen_space.rs`: ScreenSpace: a pane's pixels and depths as view-space points and back, the
//!   depth's normal, the fixed 4x4 noise; `ao.rs`: ambient occlusion (GTAO slices with a visibility
//!   bitmask, the blur); `contact.rs`: contact shadows (a march towards the sun);
//!   `screen_shadows.rs`: their pictures per camera and the lookup shading reads
//! - `bounce/`: bounce light: the probe volume (Probes, kept between frames;
//!   its layout and lookup `volume.rs`), its rays (`trace.rs`) through the
//!   scene's triangles (`world.rs`, `tree.rs`); read where the sky light is
//! - `overlay.rs`: numbered object boxes drawn over the finished picture
//! - `inspect.rs`: what the camera sees of each object (pixels, hidden, sunlit) and of one pixel
//! - `target.rs`: Framebuffer, Band, split_bands, row_chunks, Bins (triangles sorted into bands once)
//! - `parallel.rs`: run_each (work on N threads, results in order) on worker
//!   threads kept alive between passes (falls back to fresh threads if busy), rows_per_band
//!
//! # How to add a render step or full-image effect
//!
//! 1. A new file here, `pub(crate) mod` above, a step in the list at the top.
//! 2. Split the work with `Framebuffer::bands` / `split_bands` (color + depth)
//!    or `row_chunks` + `rows_per_band` (one buffer), and run it with
//!    `parallel::run_each`, so it stays parallel and deterministic.
//! 3. A full-image effect needs a source and a destination buffer (see how
//!    `fxaa` reads `frame.color` and writes `output`).
//! 4. A `PassTimes` field, added in `PassTimes::divided` and `AddAssign`, in
//!    `pass_times` in `src/headless.rs`, in `SHOT_KEYS` and `BENCH_KEYS` in
//!    `tests/cli.rs`, and in the JSON examples in `src/json.rs`.
//! 5. The same step on the graphics card: a pass in `GpuRenderer::render`,
//!    its shader in `shaders.hlsl` (its entry in `ENTRIES` in `build.rs` and
//!    `SHADERS` in `gpu/pipeline.rs`), and a timestamp mark in `gpu/timer.rs`
//!    if it gets its own time.
//!
//! # How to add a debug view
//!
//! A `View` variant, its name in `View::ALL` and `name`, its color in
//! `debug::color` (or, for a per-pixel output, `gbuffer::color` and `ps_show_gbuffer`),
//! the same color in `ps_debug` (`shaders.hlsl`) with its
//! number in `view_mode` (`gpu/constants.rs`), a picture in `PICTURES` in
//! `tests/pictures.rs`, then accept the new reference picture. `tests/gpu.rs`
//! covers it on its own.
//!
//! # How to add a setting that can be switched on and off (like shadows)
//!
//! 1. A `RenderSettings` field and its `Default`.
//! 2. `src/cli.rs`: a `Cli` field, its default, a `--no-...` match arm, a line
//!    under `options:` in `USAGE`, the key under `window controls:` in
//!    `USAGE`, a test.
//! 3. `src/main.rs`: pass it into `RenderSettings` in `run`, and add it to
//!    `describe` in `src/headless.rs` (JSON output; then update `SHOT_KEYS`,
//!    `BENCH_KEYS` and the examples in `src/json.rs`).
//! 4. A key for it: a `Toggle` variant in `control` (with its key name and
//!    its flip in `Player::advance`), the key in `TOGGLES` in `src/window.rs`,
//!    and its state in the window title.
//! 5. `docs/guide.md`: the key table. `tests/render.rs`: `all_on`.
//!
//! # When it looks wrong
//!
//! - Stripes on lit surfaces (shadow acne) or shadows floating off objects:
//!   tune `NORMAL_OFFSET` and `DEPTH_BIAS` in `cascades.rs` (in filter widths).
//! - Something casts no shadow: it is past `shadow-distance` along the
//!   camera's view; `--view cascades` shows which zone each pixel reads.
//! - A shape is invisible: see the `mesh` module.

pub(crate) mod aerial;
#[cfg(test)]
mod aerial_tests;
pub(crate) mod ambient;
pub(crate) mod ao;
pub(crate) mod atmosphere;
#[cfg(test)]
mod atmosphere_tests;
pub mod bloom;
pub mod blur;
pub(crate) mod blur_apply;
mod blur_objects;
#[cfg(test)]
mod blur_tests;
pub(crate) mod bounce;
pub(crate) mod brdf;
pub(crate) mod cascades;
pub(crate) mod casters;
pub(crate) mod clusters;
pub(crate) mod composite;
pub(crate) mod contact;
pub(crate) mod curves;
pub(crate) mod debug;
pub mod dof;
#[cfg(test)]
mod dof_tests;
pub mod film;
pub(crate) mod fog;
#[cfg(test)]
mod fog_tests;
pub(crate) mod fog_volume;
pub(crate) mod gbuffer;
pub(crate) mod geometry;
pub mod grade;
pub mod half;
pub(crate) mod inspect;
pub(crate) mod lanes;
pub mod lens;
pub(crate) mod lights;
pub(crate) mod materials;
pub mod meter;
pub(crate) mod overlay;
pub(crate) mod panes;
pub(crate) mod parallel;
pub mod particles;
pub(crate) mod post;
pub(crate) mod raster;
pub(crate) mod sample;
pub(crate) mod screen_shadows;
pub(crate) mod screen_space;
pub(crate) mod shading;
pub(crate) mod shadow;
pub(crate) mod shadow_wrap;
pub(crate) mod sky;
pub(crate) mod sky_view;
pub(crate) mod spot_shadows;
pub(crate) mod still;
pub(crate) mod still_layer;
pub(crate) mod still_plan;
pub(crate) mod sun_grid;
pub(crate) mod sun_shadows;
pub(crate) mod surface;
pub mod taa;
#[cfg(test)]
mod taa_tests;
pub(crate) mod target;
pub(crate) mod tone;
pub(crate) mod translucent;
pub(crate) mod zone_keep;

pub use bounce::PROCESSOR_RAYS;
pub use debug::View;
pub use film::{Auto, Curve, Film};
pub use grade::Grade;
pub use inspect::{Inspection, ObjectReport, PixelReport, ViewLights};
pub use lens::Lens;
pub use panes::Pane;

use crate::camera::Camera;
use crate::canvas::Canvas;
use crate::math::Mat4;
use crate::scene::{Object, Pattern, Scene};
use crate::text::{Glyphs, TextDraw};
use geometry::{Cull, TriangleList};
use lanes::{Vec3x4, F4};
use shading::ShadeContext;
use std::ops::AddAssign;
use std::time::Instant;
use sun_shadows::SunShadows;
use target::Framebuffer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderSettings {
    pub shadows: bool,
    /// Only applies to [`View::Lit`]; debug views keep exact colors.
    pub antialias: bool,
    /// Worker threads for every step. 1 = everything on the calling thread.
    pub threads: usize,
    /// What the picture shows: the lit scene or one debug ingredient.
    pub view: View,
    /// Draw every object's box and index on top (see `overlay`).
    pub boxes: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self { shadows: true, antialias: true, threads: parallel::default_threads(), view: View::Lit, boxes: false }
    }
}

/// Numbers about the last frame, for the window title, `bench` and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Triangles in the scene.
    pub triangles: usize,
    /// Triangles left after dropping off-screen and back-facing ones (after near-plane cuts).
    pub on_screen: usize,
    /// Pixels that passed the depth test and were shaded (more than the screen size = overdraw).
    pub pixels_shaded: usize,
    /// Milliseconds spent in each step, to find what to speed up.
    pub ms: PassTimes,
}

/// Milliseconds per render step. Add frames with `+=`, then use [`PassTimes::divided`] for averages.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PassTimes {
    pub shadow: f32,
    pub geometry: f32,
    /// Raster, shading and sky.
    pub pixels: f32,
    pub post: f32,
}

impl PassTimes {
    pub fn divided(self, n: f32) -> PassTimes {
        PassTimes { shadow: self.shadow / n, geometry: self.geometry / n, pixels: self.pixels / n, post: self.post / n }
    }
}

impl AddAssign for PassTimes {
    fn add_assign(&mut self, o: PassTimes) {
        self.shadow += o.shadow;
        self.geometry += o.geometry;
        self.pixels += o.pixels;
        self.post += o.post;
    }
}

pub struct Renderer {
    pub settings: RenderSettings,
    frame: Framebuffer,
    output: Vec<u32>,
    /// The sun's shadow zones of the camera being drawn (`sun_shadows`).
    sun: SunShadows,
    geometry: TriangleList,
    /// A pane smaller than the window draws here first (`panes`).
    panes: Vec<panes::PaneTarget>,
    /// This frame's point lights and spotlights, where they are (`lights`).
    lamps: Vec<lights::Lamp>,
    /// Which of them each part of the view shades (`clusters`), per camera.
    grid: clusters::LightGrid,
    /// The tiles of the spots that cast shadows (`spot_shadows`), kept between frames.
    spots: spot_shadows::SpotShadows,
    /// Auto exposure per pane (in the order given), kept between frames (`meter`).
    meters: Vec<Option<meter::Meter>>,
    /// The see-through objects' triangles of the camera being drawn (`translucent`).
    translucent: translucent::TranslucentPass,
    /// The sky's light (`ambient`), worked out again when the sky changes.
    sky: ambient::SkyLight,
    /// Bounce light's probes (`bounce`), updated each frame while on.
    bounce: bounce::Probes,
    /// The material table, a row per object (`materials`), filled each frame.
    rows: Vec<materials::MaterialRow>,
    /// The frame before, for the motion view (`gbuffer`).
    motion: gbuffer::Motion,
    /// The glow's levels, reused by every camera and frame (`bloom`).
    bloom: bloom::Bloom,
    /// The grades' tables, baked again only when a value changes (`grade`).
    grades: grade::Luts,
    /// Ambient occlusion's and contact shadows' pictures, reused by every camera and frame.
    screen: screen_shadows::ScreenShadows,
    /// Temporal anti-aliasing's history per pane (in the order given), kept between frames (`taa`).
    taa: Vec<taa::History>,
    /// The scene's meshes as last drawn: another scene starts the histories again.
    shapes: taa::Shapes,
    /// Depth of field's buffers, reused by every camera and frame (`dof`).
    dof: dof::Buffers,
    /// Motion blur's buffers, reused by every camera and frame (`blur_apply`).
    blur: blur_apply::Buffers,
    /// Each pane's camera the frame before while it has motion blur (`blur`).
    eyes: Vec<Option<Camera>>,
    /// The fog's light volume of the camera being drawn (`fog_volume`).
    fog: fog_volume::FogVolume,
}

impl Renderer {
    pub fn new(width: usize, height: usize) -> Self {
        Self::with_settings(width, height, RenderSettings::default())
    }

    pub fn with_settings(width: usize, height: usize, settings: RenderSettings) -> Self {
        let mut geometry = TriangleList::default();
        geometry.with_uvs = true;
        Self {
            settings,
            frame: Framebuffer::new(width, height),
            output: vec![0; width * height],
            sun: SunShadows::default(),
            geometry,
            panes: Vec::new(),
            lamps: Vec::new(),
            grid: clusters::LightGrid::default(),
            spots: spot_shadows::SpotShadows::default(),
            meters: Vec::new(),
            translucent: translucent::TranslucentPass::default(),
            sky: ambient::SkyLight::default(),
            bounce: bounce::Probes::default(),
            rows: Vec::new(),
            motion: gbuffer::Motion::default(),
            bloom: bloom::Bloom::default(),
            grades: grade::Luts::default(),
            screen: screen_shadows::ScreenShadows::default(),
            taa: Vec::new(),
            shapes: taa::Shapes::default(),
            dof: dof::Buffers::default(),
            blur: blur_apply::Buffers::default(),
            eyes: Vec::new(),
            fog: fog_volume::FogVolume::default(),
        }
    }

    /// Pane `index`'s temporal anti-aliasing history, if it has one (`taa`).
    pub fn taa_history(&self, index: usize) -> Option<&taa::History> {
        self.taa.get(index)
    }

    pub fn width(&self) -> usize {
        self.frame.width
    }

    pub fn height(&self) -> usize {
        self.frame.height
    }

    /// The finished image of the last frame, `0x00RRGGBB`, row by row from the top.
    pub fn pixels(&self) -> &[u32] {
        &self.output
    }

    /// Bounce light's probes traced so far (tests hold the update rules to it).
    pub fn bounce_traced(&self) -> usize {
        self.bounce.traced
    }

    /// Bounce light's probes in its volume now (0 with it off).
    pub fn bounce_probes(&self) -> usize {
        self.bounce.volume().map_or(0, |v| v.layout.count())
    }

    /// The light of the last frame's last full-window view before the tone
    /// map, four halves a pixel (`half`), row by row from the top, as stored:
    /// times its film's `pre_scale`.
    pub fn light(&self) -> &[u64] {
        &self.frame.hdr
    }

    /// The fog's light volume of the last camera drawn (`fog_volume`; empty until one is built).
    #[cfg(test)]
    pub(crate) fn fog_volume(&self) -> &fog_volume::FogVolume {
        &self.fog
    }

    /// Depth of the last frame: 0 = near plane, 1 = far plane, infinity = sky.
    pub fn depth(&self) -> &[f32] {
        &self.frame.depth
    }

    /// Draws one frame of `scene` from `camera`, with animation at `time` seconds.
    pub fn render(&mut self, scene: &Scene, camera: &Camera, time: f32) -> FrameStats {
        self.render_panes(scene, &[Pane::full(*camera)], time)
    }

    /// Model matrices, then the spot shadow tiles: the part of a frame
    /// every camera in it shares (the sun's zones follow each camera: `panes`).
    fn begin_frame(&mut self, scene: &Scene, time: f32) -> Vec<Mat4> {
        debug_assert!((scene.env.sun_dir.length() - 1.0).abs() < 1e-3, "Environment::sun_dir must be normalized");
        // 1. Model matrices.
        let models = model_matrices(scene, time, self.settings.threads.max(1));
        // 2. Point lights and spotlights (none in most scenes: nothing to do),
        // and the tiles of the spots that cast shadows.
        lights::place(scene, time, &mut self.lamps);
        if self.settings.shadows && !self.lamps.is_empty() {
            self.spots.update(scene, time, &models, &mut self.lamps, self.settings.threads.max(1));
        }
        // The sky's light and the material table, for every camera's shading.
        self.sky.update_drawn(&scene.env, self.settings.threads.max(1));
        self.bounce.update(scene, &self.sky, time, self.settings.threads.max(1));
        materials::fill(&mut self.rows, scene.objects.iter().map(|o| &o.material));
        models
    }

    /// Whether the sun's shadow maps are drawn: shadows on, and the scene's sun casting them.
    pub(crate) fn sun_shadows(&self, scene: &Scene) -> bool {
        self.settings.shadows && scene.env.sun_shadows
    }
}

/// Where one camera's picture goes: a framebuffer and an output image of the
/// same size, and its auto exposure from the last frame (kept for the next).
pub(crate) struct Target<'a> {
    frame: &'a mut Framebuffer,
    output: &'a mut [u32],
    meter: &'a mut Option<meter::Meter>,
}

/// The reusable buffers of one camera's steps (geometry and band lists).
pub(crate) struct Work<'a> {
    geometry: &'a mut TriangleList,
    shadow: Option<&'a SunShadows>,
    settings: RenderSettings,
    /// The sky's light and the material table (`Renderer::begin_frame` fills both).
    sky: &'a ambient::SkyLight,
    bounce: Option<&'a bounce::Volume>,
    rows: &'a [materials::MaterialRow],
    /// The frame's lights, and the grid that lists them per cluster of this view.
    lamps: &'a [lights::Lamp],
    grid: &'a mut clusters::LightGrid,
    /// The shadowed spots' tiles.
    spots: &'a spot_shadows::SpotShadows,
    /// The see-through pass's lists.
    translucent: &'a mut translucent::TranslucentPass,
    /// The motion view: the frame before's placements and shapes, and this camera then (`gbuffer`).
    before: Option<(std::sync::Arc<gbuffer::Before>, Mat4)>,
    /// The glow's levels (`bloom`).
    bloom: &'a mut bloom::Bloom,
    /// The grades' tables (`grade`).
    grades: &'a mut grade::Luts,
    /// Ambient occlusion's and contact shadows' pictures (`screen_shadows`).
    screen: &'a mut screen_shadows::ScreenShadows,
    /// A temporal camera's plan and history (`taa`).
    taa: Option<(taa::Plan, &'a mut taa::History)>,
    /// Depth of field's buffers (`dof`).
    dof: &'a mut dof::Buffers,
    /// A moving camera's or world's motion blur: its plan and buffers (`blur`).
    blur: Option<(blur::Plan, &'a mut blur_apply::Buffers)>,
    /// The fog's light volume (`fog_volume`).
    fog: &'a mut fog_volume::FogVolume,
}

/// Steps 3 to 7 for one camera into `target`, the objects in its hidden
/// layers left out; adds the time of each step to `ms`. (triangles on
/// screen, pixels shaded).
fn draw_view(
    work: Work,
    target: Target,
    scene: &Scene,
    models: &[Mat4],
    (camera, hide): (&Camera, crate::scene::Layers),
    time: f32,
    ms: &mut PassTimes,
) -> (usize, usize) {
    let Work {
        geometry,
        shadow,
        settings,
        sky,
        bounce,
        rows: table,
        lamps,
        grid,
        spots,
        translucent,
        before,
        bloom,
        grades,
        screen,
        taa,
        dof,
        mut blur,
        fog,
    } = work;
    let Target { frame, output, meter } = target;
    let threads = settings.threads.max(1);
    let mut clock = Instant::now();
    let mut lap = || {
        let elapsed = clock.elapsed().as_secs_f32() * 1000.0;
        clock = Instant::now();
        elapsed
    };
    {
        // 3. Geometry.
        let (width, height) = (frame.width, frame.height);
        let aspect = width as f32 / height as f32;
        let view_proj = camera.projection(aspect) * camera.view();
        // Motion blur: what moves in the world, drawn once more before the light (`blur_objects`).
        if let (Some((plan, buf)), Some((then, _))) = (blur.as_mut(), before.as_ref()) {
            if plan.objects && plan.source != blur::Source::Camera {
                let what = (scene, models, hide, time);
                blur_objects::draw(geometry, frame, what, (&view_proj, plan), then, threads, &mut buf.objects);
            } else {
                buf.clear_objects((width, height));
            }
        }
        geometry.threads = threads;
        geometry.begin(view_proj, width, height, Cull::Back);
        // Lit, see-through objects draw after the sky, blended (`translucent`); debug views draw them as any.
        let lit = settings.view == View::Lit;
        // The motion view: each vertex also carries where it was the frame before (`gbuffer`).
        geometry.before = before.as_ref().filter(|_| settings.view == View::Motion).map(|b| b.0.clone());
        geometry.add_scene(scene, models, |o| o.layers & hide == 0 && !(lit && o.translucent()));
        geometry.before = None;
        let rows = parallel::rows_per_band(height, threads);
        geometry.sort(height, rows);
        let see_through =
            lit && translucent.prepare(scene, models, (camera, hide), view_proj, (width, height), (rows, sky), time);
        ms.geometry += lap();

        // 4. Raster, shading and sky, one band of rows per task.
        let lights = if lamps.is_empty() {
            None
        } else {
            grid.build(lamps, camera, aspect);
            Some((&*grid, spots))
        };
        // 4a. Ambient occlusion and contact shadows: depth first, then their pictures (`screen_shadows`).
        let screen = screen.for_view(scene, (settings.view, shadow.is_some()), geometry, frame, camera, threads);
        // 4b. The fog's light volume, lit by the sun's zones and the lamps (`fog_volume`).
        let fog_lights = fog_volume::FogLights { sun: shadow, lamps: lights, sky: fog::ambient(&scene.env, sky) };
        let fog = (lit && fog.build(&scene.env, camera, (width, height), fog_lights, threads)).then_some(&*fog);
        let ctx = ShadeContext {
            env: &scene.env,
            sky,
            eye: camera.position,
            shadow,
            parallel: camera.parallel(),
            lights,
            screen: screen.as_ref(),
            fog,
            bounce,
        };
        // See-through objects are not in the depth the pictures come from (as on the card).
        let see_ctx = ShadeContext { screen: None, ..ctx };
        let rays = camera.ray_basis(aspect);
        let (geometry, translucent) = (&*geometry, &*translucent);
        let view = settings.view;
        let surfaces = surfaces(scene, time);
        let cameras = (view_proj, before.as_ref().map_or(view_proj, |b| b.1));
        // Light is stored pre-exposed (`Film::pre_stops`): times a power of two, exact.
        let pre = F4::splat(camera.film.pre_scale());
        let pixels_per_band = parallel::run_each(frame.bands(threads), threads, |mut band| {
            band.depth.fill(f32::INFINITY);
            let mut shaded = 0;
            for (_, t, uvs) in geometry.in_band(band.y0) {
                let (material, row) = (&scene.objects[t.object].material, &table[t.object]);
                let surface = surfaces.get(t.object).and_then(Option::as_ref);
                // A cutout's pixels go through its alpha test first, in every view.
                if let Some(s) = surface.filter(|s| s.cut().is_some()) {
                    let corner_uvs = if s.uv { uvs } else { None };
                    let keep = |lane: &raster::TexLane| surface::keeps(s, lane);
                    let fragment = |l: &raster::TexLane| raster::Fragment { world: l.world, normal: l.normal };
                    shaded += match view {
                        View::Lit => raster::fill_cutout(&mut band, t, corner_uvs, keep, |lanes| {
                            let surf = surface::textured4(s, row, lanes, false);
                            let world = Vec3x4::new(lanes.each_ref().map(|l| l.world));
                            let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                            half::pack4(shading::shade4(&ctx, row, world, normal, &surf) * pre)
                        }),
                        View::Normals | View::Roughness => {
                            raster::fill_cutout(&mut band, t, corner_uvs, keep, |lanes| {
                                let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                                gbuffer::surface_colors(view, normal, &surface::textured4(s, row, lanes, false))
                            })
                        }
                        View::Motion => raster::fill_cutout(&mut band, t, corner_uvs, keep, |lanes| {
                            lanes.map(|l| gbuffer::motion_color(&cameras, (width, height), l.world, l.normal) as u64)
                        }),
                        _ => raster::fill_cutout(&mut band, t, corner_uvs, keep, |lanes| {
                            lanes.map(|l| debug::color(view, &ctx, &fragment(&l), t.object) as u64)
                        }),
                    };
                    continue;
                }
                shaded += match (view, surface) {
                    // The per-pixel outputs' views (`gbuffer`): the lit pass's surface, its numbers as colors.
                    (View::Motion, _) => raster::fill(&mut band, t, |f| {
                        gbuffer::motion_color(&cameras, (width, height), f.world, f.normal) as u64
                    }),
                    (View::Normals | View::Roughness, None) => raster::fill_quads(&mut band, t, |world, normal| {
                        gbuffer::surface_colors(
                            view,
                            normal,
                            &shading::Surf4::plain(row, surface::albedo4(material, world)),
                        )
                    }),
                    (View::Normals | View::Roughness, Some(s)) => {
                        let corner_uvs = if s.uv { uvs } else { None };
                        raster::fill_textured(&mut band, t, corner_uvs, |lanes| {
                            let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                            gbuffer::surface_colors(view, normal, &surface::textured4(s, row, lanes, false))
                        })
                    }
                    (View::Lit, None) => raster::fill_quads(&mut band, t, |world, normal| {
                        let surf = shading::Surf4::plain(row, surface::albedo4(material, world));
                        half::pack4(shading::shade4(&ctx, row, world, normal, &surf) * pre)
                    }),
                    (View::Lit, Some(s)) => {
                        let corner_uvs = if s.uv { uvs } else { None };
                        raster::fill_textured(&mut band, t, corner_uvs, |lanes| {
                            let surf = surface::textured4(s, row, lanes, false);
                            let world = Vec3x4::new(lanes.each_ref().map(|l| l.world));
                            let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                            half::pack4(shading::shade4(&ctx, row, world, normal, &surf) * pre)
                        })
                    }
                    _ => raster::fill(&mut band, t, |f| debug::color(view, &ctx, f, t.object) as u64),
                };
            }
            match view {
                View::Lit => sky::fill_background(&mut band, (&scene.env, sky, fog), &rays, pre),
                _ => debug::fill_background(&mut band),
            }
            if see_through {
                shaded += translucent.draw(&mut band, scene, table, &see_ctx, &surfaces, pre);
            }
            shaded
        });
        // 4b. The composite slot: lighting pictures into the light (`composite`; none yet).
        if view == View::Lit {
            composite::apply(&mut frame.hdr);
        }
        // 4c. Temporal anti-aliasing: this frame into the history, the result into the light (`taa`).
        if let Some((plan, history)) = taa {
            taa::resolve(&mut frame.hdr, &frame.depth, history, &plan, threads);
        }
        // 4d. Depth of field (`dof`).
        if let Some(plan) = dof::Plan::of(camera, (width, height)).filter(|_| view == View::Lit) {
            dof::apply(&mut frame.hdr, &frame.depth, (width, height), &plan, dof, threads);
        }
        // 4e. Motion blur (`blur`).
        if let Some((plan, buf)) = blur.as_mut() {
            blur_apply::apply(&mut frame.hdr, &frame.depth, (width, height), plan, buf, threads);
        }
        ms.pixels += lap();

        // 5. Tone map: light to display colors (a debug view's colors as they are).
        if view == View::Lit {
            *meter = meter::meter(&camera.film, *meter, time, &frame.hdr, width, threads);
            let film = &camera.film;
            // No grade: no table and no work.
            let look = tone::Look {
                grade: grades.get(&film.grade),
                lens: lens::View::of(&film.lens, (width, height), camera.fov_y, time),
                ..tone::Look::new(film, meter.map(|m| m.ev))
            };
            // Bloom 0 (or below) skips the glow entirely: the same pixels and time as without it.
            let glow = (film.bloom > 0.0).then(|| {
                bloom.build(&frame.hdr, (width, height), film.bloom_radius, threads);
                (&*bloom, film.bloom.min(1.0))
            });
            tone::tone_map(&frame.hdr, &mut frame.color, (width, height), threads, &look, glow);
        } else {
            for (c, &h) in frame.color.iter_mut().zip(&frame.hdr) {
                *c = h as u32;
            }
        }

        // 6. Full-image effects.
        if settings.antialias && view == View::Lit && camera.film.antialiasing == taa::Method::Fxaa {
            post::fxaa(&frame.color, output, width, height, threads);
        } else {
            output.copy_from_slice(&frame.color);
        }

        // 7. Overlay.
        if settings.boxes {
            overlay::draw_boxes(&mut Canvas::new(output, width, height), scene, &view_proj, time);
        }
        if !scene.marks.is_empty() {
            overlay::draw_marks(&mut Canvas::new(output, width, height), &scene.marks, &view_proj);
        }
        ms.post += lap();
        let see_triangles = if see_through { translucent.triangles() } else { 0 };
        (geometry.len() + see_triangles, pixels_per_band.iter().sum())
    }
}

impl Renderer {
    /// Draws text over the last frame's finished picture (after post and the
    /// boxes), each glyph baked once into `glyphs`. The rule is in [`crate::text::draw()`].
    pub fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) {
        crate::text::draw(&mut self.output, self.frame.width, self.frame.height, glyphs, items);
    }

    /// Reports what `camera` sees of each object at `time` (see [`Inspection`]),
    /// at this renderer's size and with its shadow setting. The picture is not touched.
    pub fn inspect(&mut self, scene: &Scene, camera: &Camera, time: f32) -> Inspection {
        self.inspect_pane(scene, &Pane::full(*camera), time)
    }

    /// [`Renderer::inspect`] for one camera's pane: at the size of its
    /// viewport, its hidden layers left out; [`Inspection::at`] takes window pixels.
    pub fn inspect_pane(&mut self, scene: &Scene, pane: &Pane, time: f32) -> Inspection {
        let threads = self.settings.threads.max(1);
        let models = model_matrices(scene, time, threads);
        let (full_w, full_h) = (self.frame.width, self.frame.height);
        // A viewport with no whole pixel draws nothing, so it sees nothing (one empty pixel).
        let area = pane.viewport.pixels(full_w, full_h);
        let [x, y, width, height] = area.unwrap_or([0, 0, 1, 1]);
        let camera = &pane.camera;
        // Maps of its own, drawn now: the frames' maps (and those they keep for later steps) stay untouched.
        let mut sun = SunShadows::default();
        let shadow = if self.sun_shadows(scene) {
            sun.build(scene, &models, (camera, width as f32 / height as f32), time, threads);
            Some(&sun)
        } else {
            None
        };
        let view_proj = camera.projection(width as f32 / height as f32) * camera.view();
        self.geometry.threads = threads;
        self.geometry.begin(view_proj, width, height, Cull::Back);
        if area.is_some() {
            self.geometry.add_scene(scene, &models, |o| o.layers & pane.hide == 0);
        }
        let mut report = inspect::inspect(scene, camera, time, &self.geometry, shadow, (width, height), threads);
        if !scene.lights.is_empty() {
            let mut grid = clusters::LightGrid::default();
            lights::place(scene, time, &mut self.lamps);
            // The report keeps the tiles; the next frame draws them again.
            let mut spots = std::mem::take(&mut self.spots);
            if self.settings.shadows {
                spots.update(scene, time, &models, &mut self.lamps, threads);
            }
            grid.build(&self.lamps, camera, width as f32 / height as f32);
            report.lights = Some(inspect::ViewLights {
                in_view: grid.lamps.len(),
                left_out: grid.left_out,
                full_clusters: grid.full,
                names: scene.lights.iter().map(|l| l.name.to_string()).collect(),
                grid,
                spots,
            });
        }
        // Window pixels, as `Inspection::at` takes them.
        report.origin = (x, y);
        for b in report.objects.iter_mut().filter_map(|o| o.screen_box.as_mut()) {
            *b = [b[0] + x, b[1] + y, b[2] + x, b[3] + y];
        }
        report
    }
}

/// Objects a task works out the model matrices of in [`model_matrices`].
const MODELS_PER_TASK: usize = 2048;

/// Every object's model matrix at `time`, in `scene.objects` order; a big
/// scene's in runs on `threads` threads (each matrix the same either way).
fn model_matrices(scene: &Scene, time: f32, threads: usize) -> Vec<Mat4> {
    let objects = &scene.objects;
    if threads == 1 || objects.len() < 2 * MODELS_PER_TASK {
        return objects.iter().map(|o| o.model_matrix(time)).collect();
    }
    let runs: Vec<&[Object]> = objects.chunks(MODELS_PER_TASK).collect();
    let models = parallel::run_each(runs, threads, |run| run.iter().map(|o| o.model_matrix(time)).collect::<Vec<_>>());
    models.concat()
}

/// Each object's [`surface::Surface`] at `time` if it shows an image (or the
/// missing-image checker); empty when none does, so plain scenes pay nothing.
/// An image the card has no array for draws as missing here too, and such a
/// finish map is left out, as on the card ([`sample::arrays`]).
fn surfaces<'a>(scene: &'a Scene, time: f32) -> Vec<Option<surface::Surface<'a>>> {
    if !scene.objects.iter().any(|o| o.material.is_textured()) {
        return Vec::new();
    }
    let (places, _) = sample::arrays(scene.textures.iter().map(|t| &**t));
    let placed = |i: Option<u32>| i.is_some_and(|i| places.get(i as usize).is_some_and(Option::is_some));
    let surface = |o: &'a Object| {
        let mut s = surface::Surface::new(o, &scene.textures, scene.mesh(o.mesh).has_uvs(), time);
        if let Pattern::Texture(t) = o.material.pattern {
            s.texture = s.texture.filter(|_| placed(Some(t.index)));
        }
        let m = o.material.finish().maps;
        for (map, index) in s.maps.iter_mut().zip([m.normal, m.occlusion, m.metal_rough, m.emissive]) {
            *map = map.filter(|_| placed(index));
        }
        s
    };
    scene.objects.iter().map(|o| o.material.is_textured().then(|| surface(o))).collect()
}

impl Renderer {
    /// The finished picture to draw on (the UI goes over it, `ui::paint`).
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_matrices_in_runs_are_the_ones_made_one_by_one() {
        let scene = crate::demo::build_stress(3 * MODELS_PER_TASK + 77);
        let one: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(1.3)).collect();
        for threads in [1, 3, 16] {
            let bits =
                |m: &[Mat4]| m.iter().flat_map(|m| m.m.as_flattened().iter().map(|v| v.to_bits())).collect::<Vec<_>>();
            assert_eq!(bits(&model_matrices(&scene, 1.3, threads)), bits(&one), "{threads} threads");
        }
    }

    #[test]
    fn pass_times_add_up_and_average() {
        let one = PassTimes { shadow: 1.0, geometry: 2.0, pixels: 3.0, post: 4.0 };
        let mut sum = PassTimes::default();
        sum += one;
        sum += one;
        assert_eq!(sum.divided(2.0), one);
    }
}
