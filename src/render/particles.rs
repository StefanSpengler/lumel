//! Drawing particles (`crate::particles`): the part both renderers share,
//! worked out once per view on the processor, then the CPU's pixels
//! (`particles/draw.rs`; the card's are `gpu12/passes.rs`).
//!
//! [`Prepared::prepare`] turns every shown swarm into [`Sprite`]s: each
//! particle where it is at the frame's time (moved along its velocity
//! since its step), its size, colour and opacity from its curves, lit and
//! fogged at its centre (fog like a surface's, into the same haze), as a
//! premultiplied colour, then projected to a flat shape in the view's
//! pixels: a square, or a rectangle drawn out along its on-screen motion
//! (`particle-stretch`). A swarm's sprites draw far to near (unless it
//! only adds light: then in the order they were made). Each swarm is a
//! [`Group`] with the see-through sort's keys (`translucent`): its
//! object's `order`, then the camera's distance to its particles' centre;
//! [`Prepared::rank`] says how many see-through objects draw before it,
//! so both renderers interleave the two lists the same way.
//!
//! A pixel of a sprite (both renderers, same maths): `s`, `t` from -1 to 1
//! across its shape; the round dot `(1 - s^2 - t^2)^2` (0 at its edge, so
//! the card's and the CPU's edge pixels agree); the soft fade
//! `clamp((scene - particle) / particle-soft, 0, 1)` in metres along the
//! view, 1 over the sky; then `light = color * k + light * (1 - alpha * k)`
//! with `k` the dot times the fade, in float32, rounded toward zero into
//! the float16 light (`half`). Only the lit view draws particles.

mod draw;
mod sort;
#[cfg(test)]
mod tests;

pub use draw::draw_until;

use super::ambient::SkyLight;
use super::lanes::Vec3x4;
use super::sky;
use super::translucent::Translucent;
use crate::camera::Camera;
use crate::math::{Mat4, Vec3, Vec4};
use crate::particles::{keys, place, Particle, Space, Swarm};
use crate::scene::{Layers, Scene};

/// One particle as drawn: 64 bytes, the card's instance layout (`gpu12/pipelines.rs`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite {
    /// Its centre in the view's pixels from the top-left.
    pub center: [f32; 2],
    /// Its depth as the depth buffer holds it (0 near, 1 far).
    pub depth: f32,
    /// Metres along the view ([`Lens::distance`] of `depth`).
    pub distance: f32,
    /// Half its shape across and along, in pixels.
    pub across: [f32; 2],
    pub along: [f32; 2],
    /// The light it adds (premultiplied), and how much of what is behind it it hides.
    pub color: [f32; 4],
    /// 1 / particle-soft (huge for a hard cut).
    pub soft: f32,
    pub pad: [f32; 3],
}

/// Turns a depth-buffer value back into metres along the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub orthographic: bool,
    /// The projection's third row: clip z = m22 * z + m23.
    pub m22: f32,
    pub m23: f32,
}

impl Lens {
    pub fn of(projection: &Mat4, orthographic: bool) -> Lens {
        Lens { orthographic, m22: projection.m[2][2], m23: projection.m[2][3] }
    }

    /// Metres along the view of a point at depth `d` (0 near, 1 far).
    #[inline(always)]
    pub fn distance(&self, d: f32) -> f32 {
        let ndc = d * 2.0 - 1.0;
        if self.orthographic {
            (self.m23 - ndc) / self.m22
        } else {
            self.m23 / (ndc + self.m22)
        }
    }
}

/// One swarm's sprites in [`Prepared::sprites`] and its sort keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    pub swarm: usize,
    pub start: usize,
    pub end: usize,
    pub order: f32,
    pub distance: f32,
    /// How many see-through objects draw before it ([`Prepared::rank`]).
    pub rank: usize,
}

/// A view's sprites, kept between frames so a frame allocates nothing new.
#[derive(Default)]
pub struct Prepared {
    pub sprites: Vec<Sprite>,
    pub groups: Vec<Group>,
    pub lens: Option<Lens>,
    /// Each sprite's sort key while a swarm is sorted (`sort::far_first`).
    keys: Vec<u64>,
    spare: Vec<u64>,
    scratch: Vec<Sprite>,
    /// One per chunk of particles made on another core.
    buffers: Vec<Vec<Sprite>>,
    placed: Vec<(Vec3, Vec3)>,
    /// The rows each sprite can touch in a view `height` tall, so a band
    /// skips the sprites that miss it at once (`draw.rs`).
    rows: Vec<[u32; 2]>,
    height: usize,
}

/// The most a sprite's shape reaches from its centre, in pixels (one the camera is inside of).
const MOST_PIXELS: f32 = 8192.0;

/// Particles per chunk when a swarm's sprites are made on all cores (a
/// swarm under two chunks is made on one).
const CHUNK: usize = 4096;

