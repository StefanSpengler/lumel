//! Temporal anti-aliasing (`anti-aliasing taa` on a camera's film): each
//! frame is drawn with the camera moved by a fixed sub-pixel step
//! ([`jitter`]), and blended into the picture kept from the frames before
//! (the history), so edges, thin things and specular sparkle settle into an
//! average of many samples per pixel. Both renderers run the same steps
//! (the card's `ps_taa_resolve` and `ps_taa_sharpen`, `gpu/taa.hlsl`):
//!
//! 1. Jitter: Halton (2, 3), eight points, by the history's frame number:
//!    a fixed sequence, so the same frames give the same pixels. The camera
//!    is moved by its lens shift ([`jittered`]); the sun's zones are planned
//!    from the camera without it.
//! 2. Resolve, on the light before bloom, exposure and the tone curve (the
//!    order of Karis 2014 and Unity HDRP: anti-aliasing first, so every
//!    effect after it sees a steady picture), in the reversible tone map
//!    `c / (1 + luma)` so one bright sample can't dominate (Karis 2013):
//!    - this frame's 3x3, weighted by a Gaussian fit to Blackman-Harris at
//!      each sample's distance from the pixel's centre once the jitter is
//!      taken out (Karis 2014; the nine weights worked out here);
//!    - where the pixel was the frame before, from its depth and the two
//!      cameras without jitter ([`Plan::reproject`]); the history read there
//!      with a 16-tap Catmull-Rom (Jimenez 2016: no blur build-up in motion);
//!      a still camera reads it in place, exactly;
//!    - the history clipped towards the middle of this frame's 3x3 in YCoCg
//!      (Playdead INSIDE 2016), the box the mean plus and minus one standard
//!      deviation inside the min and max (Salvi 2016): ghosts and
//!      disocclusions fall back to what is there now;
//!    - blended with weight `max(1 / (n + 1), 1 - taa-feedback)` for the
//!      new frame, `n` frames into the history: the first eight frames after
//!      a reset are their exact average, then an exponential average.
//! 3. Sharpen (`taa-sharpen`): the resolved picture minus its cross
//!    neighbours' average, back into the light. The history stays unsharpened.
//!
//! The history resets on the first frame, a new size, a new pre-exposure, and
//! a camera cut (moved more than [`CUT_DISTANCE`] or turned more than 30
//! degrees in one frame). Off the picture's edge the pixel starts again from
//! now. A `shot` of a temporal camera draws [`CYCLE`] frames at the same time
//! first ([`warm_frames`]), so it shows the converged picture.
//!
//! For other passes (denoising ambient occlusion, bounce light, fog):
//! [`jitter`] is the frame's offset, [`History::frames`] how many frames the
//! history holds, and the card's history texture is `GpuRenderer::taa_history`.

use super::half;
use super::parallel;
use super::target::row_chunks;
use crate::camera::Camera;
use crate::math::{Mat4, Vec3};

/// How a camera's picture is anti-aliased.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Method {
    /// FXAA on the 8-bit picture: one frame, no history.
    #[default]
    Fxaa,
    /// Temporal anti-aliasing (this module).
    Taa,
    None,
}

impl Method {
    pub const ALL: [Method; 3] = [Method::Fxaa, Method::Taa, Method::None];

    pub fn name(self) -> &'static str {
        ["fxaa", "taa", "none"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.name().eq_ignore_ascii_case(name))
    }
}

/// Jitter points before the sequence repeats.
pub const CYCLE: u64 = 8;
/// A camera moving farther than this many metres in one frame is a cut.
pub const CUT_DISTANCE: f32 = 2.0;
/// The cosine of the turn in one frame that is a cut (30 degrees).
const CUT_COS: f32 = 0.866;
/// The clipping box's half-width in standard deviations (Salvi 2016).
const GAMMA: f32 = 1.0;

