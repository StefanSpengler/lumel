//! The renderer: turns a [`Scene`] seen by a [`Camera`] into pixels.
//!
//! One frame, in order (each step is its own module):
//! 1. the model matrix of every object at the animation time
//! 2. `shadow`: depth of the scene as seen from the sun (skipped when shadows are off)
//! 3. `geometry`: move every mesh into place and set up its screen triangles, once
//! 4. per band of rows, in parallel (`parallel`, `target`): `raster` fills
//!    triangles with a depth test, `surface` gives each visible pixel its
//!    base color (images read by `sample`, from the steps `raster` works
//!    out for textured triangles), `shading` lights the pixels four
//!    at a time (`lanes`), `color` turns them into 8-bit display colors, then
//!    `sky` paints the pixels no triangle covered. From here on the image is
//!    8-bit sRGB.
//!    A debug [`View`] swaps shading for `debug` colors and the sky for black.
//! 5. `post`: full-image effects (anti-aliasing) write the output image
//! 6. `overlay`: if asked, object boxes and index labels on top
//!
//! Text goes on afterwards, when the caller asks ([`Renderer::draw_text`]).
//!
//! Output pixels are `0x00RRGGBB`. The result is identical for any thread count.
//! Only [`Renderer`], its settings and stats, and [`View`] are public; the
//! steps are internal so the compiler flags anything left unused.

pub(crate) mod color;
pub(crate) mod debug;
pub(crate) mod geometry;
pub(crate) mod inspect;
pub(crate) mod lanes;
pub(crate) mod overlay;
pub(crate) mod parallel;
pub(crate) mod post;
pub(crate) mod raster;
pub(crate) mod sample;
pub(crate) mod shading;
pub(crate) mod shadow;
pub(crate) mod sky;
pub(crate) mod surface;
pub(crate) mod target;

pub use debug::View;
pub use inspect::{Inspection, ObjectReport, PixelReport};