impl Prepared {
    /// The sprites `camera` sees of `scene`'s swarms at `time` on a
    /// `width` x `height` view, its `hide` layers left out (see the module doc).
    pub fn prepare(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        (width, height): (usize, usize),
        time: f32,
        hide: Layers,
        sky: &SkyLight,
    ) {
        self.sprites.clear();
        self.groups.clear();
        self.rows.clear();
        let shown = |s: &Swarm| !s.hidden && s.layers & hide == 0 && !s.particles.is_empty();
        if !scene.particles.iter().any(shown) {
            self.lens = None;
            return;
        }
        let projection = camera.projection(width as f32 / height as f32);
        let view_proj = projection * camera.view();
        let lens = Lens::of(&projection, camera.parallel().is_some());
        self.lens = Some(lens);
        let size = (width as f32, height as f32);
        let pre = camera.film.pre_scale();
        for (index, swarm) in scene.particles.iter().enumerate().filter(|(_, s)| shown(s)) {
            let frame = match (swarm.emitter.space, swarm.ride) {
                (Space::Local, Some(i)) => frame_at(scene, i as usize, time).unwrap_or(swarm.frame),
                _ => swarm.frame,
            };
            let ahead = (time - swarm.time).clamp(0.0, 2.0 * crate::control::STEP);
            let start = self.sprites.len();
            let mut middle = Vec3::ZERO;
            self.placed.clear();
            for p in &swarm.particles {
                let pair = place(swarm, &frame, p, ahead);
                middle += pair.0;
                self.placed.push(pair);
            }
            let make = |(p, &(at, velocity)): (&Particle, &(Vec3, Vec3))| {
                let u = (p.age + ahead) / p.life;
                let mut s =
                    sprite((scene, sky), camera, (&view_proj, &projection, lens), size, swarm, (at, velocity), u)?;
                // Pre-exposed like the light it goes over (`Film::pre_scale`; times a power of two, exact).
                for c in &mut s.color[..3] {
                    *c *= pre;
                }
                Some(s)
            };
            if swarm.particles.len() < CHUNK * 2 {
                self.sprites.extend(swarm.particles.iter().zip(&self.placed).filter_map(make));
            } else {
                // Each particle's sprite depends on it alone: chunks on all cores,
                // joined in order, into buffers kept from frame to frame.
                let chunks = swarm.particles.chunks(CHUNK);
                let n = chunks.len();
                let mut buffers = std::mem::take(&mut self.buffers);
                buffers.resize_with(buffers.len().max(n), Vec::new);
                let jobs: Vec<_> = chunks.zip(self.placed.chunks(CHUNK)).zip(buffers.drain(..n)).collect();
                let done =
                    super::parallel::run_each(jobs, super::parallel::default_threads(), |((ps, placed), mut buf)| {
                        buf.clear();
                        buf.extend(ps.iter().zip(placed).filter_map(make));
                        buf
                    });
                for buf in done {
                    self.sprites.extend_from_slice(&buf);
                    buffers.push(buf);
                }
                self.buffers = buffers;
            }
            if self.sprites.len() == start {
                continue;
            }
            let middle = middle * (1.0 / swarm.particles.len() as f32);
            let to = middle - camera.position;
            let distance = camera.parallel().map_or(to.length(), |f| to.dot(f));
            let (order, end) = (swarm.order + 0.0, self.sprites.len());
            self.groups.push(Group { swarm: index, start, end, order, distance: distance + 0.0, rank: 0 });
            if swarm.emitter.blend < 1.0 {
                self.sort_far_first(start, end);
            }
        }
        self.height = height;
        self.rows.clear();
        self.rows.extend(self.sprites.iter().map(|s| draw::rows(s, height)));
    }

    /// Puts `sprites[start..end]` far to near (ties: the order they were made).
    fn sort_far_first(&mut self, start: usize, end: usize) {
        sort::far_first(&self.sprites[start..end], &mut self.keys, &mut self.spare);
        self.scratch.clear();
        self.scratch.extend(self.keys.iter().map(|&k| self.sprites[start + k as u32 as usize]));
        self.sprites[start..end].copy_from_slice(&self.scratch);
    }

    /// Gives each group its place among `see` (the see-through objects in
    /// drawing order, `translucent::order`) and puts the groups in drawing
    /// order: lower `order` first, then farther first; a see-through object
    /// with the same keys draws first, then swarms by their index.
    pub fn rank(&mut self, see: &[Translucent]) {
        for g in &mut self.groups {
            g.rank = see.partition_point(|t| t.order < g.order || (t.order == g.order && t.distance >= g.distance));
        }
        self.groups.sort_by(|a, b| {
            (a.rank.cmp(&b.rank))
                .then(a.order.total_cmp(&b.order))
                .then(b.distance.total_cmp(&a.distance))
                .then(a.swarm.cmp(&b.swarm))
        });
    }