/// The `index`th point (1-based) of the van der Corput sequence in `base`.
fn halton(mut index: u64, base: u64) -> f32 {
    let (mut f, mut r) = (1.0f64, 0.0f64);
    while index > 0 {
        f /= base as f64;
        r += f * (index % base) as f64;
        index /= base;
    }
    r as f32
}

/// Frame `n`'s sub-pixel offset, -0.5 to 0.5 pixels across and down.
pub fn jitter(n: u64) -> [f32; 2] {
    let i = n % CYCLE + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

/// `camera` moved so its picture lands `jitter` pixels right and down on a
/// `width` x `height` picture, through its lens shift (`Camera::shift`).
pub fn jittered(camera: &Camera, jitter: [f32; 2], (width, height): (usize, usize)) -> Camera {
    let shift = [camera.shift[0] - jitter[0] / width as f32, camera.shift[1] + jitter[1] / height as f32];
    Camera { shift, ..*camera }
}

/// Frames a `shot` draws before its own when one of `cameras` is temporal.
pub fn warm_frames<'a>(cameras: impl IntoIterator<Item = &'a Camera>) -> usize {
    let temporal = cameras.into_iter().any(|c| c.film.antialiasing == Method::Taa);
    if temporal {
        CYCLE as usize - 1
    } else {
        0
    }
}

/// What one frame's resolve needs, worked out on the CPU for both renderers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub jitter: [f32; 2],
    /// This frame's 3x3 weights, row by row from the top left, summing to 1.
    pub weights: [f32; 9],
    /// The new frame's share; 1 ignores the history.
    pub alpha: f32,
    /// Clip space now (no jitter) to clip space the frame before; `None`:
    /// the camera held still, so every pixel reads its own place.
    pub reproject: Option<Mat4>,
    pub sharpen: f32,
}

/// The camera of the frame before, as the history saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    view_proj: Mat4,
    position: Vec3,
    forward: Vec3,
    pre_stops: i32,
}

/// One camera's history: the resolved picture of the frames before
/// (reversibly tone mapped, halves) and what it needs to go on.
#[derive(Default)]
pub struct History {
    light: Vec<u64>,
    next: Vec<u64>,
    size: (usize, usize),
    /// Frames blended into the history since it was last reset.
    frames: u64,
    seen: Option<Seen>,
    /// Advanced since the frame began ([`History::begin_frame`]).
    advanced: bool,
}

impl History {
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// At the start of each frame: a history not advanced in the frame
    /// before (anti-aliasing was off, or the pane wasn't drawn) holds an old
    /// picture, as does every one after `another_scene`; they start again.
    pub fn begin_frame(&mut self, another_scene: bool) {
        if !self.advanced || another_scene {
            self.frames = 0;
        }
        self.advanced = false;
    }

    /// Plans this frame for `camera` (without jitter) on a `size` picture:
    /// resets on a cut, a new size or a new pre-exposure.
    pub fn plan(&mut self, camera: &Camera, size: (usize, usize)) -> Plan {
        let aspect = size.0 as f32 / size.1 as f32;
        let now = Seen {
            view_proj: camera.projection(aspect) * camera.view(),
            position: camera.position,
            forward: camera.forward(),
            pre_stops: camera.film.pre_stops(),
        };
        let cut = match self.seen {
            None => true,
            Some(s) => {
                (s.position - now.position).length() > CUT_DISTANCE
                    || s.forward.dot(now.forward) < CUT_COS
                    || s.pre_stops != now.pre_stops
            }
        };
        if cut || self.size != size {
            self.frames = 0;
            self.size = size;
        }
        let reproject = match self.seen {
            Some(s) if self.frames > 0 && s.view_proj != now.view_proj => {
                Some(mul64(&s.view_proj, &inverse64(&now.view_proj)))
            }
            _ => None,
        };
        self.seen = Some(now);
        let jitter = jitter(self.frames);
        let n = self.frames as f32;
        let feedback = camera.film.taa_feedback.clamp(0.0, 0.98);
        let alpha = if self.frames == 0 { 1.0 } else { (1.0 / (n + 1.0)).max(1.0 - feedback) };
        Plan { jitter, weights: weights(jitter), alpha, reproject, sharpen: camera.film.taa_sharpen }
    }

