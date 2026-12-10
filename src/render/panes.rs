//! Several cameras in one frame ([`Pane`]): each draws into its own part of
//! the window ([`Viewport`]), in the order given, so later ones cover
//! earlier ones where they overlap; window pixels no pane covers are black.
//!
//! The model matrices and the spot shadow tiles are made once per frame and
//! shared (they don't depend on who looks). The sun's shadow zones follow
//! a camera (`cascades`), so each pane draws its own first. Each pane then runs the
//! camera steps (geometry, pixels, sky, anti-aliasing, boxes) at its own
//! size, as if it were a picture of its own, and is copied into place: a
//! pane fills its whole viewport the way a full-window picture of that size
//! would, and anti-aliasing never blends two cameras' pixels across a
//! seam. A pane that covers the whole window draws straight into the output,
//! so a frame with one full-window camera is exactly the old single picture.
//!
//! A pane leaves out the objects in its hidden layers (`Object::layers &
//! Pane::hide`): no surface, so nothing of them shows through that camera;
//! their shadows stay (shadow maps draw every caster; an object can also
//! have `casts_shadow` off).

use super::target::Framebuffer;
use super::{draw_view, FrameStats, PassTimes, Renderer, Target, Work};
use crate::camera::{Camera, Viewport};
use crate::scene::{Layers, Scene};
use std::time::Instant;

/// One camera's picture in a frame: the camera, the part of the window it
/// draws into, and the layers it doesn't show (a bit per layer; 0 hides nothing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pane {
    pub camera: Camera,
    pub viewport: Viewport,
    pub hide: Layers,
}

impl Pane {
    /// The whole window through `camera`, hiding nothing.
    pub fn full(camera: Camera) -> Pane {
        Pane { camera, viewport: Viewport::FULL, hide: 0 }
    }
}

/// Pane buffers of this many sizes are kept between frames (more panes of
/// other sizes still draw, making buffers as they go).
const KEPT_SIZES: usize = 8;

/// The buffers of a pane smaller than the window, kept between frames.
pub(crate) struct PaneTarget {
    frame: Framebuffer,
    output: Vec<u32>,
}