use crate::camera::Camera;
use crate::canvas::Canvas;
use crate::math::Mat4;
use crate::scene::{Object, Pattern, Scene};
use crate::text::{Glyphs, TextDraw};
use geometry::{Cull, TriangleList};
use lanes::Vec3x4;
use shading::ShadeContext;
use shadow::ShadowMap;
use std::ops::AddAssign;
use std::time::Instant;
use target::{Bins, Framebuffer};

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
    shadow: ShadowMap,
    geometry: TriangleList,
    bins: Bins,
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
            shadow: ShadowMap::new(shadow::SHADOW_MAP_SIZE),
            geometry,
            bins: Bins::default(),
        }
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

    /// Depth of the last frame: 0 = near plane, 1 = far plane, infinity = sky.
    pub fn depth(&self) -> &[f32] {
        &self.frame.depth
    }

    /// Draws one frame of `scene` from `camera`, with animation at `time` seconds.
    pub fn render(&mut self, scene: &Scene, camera: &Camera, time: f32) -> FrameStats {
        debug_assert!((scene.env.sun_dir.length() - 1.0).abs() < 1e-3, "Environment::sun_dir must be normalized");
        let threads = self.settings.threads.max(1);
        let mut ms = PassTimes::default();
        let mut clock = Instant::now();
        let mut lap = || {
            let elapsed = clock.elapsed().as_secs_f32() * 1000.0;
            clock = Instant::now();
            elapsed
        };

        // 1. Model matrices.
        let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(time)).collect();

        // 2. Shadows.
        let shadow = if self.settings.shadows {
            self.shadow.build(scene, &models, threads);
            Some(&self.shadow)
        } else {
            None
        };
        ms.shadow = lap();

        // 3. Geometry.
        let (width, height) = (self.frame.width, self.frame.height);
        let aspect = width as f32 / height as f32;
        let view_proj = camera.projection(aspect) * camera.view();
        self.geometry.begin(view_proj, width, height, Cull::Back);
        self.geometry.add_scene(scene, &models, |_| true);
        ms.geometry = lap();

        // 4. Raster, shading and sky, one band of rows per task.
        let ctx = ShadeContext { env: &scene.env, eye: camera.position, shadow };
        let rays = camera.ray_basis(aspect);
        let triangles = &self.geometry.triangles;
        self.bins.sort(triangles, height, parallel::rows_per_band(height, threads));
        let bins = &self.bins;
        let view = self.settings.view;
        let uvs = &self.geometry.uvs;
        let surfaces = surfaces(scene, time);
        let pixels_per_band = parallel::run_each(self.frame.bands(threads), threads, |mut band| {
            band.depth.fill(f32::INFINITY);
            let mut shaded = 0;
            for &index in bins.of(&band) {
                let t = &triangles[index as usize];
                let material = &scene.objects[t.object].material;
                shaded += match (view, surfaces.get(t.object).and_then(Option::as_ref)) {
                    (View::Lit, None) => raster::fill_quads(&mut band, t, |world, normal| {
                        let albedo = surface::albedo4(material, world);
                        color::encode4(shading::shade4(&ctx, material, world, normal, albedo))
                    }),
                    (View::Lit, Some(s)) => {
                        let corner_uvs = if s.uv { uvs.get(index as usize) } else { None };
                        raster::fill_textured(&mut band, t, corner_uvs, |lanes| {
                            let albedo = Vec3x4::new(lanes.each_ref().map(|l| surface::textured(s, l)));
                            let world = Vec3x4::new(lanes.each_ref().map(|l| l.world));
                            let normal = Vec3x4::new(lanes.each_ref().map(|l| l.normal));
                            color::encode4(shading::shade4(&ctx, material, world, normal, albedo))
                        })
                    }
                    _ => raster::fill(&mut band, t, |f| debug::color(view, &ctx, f, t.object)),
                };
            }
            match view {
                View::Lit => sky::fill_background(&mut band, &scene.env, &rays),
                _ => debug::fill_background(&mut band),
            }
            shaded
        });
        ms.pixels = lap();

        // 5. Full-image effects.
        if self.settings.antialias && view == View::Lit {
            post::fxaa(&self.frame.color, &mut self.output, width, height, threads);
        } else {
            self.output.copy_from_slice(&self.frame.color);
        }

        // 6. Overlay.
        if self.settings.boxes {
            overlay::draw_boxes(&mut Canvas::new(&mut self.output, width, height), scene, &view_proj, time);
        }
        ms.post = lap();

        FrameStats {
            triangles: scene.triangle_count(),
            on_screen: triangles.len(),
            pixels_shaded: pixels_per_band.iter().sum(),
            ms,
        }
    }

    /// Draws text over the last frame's finished picture (after post and the
    /// boxes), each glyph baked once into `glyphs`. The rule is in [`crate::text::draw()`].
    pub fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) {
        crate::text::draw(&mut self.output, self.frame.width, self.frame.height, glyphs, items);
    }

    /// Reports what `camera` sees of each object at `time` (see [`Inspection`]),
    /// at this renderer's size and with its shadow setting. The picture is not touched.
    pub fn inspect(&mut self, scene: &Scene, camera: &Camera, time: f32) -> Inspection {
        let threads = self.settings.threads.max(1);
        let models: Vec<Mat4> = scene.objects.iter().map(|o| o.model_matrix(time)).collect();
        let shadow = if self.settings.shadows {
            self.shadow.build(scene, &models, threads);
            Some(&self.shadow)
        } else {
            None
        };
        let (width, height) = (self.frame.width, self.frame.height);
        let view_proj = camera.projection(width as f32 / height as f32) * camera.view();
        self.geometry.begin(view_proj, width, height, Cull::Back);
        self.geometry.add_scene(scene, &models, |_| true);
        inspect::inspect(scene, camera, time, &self.geometry, shadow, (width, height), threads)
    }
}

/// Each object's [`surface::Surface`] at `time` if it shows an image (or the
/// missing-image checker); empty when none does, so plain scenes pay nothing.
/// An image the card has no array for draws as missing here too ([`sample::arrays`]).
fn surfaces<'a>(scene: &'a Scene, time: f32) -> Vec<Option<surface::Surface<'a>>> {
    if !scene.objects.iter().any(|o| o.material.is_textured()) {
        return Vec::new();
    }
    let (places, _) = sample::arrays(scene.textures.iter().map(|t| &**t));
    let surface = |o: &'a Object| {
        let mut s = surface::Surface::new(o, &scene.textures, scene.mesh(o.mesh).has_uvs(), time);
        if let Pattern::Texture(t) = o.material.pattern {
            s.texture = s.texture.filter(|_| places.get(t.index as usize).is_some_and(Option::is_some));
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
    fn pass_times_add_up_and_average() {
        let one = PassTimes { shadow: 1.0, geometry: 2.0, pixels: 3.0, post: 4.0 };
        let mut sum = PassTimes::default();
        sum += one;
        sum += one;
        assert_eq!(sum.divided(2.0), one);
    }
}
