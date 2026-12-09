//! Depth of field (`depth-of-field on` on a camera's film): a thin lens of
//! the camera's focal length (from its field of view and the sensor side
//! that field spans: `sensor` and `focal-length` on the camera), `f-stop`
//! and focus distance (`focus-distance`, or `autofocus` at a point of the
//! picture: the depth there, read in the same pass, so the focus never lags)
//! blurs what is off the focus plane. A scatter-as-gather at half
//! resolution, after temporal anti-aliasing and before bloom and the tone
//! map (anti-aliased, steady light in; Jimenez 2014, Abadie 2018):
//!
//! 1. Setup, a half-resolution pixel per 2x2: the circle of confusion of
//!    each (signed radius in pixels, near negative:
//!    `af (z - P) / (z (P - F)) * scale`, [`Plan::coc`]); the one of largest
//!    size is kept, so a near edge spreads out, and the colours averaged with
//!    weights falling with their CoC's distance from it, so an in-focus
//!    edge's colour doesn't leak into the blur behind it (CoD AW's bilateral
//!    downsample).
//! 2. Tiles: the largest CoC of each 8x8 half-resolution block; a pixel's
//!    gather reaches as far as the largest of its 3x3 tiles (tile max with
//!    dilation), so near blur reaches past an object's edge.
//! 3. Gather: rings of samples (`dof-rings`, 1 + 8 + 16 + ... taps) shaped
//!    to the aperture (`aperture-blades`, `blade-rotation`; 0 blades:
//!    round) out to that reach. A sample adds to the pixel if its own circle
//!    covers it (scatter as gather). Near samples (in front of the focus)
//!    build a layer of their own with coverage (`alpha`, each sample's share
//!    of its circle's area): blurred foreground over a sharp background.
//!    The rest are weighted by `1 / CoC^2`; a sample behind the pixel counts
//!    with at most the pixel's own CoC, so a blurred background never
//!    spreads over a sharp foreground: no halos around in-focus edges.
//! 4. Combine at full resolution: the sharp light, the rest layer by the
//!    pixel's own CoC, the near layer over both by its coverage; read from
//!    half resolution bilinearly by hand. On the card this is a blend into
//!    the light (`dst * a + src`), so the light isn't copied.
//!
//! Every read is a whole-texel load and every stored number a half (the
//! card's RGBA16F, rounded toward zero), so the card (`gpu12/dof.rs`,
//! `gpu/dof.hlsl`) and this agree. Orthographic cameras have no depth of
//! field. Not on Direct3D 11.

use super::half::{to_f32, to_half};
use super::parallel;
use super::target::row_chunks;
use crate::camera::{Camera, Projection};

/// A camera's depth of field. The default is off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dof {
    pub on: bool,
    pub f_stop: f32,
    /// Metres from the camera along its view.
    pub focus_distance: f32,
    pub autofocus: bool,
    /// Where autofocus reads the depth, 0 to 1 across and down the picture.
    pub autofocus_point: [f32; 2],
    /// 0: a round aperture; 3 or more: that many straight blades.
    pub blades: f32,
    /// Degrees.
    pub blade_rotation: f32,
    /// The largest blur radius, as a share of the picture's height.
    pub max_blur: f32,
    /// Rings of samples in the gather.
    pub rings: f32,
    /// Millimetres of the sensor side the field of view spans (the camera's `sensor`).
    pub sensor: f32,
}

impl Default for Dof {
    fn default() -> Dof {
        Dof {
            on: false,
            f_stop: 2.8,
            focus_distance: 10.0,
            autofocus: false,
            autofocus_point: [0.5, 0.5],
            blades: 0.0,
            blade_rotation: 0.0,
            max_blur: 0.015,
            rings: 3.0,
            sensor: 24.0,
        }
    }
}

/// Half-resolution pixels per tile side.
pub const TILE: usize = 8;
/// The most rings, and so samples (1 + 8 + ... + 40).
pub const MAX_RINGS: usize = 5;
pub const MAX_SAMPLES: usize = 1 + 4 * MAX_RINGS * (MAX_RINGS + 1);

/// One view's lens for a frame: what both renderers' passes need.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Aperture diameter times focal length (m^2), the focal length (m).
    pub af: f32,
    pub focal: f32,
    /// Sensor metres to picture pixels, halved (a radius).
    pub scale: f32,
    pub focus: f32,
    /// The pixel autofocus reads, if on.
    pub autofocus: Option<[usize; 2]>,
    /// The largest radius, full-resolution pixels.
    pub max: f32,
    pub near: f32,
    pub far: f32,
    /// Each sample: its place on the unit aperture (x, y down) and its ring's share of the reach.
    pub samples: Vec<[f32; 3]>,
}