    /// Whether anything is drawn.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// Drawn object `i`'s frame (place and turn) at `time`, if it is there.
fn frame_at(scene: &Scene, i: usize, time: f32) -> Option<Mat4> {
    let o = scene.objects.get(i)?;
    Some(Mat4::translation(o.position_at(time)) * o.turn_matrix(time))
}

/// One particle at `at` moving at `velocity`, `u` of its life gone, as a
/// sprite in a view of `size` pixels; `None` when it is outside the view.
fn sprite(
    (scene, sky): (&Scene, &SkyLight),
    camera: &Camera,
    (view_proj, projection, lens): (&Mat4, &Mat4, Lens),
    (w, h): (f32, f32),
    swarm: &Swarm,
    (at, velocity): (Vec3, Vec3),
    u: f32,
) -> Option<Sprite> {
    let e = &swarm.emitter;
    let clip = view_proj.transform(Vec4::point(at));
    if clip.w <= 0.0 || clip.z < -clip.w || clip.z > clip.w {
        return None;
    }
    let (x, y, depth) = (clip.x / clip.w, clip.y / clip.w, clip.z / clip.w * 0.5 + 0.5);
    let center = [(x * 0.5 + 0.5) * w, (0.5 - y * 0.5) * h];
    let radius = (keys(&e.size, u) * 0.5 * projection.m[1][1] / clip.w * h * 0.5).min(MOST_PIXELS);
    let (mut across, mut along, mut middle) = ([radius, 0.0], [0.0, radius], center);
    if e.stretch > 0.0 {
        // From where it was `stretch` seconds ago to where it is, on screen.
        let back = view_proj.transform(Vec4::point(at - velocity * e.stretch));
        if back.w > 0.0 {
            let tail = [(back.x / back.w * 0.5 + 0.5) * w, (0.5 - back.y / back.w * 0.5) * h];
            let d = [center[0] - tail[0], center[1] - tail[1]];
            let length = (d[0] * d[0] + d[1] * d[1]).sqrt().min(MOST_PIXELS);
            if length > 1e-3 {
                let dir = [d[0] / length, d[1] / length];
                let half = radius + length * 0.5;
                along = [dir[0] * half, dir[1] * half];
                across = [-dir[1] * radius, dir[0] * radius];
                middle = [center[0] - d[0] * 0.5, center[1] - d[1] * 0.5];
            }
        }
    }
    let reach = [across[0].abs() + along[0].abs(), across[1].abs() + along[1].abs()];
    let outside = middle[0] + reach[0] <= 0.0
        || middle[0] - reach[0] >= w
        || middle[1] + reach[1] <= 0.0
        || middle[1] - reach[1] >= h;
    let opacity = keys(&e.opacity, u).clamp(0.0, 1.0);
    if outside || radius <= 0.0 || opacity <= 0.0 {
        return None;
    }
    let color = shine((scene, sky), camera, swarm, at, u, opacity);
    let soft = 1.0 / e.soft.max(1e-6);
    Some(Sprite { center: middle, depth, distance: lens.distance(depth), across, along, color, soft, pad: [0.0; 3] })
}

/// The premultiplied light of a particle at `at`, `u` of its life gone, with
/// `opacity`: its colour, lit as `particle-lit` says, fogged like a surface there.
fn shine(
    (scene, sky): (&Scene, &SkyLight),
    camera: &Camera,
    swarm: &Swarm,
    at: Vec3,
    u: f32,
    opacity: f32,
) -> [f32; 4] {
    let (e, env) = (&swarm.emitter, &scene.env);
    let color = e.color.lerp(e.color_end.unwrap_or(e.color), u.clamp(0.0, 1.0)) * e.brightness;
    // A matte dot facing every way: the sky's fill seen mostly from above, half the sun.
    let lit = env.ground_bounce.lerp(env.sky_ambient(), 0.75) * env.ambient + env.sun_color * 0.5;
    let color = color * (Vec3::ONE * (1.0 - e.lit) + lit * e.lit);
    let to_eye = camera.eye_of(at) - at;
    let dist = to_eye.length().max(1e-6);
    // The fog's height counts (`fog`); its light volume is the surfaces' and the sky's only.
    let fog = 1.0 - (-super::fog::optical_depth(env, at + to_eye, at, dist)).exp();
    let away = to_eye * (-1.0 / dist);
    let haze = match &sky.physical {
        Some(p) => p.haze_coarse(away),
        None => sky::haze4(env, sky, Vec3x4::splat(away)).lane(0),
    };
    let hides = opacity * (1.0 - e.blend.clamp(0.0, 1.0));
    // The air in front dims it, and where it covers what is behind, adds its own light (as a surface's).
    let light = match sky.physical.as_ref().and_then(|p| super::aerial::particle_air(p, away, dist)) {
        Some((through, air)) => (color * (through * opacity) + air * hides) * (1.0 - fog) + haze * (fog * hides),
        None => color * ((1.0 - fog) * opacity) + haze * (fog * hides),
    };
    [light.x, light.y, light.z, hides]
}
