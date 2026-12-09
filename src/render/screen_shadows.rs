//! One camera's ambient occlusion (`ao`) and contact shadows (`contact`)
//! as pictures of their own, worked out from the depth of what shows
//! before the lit pass (`Renderer`'s step 4: the opaque triangles' depth
//! first, as the card's depth prepass), then read by `shading` at each
//! pixel: occlusion on the sky's light and reflection, contact on the sun.
//! Both are kept in 8 bits a pixel, as the card's R8 pictures; the buffers
//! stay between frames and only grow with the pane.

use super::debug::View;
use super::geometry::TriangleList;
use super::lanes::{Vec3x4, F4};
use super::parallel;
use super::screen_space::ScreenSpace;
use super::target::{row_chunks, split_bands, Framebuffer};
use crate::camera::Camera;
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::{Ao, Contact, Environment, Scene};

/// The pictures, kept between frames.
#[derive(Default)]
pub struct ScreenShadows {
    raw: Vec<u8>,
    ao: Vec<u8>,
    contact: Vec<u8>,
    /// The depth of only the surfaces that cast no shadow (`shadow off`), and which pixels show a caster.
    unshadowed: Vec<f32>,
    casters: Vec<bool>,
}

/// Fills each row of `out` (a `width` wide picture) with `f(x, y)` on `threads` threads.
fn fill_rows(out: &mut [u8], width: usize, height: usize, threads: usize, f: impl Fn(usize, usize) -> u8 + Sync) {
    let rows = parallel::rows_per_band(height, threads);
    parallel::run_each(row_chunks(out, width, rows).collect(), threads, |(y0, chunk)| {
        for (i, v) in chunk.iter_mut().enumerate() {
            *v = f(i % width, y0 + i / width);
        }
    });
}