    /// Counts a resolved frame into the history (the card's resolve; the CPU's [`resolve`] does it itself).
    pub fn advance(&mut self) {
        self.frames += 1;
        self.advanced = true;
    }

    /// Forgets the frames before (the card made its history textures again).
    pub fn reset(&mut self) {
        self.frames = 0;
    }
}

/// Tells the processor renderer of another scene as the card's meshes do
/// (`gpu/meshes.rs`): a mesh's shape changed or meshes went. Posed vertices
/// and meshes added after the others don't count.
#[derive(Default)]
pub struct Shapes {
    id: u64,
    shapes: Vec<u64>,
}

impl Shapes {
    pub fn another_scene(&mut self, scene: &crate::scene::Scene) -> bool {
        if scene.meshes_id() == self.id {
            return false;
        }
        let now = scene.revisions();
        let another = now.len() < self.shapes.len() || self.shapes.iter().zip(now).any(|(&a, b)| a != b[0]);
        self.id = scene.meshes_id();
        self.shapes.clear();
        self.shapes.extend(now.iter().map(|r| r[0]));
        another
    }
}

/// The 3x3 weights for `jitter`: a Gaussian fit to Blackman-Harris
/// (Karis 2014, `exp(-2.29 d^2)`) at each sample's distance from the
/// pixel's centre, the samples moved by the jitter.
pub fn weights(jitter: [f32; 2]) -> [f32; 9] {
    let w: [f64; 9] = std::array::from_fn(|k| {
        let (dx, dy) = ((k % 3) as f64 - 1.0 - jitter[0] as f64, (k / 3) as f64 - 1.0 - jitter[1] as f64);
        (-2.29 * (dx * dx + dy * dy)).exp()
    });
    let sum: f64 = w.iter().sum();
    w.map(|v| (v / sum) as f32)
}

pub(super) fn mul64(a: &Mat4, b: &[[f64; 4]; 4]) -> Mat4 {
    let mut m = Mat4 { m: [[0.0; 4]; 4] };
    for (i, row) in m.m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a.m[i][k] as f64 * b[k][j]).sum::<f64>() as f32;
        }
    }
    m
}

/// `m`'s inverse in doubles (Gauss-Jordan with partial pivoting).
pub(super) fn inverse64(m: &Mat4) -> [[f64; 4]; 4] {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|j| match j {
            0..4 => m.m[i][j] as f64,
            _ => (j - 4 == i) as u8 as f64,
        })
    });
    for c in 0..4 {
        let p = (c..4).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs())).expect("rows left");
        a.swap(c, p);
        let d = a[c][c];
        if d == 0.0 {
            continue;
        }
        a[c].iter_mut().for_each(|v| *v /= d);
        for r in (0..4).filter(|&r| r != c) {
            let f = a[r][c];
            let pivot = a[c];
            a[r].iter_mut().zip(pivot).for_each(|(v, p)| *v -= f * p);
        }
    }
    std::array::from_fn(|i| std::array::from_fn(|j| a[i][j + 4]))
}

pub fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}

/// The reversible tone map and its inverse (Karis 2013).
pub fn squash(c: [f32; 3]) -> [f32; 3] {
    let k = 1.0 / (1.0 + luma(c));
    c.map(|v| v * k)
}

pub fn unsquash(c: [f32; 3]) -> [f32; 3] {
    let k = 1.0 / (1.0 - luma(c)).max(1.0 / 65504.0);
    c.map(|v| v * k)
}

fn ycocg(c: [f32; 3]) -> [f32; 3] {
    let co = c[0] - c[2];
    let t = c[2] + co * 0.5;
    let cg = c[1] - t;
    [t + cg * 0.5, co, cg]
}

fn rgb(c: [f32; 3]) -> [f32; 3] {
    let t = c[0] - c[2] * 0.5;
    let g = c[2] + t;
    let b = t - c[1] * 0.5;
    [b + c[1], g, b]
}