impl Plan {
    /// `camera`'s plan on a `size` picture; `None` when it has no depth of field.
    pub fn of(camera: &Camera, (w, h): (usize, usize)) -> Option<Plan> {
        let d = &camera.film.dof;
        if !d.on || camera.projection == Projection::Orthographic || d.f_stop <= 0.0 || d.sensor <= 0.0 {
            return None;
        }
        let (tx, ty) = camera.half_tangents(w as f32 / h as f32);
        let (tan, span) = if camera.fit_width { (tx, w) } else { (ty, h) };
        let sensor = d.sensor as f64 / 1000.0;
        let focal = sensor / (2.0 * tan as f64);
        let point = d.autofocus_point.map(|v| v.clamp(0.0, 1.0));
        let autofocus = d
            .autofocus
            .then(|| [((point[0] * w as f32) as usize).min(w - 1), ((point[1] * h as f32) as usize).min(h - 1)]);
        Some(Plan {
            af: (focal * focal / d.f_stop as f64) as f32,
            focal: focal as f32,
            scale: (span as f64 / sensor * 0.5) as f32,
            focus: d.focus_distance,
            autofocus,
            max: (d.max_blur.max(0.0) * h as f32).min(64.0),
            near: camera.near,
            far: camera.far,
            samples: samples(d.rings as usize, d.blades as u32, d.blade_rotation.to_radians()),
        })
    }

    /// Distance along the view of a depth (0 near, 1 far; past 1: the far plane).
    pub fn distance(&self, depth: f32) -> f32 {
        let z = depth.min(1.0) * 2.0 - 1.0;
        2.0 * self.far * self.near / (self.far + self.near - z * (self.far - self.near))
    }

    /// The signed circle of confusion radius in pixels at distance `z` with
    /// focus at `focus` metres: below 0 in front of it.
    pub fn coc(&self, z: f32, focus: f32) -> f32 {
        let p = focus.max(self.focal * 1.001);
        let c = self.af * (z - p) / (z * (p - self.focal)) * self.scale;
        c.clamp(-self.max, self.max)
    }
}

/// The gather's samples for `rings` rings: the middle, then ring `r` of
/// `8r` samples at `r / rings` of the reach, shaped to `blades` straight
/// blades turned `rotation` radians (round below 3).
pub fn samples(rings: usize, blades: u32, rotation: f32) -> Vec<[f32; 3]> {
    let rings = rings.clamp(1, MAX_RINGS);
    let mut out = vec![[0.0; 3]];
    for r in 1..=rings {
        let n = 8 * r;
        for k in 0..n {
            let theta = std::f32::consts::TAU * (k as f32 + 0.5 * (r % 2) as f32) / n as f32;
            let shape = if blades >= 3 {
                let side = std::f32::consts::TAU / blades as f32;
                let a = (theta - rotation).rem_euclid(side) - side * 0.5;
                (side * 0.5).cos() / a.cos()
            } else {
                1.0
            };
            let t = r as f32 / rings as f32;
            out.push([theta.cos() * t * shape, theta.sin() * t * shape, t]);
        }
    }
    out
}

fn pack(c: [f32; 4]) -> u64 {
    c.iter().enumerate().fold(0, |p, (i, v)| p | (to_half(*v) as u64) << (16 * i))
}

fn unpack(p: u64) -> [f32; 4] {
    std::array::from_fn(|i| to_f32((p >> (16 * i)) as u16))
}

/// Half-resolution size of a `w` x `h` picture, and its tiles.
pub fn half_size((w, h): (usize, usize)) -> (usize, usize) {
    (w.div_ceil(2), h.div_ceil(2))
}

pub fn tile_size(size: (usize, usize)) -> (usize, usize) {
    let (hw, hh) = half_size(size);
    (hw.div_ceil(TILE), hh.div_ceil(TILE))
}

/// The passes' buffers, kept between frames.
#[derive(Default)]
pub struct Buffers {
    half: Vec<u64>,
    tiles: Vec<u16>,
    rest: Vec<u64>,
    near: Vec<u64>,
}

fn load<T: Copy>(b: &[T], (w, h): (usize, usize), x: isize, y: isize) -> T {
    b[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize]
}