impl ScreenShadows {
    /// One camera's pictures for a frame in `view` (`sun`: the sun's shadows
    /// are drawn): what `env` turns on in the lit view (contact only with the
    /// sun's shadows), the `ao` or `contact` view's own whether on or not, or
    /// none. Draws the opaque triangles of `geometry` (sorted into bands) into
    /// `frame`'s depth first; the lit pass then draws over it as always.
    pub fn for_view<'a>(
        &'a mut self,
        scene: &Scene,
        (view, sun): (View, bool),
        geometry: &TriangleList,
        frame: &mut Framebuffer,
        camera: &Camera,
        threads: usize,
    ) -> Option<Lookup<'a>> {
        let env = &scene.env;
        let (ao, contact) = match view {
            View::Lit => (env.ao.drawn(), env.contact.drawn() && sun),
            View::Ao => (true, false),
            View::Contact => (false, true),
            _ => (false, false),
        };
        if !(ao || contact) {
            return None;
        }
        let (width, height) = (frame.width, frame.height);
        let mut bands = split_bands::<u64>(width, height, None, &mut frame.depth, threads);
        parallel::run_each(bands.iter_mut().collect(), threads, |band| {
            band.depth.fill(f32::INFINITY);
            for (_, t, _) in geometry.in_band(band.y0) {
                super::raster::fill(band, t, |_| 0);
            }
        });
        // Contact shadows count only what casts: the pixels where the nearest surface is a `shadow off` one.
        let any_unshadowed = contact && scene.has_unshadowed();
        if any_unshadowed {
            self.unshadowed.clear();
            self.unshadowed.resize(width * height, f32::INFINITY);
            let mut bands = split_bands::<u64>(width, height, None, &mut self.unshadowed, threads);
            parallel::run_each(bands.iter_mut().collect(), threads, |band| {
                for (_, t, _) in geometry.in_band(band.y0) {
                    if scene.objects[t.object].shadow_cells() == 0 {
                        super::raster::fill(band, t, |_| 0);
                    }
                }
            });
            self.casters.clear();
            let nearest = frame.depth.iter().zip(&self.unshadowed);
            self.casters.extend(nearest.map(|(d, u)| d != u));
        }
        let env = Environment { ao: Ao { on: ao, ..env.ao }, contact: Contact { on: contact, ..env.contact }, ..*env };
        let projection = camera.projection(width as f32 / height as f32);
        let space = ScreenSpace::new(&projection, (width, height));
        let view_proj = projection * camera.view();
        Some(self.build(&env, (&space, &camera.view(), view_proj), (&frame.depth, any_unshadowed), threads))
    }

    /// Works out the pictures `env` turns on from a pane's `depth`, seen
    /// through `space` with view matrix `view`; returns what shading reads.
    fn build<'a>(
        &'a mut self,
        env: &Environment,
        (space, view, view_proj): (&ScreenSpace, &Mat4, Mat4),
        (depth, unshadowed): (&[f32], bool),
        threads: usize,
    ) -> Lookup<'a> {
        let (w, h) = (space.width(), space.height());
        let n = w * h;
        let (ao_on, contact_on) = (env.ao.drawn(), env.contact.drawn());
        if ao_on {
            let ao = env.ao;
            let scale = ao.scale();
            let (rw, rh) = super::ao::raw_size(space, scale);
            self.raw.resize(rw * rh, 0);
            self.ao.resize(n, 0);
            fill_rows(&mut self.raw, rw, rh, threads, |x, y| {
                super::ao::to_byte(super::ao::raw(space, depth, (x * scale, y * scale), (x, y), &ao))
            });
            let raw = &self.raw;
            fill_rows(&mut self.ao, w, h, threads, |x, y| {
                super::ao::to_byte(super::ao::blur(space, depth, (raw, scale), (x, y), ao.intensity))
            });
        }
        if contact_on {
            self.contact.resize(n, 0);
            let sun = view.transform(Vec4::new(env.sun_dir.x, env.sun_dir.y, env.sun_dir.z, 0.0)).xyz().normalize();
            let c = env.contact;
            let casters = unshadowed.then_some(&self.casters[..]);
            fill_rows(&mut self.contact, w, h, threads, |x, y| {
                super::ao::to_byte(super::contact::share(space, (depth, casters), (x, y), &c, sun))
            });
        }
        Lookup {
            view_proj,
            size: (w, h),
            ao: ao_on.then(|| &self.ao[..n]),
            contact: contact_on.then(|| &self.contact[..n]),
        }
    }
}

/// What shading reads of the pictures: each pixel found from its world
/// point (a lit pixel's point lies at its centre, so the pixel it lands in
/// is its own).
pub struct Lookup<'a> {
    view_proj: Mat4,
    size: (usize, usize),
    ao: Option<&'a [u8]>,
    contact: Option<&'a [u8]>,
}

impl Lookup<'_> {
    fn index(&self, p: Vec3) -> usize {
        let c = self.view_proj.transform(Vec4::point(p));
        let (w, h) = self.size;
        let x = ((c.x / c.w + 1.0) * 0.5 * w as f32) as usize;
        let y = ((1.0 - c.y / c.w) * 0.5 * h as f32) as usize;
        y.min(h - 1) * w + x.min(w - 1)
    }

    /// One pixel's occlusion and contact share (the `ao` and `contact` views).
    pub fn at(&self, world: Vec3) -> (f32, f32) {
        let i = self.index(world);
        let read = |p: Option<&[u8]>| p.map_or(1.0, |p| p[i] as f32 / 255.0);
        (read(self.ao), read(self.contact))
    }

    /// Four pixels' occlusion of the sky's light and their contact share of
    /// the sun (1 where a picture is off).
    pub fn at4(&self, world: Vec3x4) -> (F4, F4) {
        let i: [usize; 4] = std::array::from_fn(|k| self.index(world.lane(k)));
        let read = |p: Option<&[u8]>| F4::new(i.map(|i| p.map_or(1.0, |p| p[i] as f32 / 255.0)));
        (read(self.ao), read(self.contact))
    }
}
