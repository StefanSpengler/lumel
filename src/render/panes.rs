//! Several cameras in one frame ([`Pane`]): each draws into its own part of
//! the window ([`Viewport`]), in the order given, so later ones cover
//! earlier ones where they overlap; window pixels no pane covers are black.
//!
//! The model matrices and the sun's shadow map are made once per frame and
//! shared (the light doesn't depend on who looks). Each pane then runs the
//! camera steps (geometry, pixels, sky, anti-aliasing, boxes) at its own
//! size, as if it were a picture of its own, and is copied into place: a
//! pane fills its whole viewport the way a full-window picture of that size
//! would, and anti-aliasing never blends two cameras' pixels across a
//! seam. A pane that covers the whole window draws straight into the output,
//! so a frame with one full-window camera is exactly the old single picture.
//!
//! A pane leaves out the objects in its hidden layers (`Object::layers &
//! Pane::hide`): no surface, so nothing of them shows through that camera;
//! their shadows stay (one shadow map for the frame; an object can also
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
        let models = self.begin_frame(scene, time);
        ms.shadow = clock.elapsed().as_secs_f32() * 1000.0;
        let (width, height) = (self.frame.width, self.frame.height);
        let full = [0, 0, width, height];
        if panes.first().and_then(|p| p.viewport.pixels(width, height)) != Some(full) {
            self.output.fill(0);
        }
        let (mut on_screen, mut pixels_shaded) = (0, 0);
        for pane in panes {
            let Some(area) = pane.viewport.pixels(width, height) else { continue };
            let shadow = self.settings.shadows.then_some(&self.shadow);
            let work = Work { geometry: &mut self.geometry, bins: &mut self.bins, shadow, settings: self.settings };
            let what = (&pane.camera, pane.hide);
            let (seen, shaded) = if area == full {
                let target = Target { frame: &mut self.frame, output: &mut self.output };
                draw_view(work, target, scene, &models, what, time, &mut ms)
            } else {
                let [x, y, w, h] = area;
                let keep = matches!(&self.pane, Some(p) if (p.frame.width, p.frame.height) == (w, h));
                if !keep {
                    self.pane = Some(Box::new(PaneTarget { frame: Framebuffer::new(w, h), output: vec![0; w * h] }));
                }
                let p = self.pane.as_deref_mut().expect("made above");
                let target = Target { frame: &mut p.frame, output: &mut p.output };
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
}