/// Step 1 for half pixel `(i, j)`: `light(x, y)` and `coc(x, y)` at full resolution, clamped.
pub fn setup_pixel(
    i: usize,
    j: usize,
    light: impl Fn(isize, isize) -> [f32; 3],
    coc: impl Fn(isize, isize) -> f32,
) -> [f32; 4] {
    let at = |k: isize| (2 * i as isize + k % 2, 2 * j as isize + k / 2);
    let cocs: [f32; 4] = std::array::from_fn(|k| {
        let (x, y) = at(k as isize);
        coc(x, y)
    });
    let mut keep = cocs[0];
    for &c in &cocs[1..] {
        if c.abs() > keep.abs() {
            keep = c;
        }
    }
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for (k, &c) in cocs.iter().enumerate() {
        let w = (1.0 - (c - keep).abs() * 0.5).clamp(0.0, 1.0);
        let (x, y) = at(k as isize);
        let l = light(x, y);
        (0..3).for_each(|i| sum[i] += l[i] * w);
        weight += w;
    }
    [sum[0] / weight, sum[1] / weight, sum[2] / weight, keep * 0.5]
}

/// Step 3 for one half pixel: `half(dx, dy)` the setup's texels around it
/// (colour, CoC in half pixels), `reach` its 3x3 tiles' largest CoC.
/// Returns the rest layer's colour and the near layer (premultiplied, coverage).
pub fn gather_pixel(samples: &[[f32; 3]], reach: f32, half: impl Fn(isize, isize) -> [f32; 4]) -> ([f32; 3], [f32; 4]) {
    let centre = half(0, 0);
    if reach < 0.5 {
        return ([centre[0], centre[1], centre[2]], [0.0; 4]);
    }
    let cc = centre[3];
    let (mut rest, mut rest_w) = ([0.0f32; 3], 0.0f32);
    let (mut near, mut near_w, mut cover) = ([0.0f32; 3], 0.0f32, 0.0f32);
    let area = reach * reach / samples.len() as f32;
    for s in samples {
        let s_at = half((s[0] * reach + 0.5).floor() as isize, (s[1] * reach + 0.5).floor() as isize);
        let (c, dist) = (s_at[3], s[2] * reach);
        if c < -0.5 {
            let cov = (-c - dist + 1.0).clamp(0.0, 1.0);
            let w = cov / (c * c).max(1.0);
            (0..3).for_each(|i| near[i] += s_at[i] * w);
            near_w += w;
            cover += w * area;
        } else {
            let e = if c > cc { c.min(cc.max(0.0)) } else { c.abs() };
            let cov = (e - dist + 1.0).clamp(0.0, 1.0);
            let w = cov / (e * e).max(1.0);
            (0..3).for_each(|i| rest[i] += s_at[i] * w);
            rest_w += w;
        }
    }
    let rest = if rest_w > 0.0 { rest.map(|v| v / rest_w) } else { [centre[0], centre[1], centre[2]] };
    let alpha = cover.min(1.0);
    let near = if near_w > 0.0 { near.map(|v| v / near_w * alpha) } else { [0.0; 3] };
    (rest, [near[0], near[1], near[2], alpha])
}

/// Step 4: the blend's source colour and the light's share, from the
/// pixel's own CoC (full pixels) and the two layers there.
pub fn combine(coc: f32, rest: [f32; 4], near: [f32; 4]) -> ([f32; 3], f32) {
    let t = ((coc.abs() - 0.5) * 0.5).clamp(0.0, 1.0);
    let keep = 1.0 - near[3];
    (std::array::from_fn(|i| rest[i] * t * keep + near[i]), (1.0 - t) * keep)
}

/// A half-resolution layer read at full-resolution pixel `(x, y)`, bilinearly by hand.
pub fn upsample(layer: impl Fn(isize, isize) -> [f32; 4], x: usize, y: usize) -> [f32; 4] {
    let (fx, fy) = ((x as f32 + 0.5) * 0.5 - 0.5, (y as f32 + 0.5) * 0.5 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let (x0, y0) = (x0 as isize, y0 as isize);
    let (a, b, c, d) = (layer(x0, y0), layer(x0 + 1, y0), layer(x0, y0 + 1), layer(x0 + 1, y0 + 1));
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * tx;
        let bottom = c[i] + (d[i] - c[i]) * tx;
        top + (bottom - top) * ty
    })
}

/// Autofocus reads the pixels this far around its point (a 5x5 square).
pub const AUTOFOCUS_REACH: isize = 2;