/// `h` moved towards the middle of the box `lo..hi` until it is inside (INSIDE's clip_aabb).
fn clip(h: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> [f32; 3] {
    let mid: [f32; 3] = std::array::from_fn(|i| (hi[i] + lo[i]) * 0.5);
    let ext: [f32; 3] = std::array::from_fn(|i| (hi[i] - lo[i]) * 0.5 + 1e-6);
    let v: [f32; 3] = std::array::from_fn(|i| h[i] - mid[i]);
    let most = (0..3).map(|i| (v[i] / ext[i]).abs()).fold(0.0f32, f32::max);
    if most > 1.0 {
        std::array::from_fn(|i| mid[i] + v[i] / most)
    } else {
        h
    }
}

/// Catmull-Rom's four weights at `t` (0 to 1 past the second tap).
pub fn catmull_rom(t: f32) -> [f32; 4] {
    [
        t * (-0.5 + t * (1.0 - 0.5 * t)),
        1.0 + t * t * (-2.5 + 1.5 * t),
        t * (0.5 + t * (2.0 - 1.5 * t)),
        t * t * (-0.5 + 0.5 * t),
    ]
}

/// One pixel's resolve (step 2 of the module notes): `now(x, y)` this
/// frame's squashed light, `before(x, y)` the history's, both clamped to
/// the picture; `depth` the nearest depth of the 3x3 (0 near, 1 far).
pub fn resolve_pixel(
    plan: &Plan,
    (x, y): (usize, usize),
    (w, h): (usize, usize),
    now: impl Fn(isize, isize) -> [f32; 3],
    before: impl Fn(isize, isize) -> [f32; 3],
    depth: f32,
) -> [f32; 3] {
    let (xi, yi) = (x as isize, y as isize);
    let (mut sum, mut m1, mut m2) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for k in 0..9 {
        let c = now(xi + (k % 3) as isize - 1, yi + (k / 3) as isize - 1);
        let q = ycocg(c);
        for i in 0..3 {
            sum[i] += c[i] * plan.weights[k];
            m1[i] += q[i];
            m2[i] += q[i] * q[i];
            lo[i] = lo[i].min(q[i]);
            hi[i] = hi[i].max(q[i]);
        }
    }
    if plan.alpha >= 1.0 {
        return sum;
    }
    // Where this pixel was the frame before, in pixels.
    let at = match &plan.reproject {
        None => Some([x as f32 + 0.5, y as f32 + 0.5]),
        Some(m) => {
            let ndc = [(x as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
            let c = m.transform(crate::math::Vec4::new(ndc[0], ndc[1], depth.min(1.0) * 2.0 - 1.0, 1.0));
            let p = [(c.x / c.w + 1.0) * 0.5 * w as f32, (1.0 - c.y / c.w) * 0.5 * h as f32];
            let inside = c.w > 0.0 && p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= w as f32 && p[1] <= h as f32;
            inside.then_some(p)
        }
    };
    let Some(at) = at else { return sum };
    let history = if plan.reproject.is_none() {
        before(xi, yi)
    } else {
        let f = [at[0] - 0.5, at[1] - 0.5];
        let base = [f[0].floor(), f[1].floor()];
        let (wx, wy) = (catmull_rom(f[0] - base[0]), catmull_rom(f[1] - base[1]));
        let mut c = [0.0f32; 3];
        for (j, wyj) in wy.iter().enumerate() {
            let mut row = [0.0f32; 3];
            for (i, wxi) in wx.iter().enumerate() {
                let t = before(base[0] as isize + i as isize - 1, base[1] as isize + j as isize - 1);
                (0..3).for_each(|k| row[k] += t[k] * wxi);
            }
            (0..3).for_each(|k| c[k] += row[k] * wyj);
        }
        c.map(|v| v.max(0.0))
    };
    let box_lo: [f32; 3] = std::array::from_fn(|i| {
        let mean = m1[i] / 9.0;
        let sd = (m2[i] / 9.0 - mean * mean).max(0.0).sqrt();
        (mean - GAMMA * sd).max(lo[i])
    });
    let box_hi: [f32; 3] = std::array::from_fn(|i| {
        let mean = m1[i] / 9.0;
        let sd = (m2[i] / 9.0 - mean * mean).max(0.0).sqrt();
        (mean + GAMMA * sd).min(hi[i])
    });
    let kept = rgb(clip(ycocg(history), box_lo, box_hi));
    std::array::from_fn(|i| kept[i] + (sum[i] - kept[i]) * plan.alpha)
}

/// Light `l` (halves) at `(x, y)` clamped into a `w` x `h` picture.
fn at(l: &[u64], (w, h): (usize, usize), x: isize, y: isize) -> u64 {
    l[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize]
}

fn pack(c: [f32; 3]) -> u64 {
    half::to_half(c[0]) as u64 | (half::to_half(c[1]) as u64) << 16 | (half::to_half(c[2]) as u64) << 32
}

/// Steps 2 and 3 on a `size` picture's `light` (halves, pre-exposed) with
/// its `depth` (0 near, 1 far, infinity the sky): the history takes the
/// resolved frame and the light the sharpened one.
pub fn resolve(light: &mut [u64], depth: &[f32], history: &mut History, plan: &Plan, threads: usize) {
    let size @ (w, h) = history.size;
    assert!(light.len() == w * h && depth.len() == light.len(), "the history is the light's size");
    if history.light.len() != light.len() {
        history.light = vec![0; light.len()];
        history.next = vec![0; light.len()];
    }
    let rows = parallel::rows_per_band(h, threads);
    {
        let (src, old) = (&*light, &history.light);
        let squashed = |x: isize, y: isize| squash(half::unpack(at(src, size, x, y)));
        let kept = |x: isize, y: isize| half::unpack(at(old, size, x, y));
        let near = |x: usize, y: usize| {
            let mut d = f32::INFINITY;
            for k in 0..9 {
                let (sx, sy) = (x as isize + (k % 3) - 1, y as isize + (k / 3) - 1);
                d = d.min(depth[sy.clamp(0, h as isize - 1) as usize * w + sx.clamp(0, w as isize - 1) as usize]);
            }
            d
        };
        parallel::run_each(row_chunks(&mut history.next, w, rows).collect(), threads, |(y0, chunk)| {
            for (i, out) in chunk.iter_mut().enumerate() {
                let (x, y) = (i % w, y0 + i / w);
                *out = pack(resolve_pixel(plan, (x, y), size, squashed, kept, near(x, y)));
            }
        });
    }
    std::mem::swap(&mut history.light, &mut history.next);
    history.advance();
    let resolved = &history.light;
    let s = plan.sharpen;
    parallel::run_each(row_chunks(light, w, rows).collect(), threads, |(y0, chunk)| {
        for (i, out) in chunk.iter_mut().enumerate() {
            let (x, y) = ((i % w) as isize, (y0 + i / w) as isize);
            *out = pack(unsquash(sharpen_pixel(|dx, dy| half::unpack(at(resolved, size, x + dx, y + dy)), s)));
        }
    });
}

/// Step 3 for one pixel of the resolved picture (`c(dx, dy)` its
/// neighbours), kept within the five pixels' range so it never rings.
pub fn sharpen_pixel(c: impl Fn(isize, isize) -> [f32; 3], s: f32) -> [f32; 3] {
    let m = c(0, 0);
    if s <= 0.0 {
        return m;
    }
    let (n, so, e, we) = (c(0, -1), c(0, 1), c(1, 0), c(-1, 0));
    std::array::from_fn(|i| {
        let lo = m[i].min(n[i]).min(so[i]).min(e[i]).min(we[i]);
        let hi = m[i].max(n[i]).max(so[i]).max(e[i]).max(we[i]);
        (m[i] + (m[i] - (n[i] + so[i] + e[i] + we[i]) * 0.25) * s).clamp(lo, hi)
    })
}