impl Renderer {
    /// Draws one frame of `scene` at `time` through every pane in order (see
    /// the module doc). The stats add up every pane's.
    pub fn render_panes(&mut self, scene: &Scene, panes: &[Pane], time: f32) -> FrameStats {
        let mut ms = PassTimes::default();
        let clock = Instant::now();
        let another_scene = self.shapes.another_scene(scene);
        self.taa.iter_mut().for_each(|h| h.begin_frame(another_scene));
        let models = self.begin_frame(scene, time);
        // Motion blur needs the frame before's placements too (`blur`).
        let lit = self.settings.view == super::View::Lit;
        let outputs = super::gbuffer::wanted(self.settings.view)
            || (lit && panes.iter().any(|p| p.camera.film.blur.shutter > 0.0));
        self.motion.begin(scene, &models, outputs);
        ms.shadow = clock.elapsed().as_secs_f32() * 1000.0;
        let (width, height) = (self.frame.width, self.frame.height);
        let full = [0, 0, width, height];
        if panes.first().and_then(|p| p.viewport.pixels(width, height)) != Some(full) {
            self.output.fill(0);
        }
        let (mut on_screen, mut pixels_shaded) = (0, 0);
        self.meters.resize(panes.len(), None);
        let sun = self.sun_shadows(scene);
        for (index, (pane, meter)) in panes.iter().zip(&mut self.meters).enumerate() {
            let Some(area) = pane.viewport.pixels(width, height) else { continue };
            let camera = Camera { film: super::meter::film_of(&pane.camera.film, index), ..pane.camera };
            // The sun's zones follow this camera.
            let shadow = if sun {
                let clock = Instant::now();
                if panes.len() > 1 {
                    self.sun.forget(); // each camera has zones of its own: none are kept
                }
                let aspect = area[2] as f32 / area[3] as f32;
                self.sun.build(scene, &models, (&camera, aspect), time, self.settings.threads.max(1));
                ms.shadow += clock.elapsed().as_secs_f32() * 1000.0;
                Some(&self.sun)
            } else {
                None
            };
            // Motion blur: this camera against the one it had the frame before (`blur`), without jitter.
            if self.eyes.len() <= index {
                self.eyes.resize(index + 1, None);
            }
            let blurred = lit && camera.film.blur.shutter > 0.0;
            let then = std::mem::replace(&mut self.eyes[index], blurred.then_some(camera));
            let blur = blurred
                .then(|| super::blur::Plan::of(&camera, then.as_ref(), self.motion.moved, (area[2], area[3])))
                .flatten();
            // A temporal camera draws jittered (`taa`); its sun zones above came from the camera as it is.
            let temporal = self.settings.antialias
                && self.settings.view == super::View::Lit
                && camera.film.antialiasing == super::taa::Method::Taa;
            if self.taa.len() <= index {
                self.taa.resize_with(index + 1, Default::default);
            }
            let plan = temporal.then(|| self.taa[index].plan(&camera, (area[2], area[3])));
            let camera = plan.map_or(camera, |p| super::taa::jittered(&camera, p.jitter, (area[2], area[3])));
            let taa = plan.map(|p| (p, &mut self.taa[index]));
            // This camera the frame before, for the motion view (`gbuffer`).
            let before = outputs.then(|| {
                let view_proj = camera.projection(area[2] as f32 / area[3] as f32) * camera.view();
                (self.motion.before.clone(), self.motion.camera(index, view_proj))
            });
            let work = Work {
                geometry: &mut self.geometry,
                shadow,
                settings: self.settings,
                sky: &self.sky,
                bounce: self.bounce.volume(),
                rows: &self.rows,
                lamps: &self.lamps,
                grid: &mut self.grid,
                spots: &self.spots,
                translucent: &mut self.translucent,
                before,
                bloom: &mut self.bloom,
                grades: &mut self.grades,
                screen: &mut self.screen,
                taa,
                dof: &mut self.dof,
                blur: blur.map(|p| (p, &mut self.blur)),
                fog: &mut self.fog,
            };
            let what = (&camera, pane.hide);
            let (seen, shaded) = if area == full {
                let target = Target { frame: &mut self.frame, output: &mut self.output, meter };
                draw_view(work, target, scene, &models, what, time, &mut ms)
            } else {
                let [x, y, w, h] = area;
                // One kept buffer per pane size; a few at most (sizes change only on a resize).
                let index = match self.panes.iter().position(|p| (p.frame.width, p.frame.height) == (w, h)) {
                    Some(i) => i,
                    None => {
                        if self.panes.len() >= KEPT_SIZES {
                            self.panes.remove(0);
                        }
                        self.panes.push(PaneTarget { frame: Framebuffer::new(w, h), output: vec![0; w * h] });
                        self.panes.len() - 1
                    }
                };
                let p = &mut self.panes[index];
                let target = Target { frame: &mut p.frame, output: &mut p.output, meter };
                let counts = draw_view(work, target, scene, &models, what, time, &mut ms);
                for (row, line) in p.output.chunks_exact(w).enumerate() {
                    let at = (y + row) * width + x;
                    self.output[at..at + w].copy_from_slice(line);
                }
                counts
            };
            on_screen += seen;
            pixels_shaded += shaded;
        }
        self.motion.end(outputs);
        FrameStats { triangles: scene.triangle_count(), on_screen, pixels_shaded, ms }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::render::RenderSettings;

    fn renderer(width: usize, height: usize) -> Renderer {
        Renderer::with_settings(width, height, RenderSettings { threads: 3, ..RenderSettings::default() })
    }

    #[test]
    fn one_full_pane_is_the_single_picture() {
        let scene = crate::demo::build_scene(None);
        let camera = crate::demo::default_camera();
        let mut a = renderer(96, 54);
        a.render(&scene, &camera, 1.0);
        let mut b = renderer(96, 54);
        b.render_panes(&scene, &[Pane::full(camera)], 1.0);
        assert_eq!(a.pixels(), b.pixels());
    }

    #[test]
    fn a_pane_is_the_picture_of_its_size_pasted_in_place_over_the_one_before() {
        let scene = crate::demo::build_scene(None);
        let main = crate::demo::default_camera();
        let corner = Camera::new(Vec3::new(4.0, 6.0, 6.0)).looking_at(Vec3::ZERO);
        let viewport = Viewport { x: 0.5, y: 0.25, width: 0.25, height: 0.5 };
        let mut framed = renderer(96, 64);
        framed.render_panes(&scene, &[Pane::full(main), Pane { camera: corner, viewport, hide: 0 }], 1.0);
        let mut alone = renderer(24, 32);
        alone.render(&scene, &corner, 1.0);
        let mut whole = renderer(96, 64);
        whole.render(&scene, &main, 1.0);
        for y in 0..64 {
            for x in 0..96 {
                let inside = (48..72).contains(&x) && (16..48).contains(&y);
                let want = if inside { alone.pixels()[(y - 16) * 24 + x - 48] } else { whole.pixels()[y * 96 + x] };
                assert_eq!(framed.pixels()[y * 96 + x], want, "pixel {x},{y}");
            }
        }
        // Only a corner pane: the rest of the window is black.
        framed.render_panes(&scene, &[Pane { camera: corner, viewport, hide: 0 }], 1.0);
        assert_eq!(framed.pixels()[0], 0);
    }

    #[test]
    fn a_pane_leaves_out_its_hidden_layers_only() {
        let mut scene = crate::demo::build_scene(None);
        let camera = crate::demo::default_camera();
        let red = scene.find("red sphere").expect("the demo has it");
        scene.objects[red].layers = 0b10;
        let mut seen = renderer(96, 54);
        seen.render_panes(&scene, &[Pane { hide: 0b01, ..Pane::full(camera) }], 1.0);
        let mut plain = renderer(96, 54);
        plain.render(&scene, &camera, 1.0);
        assert_eq!(seen.pixels(), plain.pixels(), "another layer hidden: the same picture");
        let mut hidden = renderer(96, 54);
        hidden.render_panes(&scene, &[Pane { hide: 0b10, ..Pane::full(camera) }], 1.0);
        let report = hidden.inspect_pane(&scene, &Pane { hide: 0b10, ..Pane::full(camera) }, 1.0);
        assert_eq!(report.objects[red].visible_pixels, 0, "hidden from this camera");
        assert_ne!(hidden.pixels(), plain.pixels());
    }

    #[test]
    fn inspecting_a_pane_speaks_in_window_pixels() {
        let scene = crate::demo::build_scene(None);
        let camera = crate::demo::default_camera();
        let red = scene.find("red sphere").expect("the demo has it");
        let pane = Pane { viewport: Viewport { x: 0.5, y: 0.25, width: 0.5, height: 0.75 }, ..Pane::full(camera) };
        let report = renderer(96, 64).inspect_pane(&scene, &pane, 1.0);
        let [x0, y0, x1, y1] = report.objects[red].screen_box.expect("the sphere shows");
        assert!(x0 >= 48 && y0 >= 16, "inside the pane: {:?}", [x0, y0, x1, y1]);
        let hit = report.at((x0 + x1) / 2, (y0 + y1) / 2).expect("its box's centre shows something");
        assert_eq!(hit.object, red, "the box's centre is the sphere");
        // A viewport too small for one pixel draws nothing, so it sees nothing.
        let none = Pane { viewport: Viewport { x: 0.0, y: 0.0, width: 0.001, height: 1.0 }, ..Pane::full(camera) };
        let report = renderer(96, 64).inspect_pane(&scene, &none, 1.0);
        assert!(report.objects.iter().all(|o| o.visible_pixels == 0 && o.screen_box.is_none()));
        assert_eq!(report.at(0, 0), None);
    }

    #[test]
    fn panes_of_two_sizes_keep_their_buffers_between_frames() {
        let scene = crate::demo::build_scene(None);
        let camera = crate::demo::default_camera();
        let small = Viewport { x: 0.0, y: 0.0, width: 0.25, height: 0.25 };
        let wide = Viewport { x: 0.5, y: 0.5, width: 0.5, height: 0.25 };
        let panes = [Pane { viewport: small, ..Pane::full(camera) }, Pane { viewport: wide, ..Pane::full(camera) }];
        let mut r = renderer(96, 64);
        r.render_panes(&scene, &panes, 1.0);
        let first = r.pixels().to_vec();
        let kept: Vec<*const u32> = r.panes.iter().map(|p| p.output.as_ptr()).collect();
        r.render_panes(&scene, &panes, 1.0);
        assert_eq!(r.pixels(), first);
        assert_eq!(kept.len(), 2);
        assert_eq!(r.panes.iter().map(|p| p.output.as_ptr()).collect::<Vec<_>>(), kept, "no new buffers");
    }
}