/// The focus distance for a `size` picture's `depth`: `focus-distance`, or
/// with autofocus the nearest depth of the square around its point. Nearest,
/// as a camera's closest-subject autofocus: temporal anti-aliasing moves the
/// depth up to half a pixel each frame, and an edge within 1.5 pixels of the
/// point stays inside the square, so the focus doesn't jump between what is
/// in front and what is behind (a median would flip just where the edge
/// crosses the point). A gap narrower than the square focuses on its rim.
pub fn focus(plan: &Plan, depth: &[f32], size: (usize, usize)) -> f32 {
    let Some([x, y]) = plan.autofocus else { return plan.focus };
    let r = AUTOFOCUS_REACH;
    let nearest = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| load(depth, size, x as isize + dx, y as isize + dy))
        .fold(f32::INFINITY, f32::min);
    plan.distance(nearest)
}

/// Steps 1 to 4 on a `size` picture's `light` (halves, pre-exposed) with its `depth`.
pub fn apply(
    light: &mut [u64],
    depth: &[f32],
    size @ (w, h): (usize, usize),
    plan: &Plan,
    buf: &mut Buffers,
    threads: usize,
) {
    let (hsize @ (hw, hh), tsize @ (tw, th)) = (half_size(size), tile_size(size));
    buf.half.resize(hw * hh, 0);
    buf.rest.resize(hw * hh, 0);
    buf.near.resize(hw * hh, 0);
    buf.tiles.resize(tw * th, 0);
    let focus = focus(plan, depth, size);
    let coc = |x: isize, y: isize| plan.coc(plan.distance(load(depth, size, x, y)), focus);
    let src = &*light;
    let lit = |x: isize, y: isize| super::half::unpack(load(src, size, x, y));
    let rows = parallel::rows_per_band(hh, threads);
    parallel::run_each(row_chunks(&mut buf.half, hw, rows).collect(), threads, |(j0, chunk)| {
        for (k, out) in chunk.iter_mut().enumerate() {
            *out = pack(setup_pixel(k % hw, j0 + k / hw, lit, coc));
        }
    });
    let half = &buf.half;
    for (k, t) in buf.tiles.iter_mut().enumerate() {
        let (ti, tj) = (k % tw, k / tw);
        let mut most = 0.0f32;
        for j in tj * TILE..((tj + 1) * TILE).min(hh) {
            for i in ti * TILE..((ti + 1) * TILE).min(hw) {
                most = most.max(unpack(half[j * hw + i])[3].abs());
            }
        }
        *t = to_half(most);
    }
    let tiles = &buf.tiles;
    let reach = |i: usize, j: usize| {
        let (ti, tj) = ((i / TILE) as isize, (j / TILE) as isize);
        (0..9).map(|k| to_f32(load(tiles, tsize, ti + k % 3 - 1, tj + k / 3 - 1))).fold(0.0, f32::max)
    };
    let (rest, near) = (&mut buf.rest, &mut buf.near);
    let both: Vec<_> = row_chunks(rest, hw, rows).zip(row_chunks(near, hw, rows)).collect();
    parallel::run_each(both, threads, |((j0, rest), (_, near))| {
        for (k, (r, n)) in rest.iter_mut().zip(near.iter_mut()).enumerate() {
            let (i, j) = (k % hw, j0 + k / hw);
            let at = |dx: isize, dy: isize| unpack(load(half, hsize, i as isize + dx, j as isize + dy));
            let (rc, nc) = gather_pixel(&plan.samples, reach(i, j), at);
            (*r, *n) = (pack([rc[0], rc[1], rc[2], 0.0]), pack(nc));
        }
    });
    let (rest, near) = (&buf.rest, &buf.near);
    let full_rows = parallel::rows_per_band(h, threads);
    parallel::run_each(row_chunks(light, w, full_rows).collect(), threads, |(y0, chunk)| {
        for (k, out) in chunk.iter_mut().enumerate() {
            let (x, y) = (k % w, y0 + k / w);
            let r = upsample(|i, j| unpack(load(rest, hsize, i, j)), x, y);
            let n = upsample(|i, j| unpack(load(near, hsize, i, j)), x, y);
            let (add, keep) = combine(coc(x as isize, y as isize), r, n);
            let s = super::half::unpack(*out);
            *out = pack([s[0] * keep + add[0], s[1] * keep + add[1], s[2] * keep + add[2], 0.0]);
        }
    });
}
