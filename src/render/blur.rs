//! Motion blur (`shutter-angle` above 0 on a camera's film): what moves while
//! the shutter is open smears along its path, the way a real camera's does.
//! A tile-max reconstruction filter (McGuire et al. 2012; Guertin et al.
//! 2013 and 2014 for the soft depth weights), after depth of field and before
//! bloom and the tone map: temporal anti-aliasing has already steadied the
//! picture, the lens has already blurred it, and the glow then spreads the
//! smeared light. Both renderers run the same steps (`gpu12/blur.rs`,
//! `gpu12/blur.hlsl`; the passes on the processor: `blur_apply.rs`):
//!
//! 1. Velocity. Every pixel's motion over one frame, in pixels, is the
//!    camera's plus the object's. The camera's comes from its depth and the
//!    two cameras ([`Plan::reproject`]; the sky from the turn alone, as a
//!    point at infinity), jitter taken out, so a still camera has none. The
//!    object's is drawn on its own into a picture ([`object_motion`]): where
//!    a point of the surface was minus where it is, both seen by the camera
//!    the frame before, from the placements and posed vertices the frame
//!    before (`gbuffer::Motion`). So skinned and animated meshes smear along
//!    their own movement, and `blur-source` picks both, the camera's alone
//!    (a still world seen by a moving camera) or the objects' alone. The
//!    sum times half the shutter ([`Plan::scale`]) is the half length of the
//!    smear, at most [`Plan::radius`], kept with the pixel's linear depth.
//! 2. Tiles: the largest velocity of each 16x16 block (a horizontal then a
//!    vertical pass), then of the tiles around it, as far as the longest
//!    smear reaches ([`Plan::reach`]): one vector per tile says which way
//!    and how far anything near it can smear.
//! 3. Gather: `blur-samples` taps along that vector, a fixed jitter of the
//!    pixel ([`jitter`]) shifting them. A tap counts by how far its own smear
//!    reaches the pixel (a cone), whether it is in front of or behind the
//!    pixel (a soft depth comparison), and how far the pixel's own smear
//!    reaches it: a still object stays sharp in front of a smeared
//!    background and a smeared object spreads over what is behind it.
//!    A pixel whose tile has under half a pixel of smear is left exactly as
//!    it was. A frame with a still camera and nothing moved skips the passes.
//!
//! The velocity is the frame before's, so a frame that follows a gap, a new
//! scene or a camera cut (moved over [`CUT_DISTANCE`] or turned over 30
//! degrees) draws sharp. Every read is a whole texel and every stored number
//! a half, as in depth of field. See-through objects, particles and
//! cutouts' own movement are not smeared (they write no velocity). Not on
//! Direct3D 11 or Vulkan.

use super::taa::{inverse64, mul64, CUT_DISTANCE};
use crate::camera::{Camera, Projection};
use crate::math::{Mat4, Vec3, Vec4};

/// Whose movement is smeared (`blur-source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Source {
    /// The camera's and the objects'.
    #[default]
    Both,
    /// Only what the camera's movement does to a still world.
    Camera,
    /// Only what moves in the world.
    Objects,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Both, Source::Camera, Source::Objects];

    pub fn name(self) -> &'static str {
        ["both", "camera", "objects"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(name))
    }
}

/// A camera's motion blur. The default is off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blur {
    /// How long the shutter is open, as an angle of the frame's circle: 0 is off (no pass at all), 180 half a frame, 360 all of it.
    pub shutter: f32,
    /// Taps along the smear, odd from 3 to 33.
    pub samples: f32,
    /// The longest smear, as a share of the picture's height.
    pub max_length: f32,
    pub source: Source,
}

impl Default for Blur {
    fn default() -> Blur {
        Blur { shutter: 0.0, samples: 13.0, max_length: 0.06, source: Source::Both }
    }
}

/// Pixels per tile side.
pub const TILE: usize = 16;
/// The most tiles a smear reaches: a half length of at most `TILE * MAX_REACH` pixels.
pub const MAX_REACH: usize = 4;
/// A tile with less smear than this many pixels is left as it is.
pub const MIN_SMEAR: f32 = 0.5;
/// The own-smear floor of the weights, pixels.
const FLOOR: f32 = 0.25;
/// How much a pixel's own colour counts against the taps (`weight_of`).
const CENTRE: f32 = 40.0;

/// One view's blur for a frame: what both renderers' passes need.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Half the shutter's share of a frame: velocity to the smear's half length.
    pub scale: f32,
    /// The longest half length, pixels.
    pub radius: f32,
    /// Tiles the smear can reach.
    pub reach: usize,
    pub samples: usize,
    pub source: Source,
    /// Clip space now (no jitter) to the frame before's, for the scene and for the sky; `None`: the camera held still.
    pub reproject: Option<[Mat4; 2]>,
    /// The view and projection of the camera the frame before (this one's when it held still or was cut).
    pub was: Mat4,
    /// Something moved in the world since the frame before.
    pub objects: bool,
    pub near: f32,
    pub far: f32,
}

/// The view's matrix without its translation, for the sky (a point at infinity).
fn turn_only(camera: &Camera, aspect: f32) -> Mat4 {
    let p = camera.projection(aspect);
    let mut vp = p * camera.view();
    for (row, p_row) in vp.m.iter_mut().zip(&p.m) {
        row[3] = p_row[3];
    }
    vp
}

/// Whether the camera `then` to `now` is a cut: no smear is drawn across it.
pub fn is_cut(then: &Camera, now: &Camera) -> bool {
    (then.position - now.position).length() > CUT_DISTANCE || then.forward().dot(now.forward()) < 0.866
}

impl Plan {
    /// `camera`'s plan (without jitter) on a `size` picture, `before` the
    /// camera the frame before and `moved` whether anything in the world did;
    /// `None` when there is no blur to draw: it is off, the camera is
    /// orthographic, or nothing moved at all.
    pub fn of(camera: &Camera, before: Option<&Camera>, moved: bool, (w, h): (usize, usize)) -> Option<Plan> {
        let b = &camera.film.blur;
        if !(b.shutter > 0.0 && b.max_length > 0.0) || camera.projection == Projection::Orthographic {
            return None;
        }
        let aspect = w as f32 / h as f32;
        let then = before.filter(|t| !is_cut(t, camera) && t.projection == camera.projection);
        let now = camera.projection(aspect) * camera.view();
        let reproject = then.and_then(|t| {
            let was = t.projection(aspect) * t.view();
            (was != now).then(|| {
                let sky = mul64(&turn_only(t, aspect), &inverse64(&turn_only(camera, aspect)));
                [mul64(&was, &inverse64(&now)), sky]
            })
        });
        if reproject.is_none() && !moved {
            return None;
        }
        let radius = (b.max_length * h as f32 * 0.5).clamp(1.0, (TILE * MAX_REACH) as f32);
        Some(Plan {
            scale: b.shutter.clamp(0.0, 360.0) / 360.0 * 0.5,
            radius,
            reach: (radius / TILE as f32).ceil() as usize,
            samples: (b.samples as usize).clamp(3, 33) | 1,
            source: b.source,
            reproject,
            was: then.map_or(now, |t| t.projection(aspect) * t.view()),
            objects: moved,
            near: camera.near,
            far: camera.far,
        })
    }

    /// Distance along the view of a depth (0 near, 1 far; past 1: the far plane).
    pub fn distance(&self, depth: f32) -> f32 {
        let z = depth.min(1.0) * 2.0 - 1.0;
        2.0 * self.far * self.near / (self.far + self.near - z * (self.far - self.near))
    }
}

/// Where a pixel `(x, y)` of a `(w, h)` picture is at clip `c`, in pixels.
fn pixels_of(c: Vec4, (w, h): (usize, usize)) -> [f32; 2] {
    [(c.x / c.w + 1.0) * 0.5 * w as f32, (1.0 - c.y / c.w) * 0.5 * h as f32]
}

/// The motion of a surface point `world` that was at `then` the frame
/// before, seen by the camera of the frame before `was` (its view and
/// projection): the object's own part of the velocity, in pixels. Zero for a
/// point that didn't move.
pub fn object_motion(was: &Mat4, size: (usize, usize), world: Vec3, then: Vec3) -> [f32; 2] {
    let (a, b) = (was.transform(Vec4::point(then)), was.transform(Vec4::point(world)));
    if a.w <= 0.0 || b.w <= 0.0 {
        return [0.0; 2];
    }
    let (a, b) = (pixels_of(a, size), pixels_of(b, size));
    [a[0] - b[0], a[1] - b[1]]
}

/// Step 1 for pixel `(x, y)` with `depth` (0 near, 1 far, infinity the sky)
/// and the objects' motion `obj` there: the smear's half vector and the
/// linear depth.
pub fn velocity(
    plan: &Plan,
    (x, y): (usize, usize),
    size @ (w, h): (usize, usize),
    depth: f32,
    obj: [f32; 2],
) -> [f32; 3] {
    let sky = depth >= 1.0;
    let cam = match &plan.reproject {
        Some([scene, turn]) => {
            let ndc = [(x as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
            let z = if sky { 1.0 } else { depth * 2.0 - 1.0 };
            let c = if sky { turn } else { scene }.transform(Vec4::new(ndc[0], ndc[1], z, 1.0));
            if c.w > 0.0 {
                let p = pixels_of(c, size);
                [p[0] - (x as f32 + 0.5), p[1] - (y as f32 + 0.5)]
            } else {
                [0.0; 2]
            }
        }
        None => [0.0; 2],
    };
    let v = match plan.source {
        Source::Both => [cam[0] + obj[0], cam[1] + obj[1]],
        Source::Camera => cam,
        Source::Objects => obj,
    };
    let (vx, vy) = (v[0] * plan.scale, v[1] * plan.scale);
    let len = (vx * vx + vy * vy).sqrt();
    let k = if len > plan.radius { plan.radius / len } else { 1.0 };
    [vx * k, vy * k, plan.distance(depth)]
}

/// A number from 0 up to 1 (not reaching it) that is a fixed function of the pixel.
pub fn jitter(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn len(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

/// How much a tap `y` at `d` pixels from pixel `x` counts: `(vx, zx)` and
/// `(vy, zy)` their smear lengths and linear depths (step 3).
fn weight_of(d: f32, (lx, zx): (f32, f32), (ly, zy): (f32, f32)) -> f32 {
    let (lx, ly) = (lx.max(FLOOR), ly.max(FLOOR));
    let soft = 0.1 + 0.05 * zx.min(zy);
    let front = (1.0 - (zy - zx) / soft).clamp(0.0, 1.0);
    let back = (1.0 - (zx - zy) / soft).clamp(0.0, 1.0);
    let cone = |l: f32| (1.0 - d / l).clamp(0.0, 1.0);
    let cylinder = |l: f32| 1.0 - smooth(0.95 * l, 1.05 * l, d);
    (front * cone(ly) + back * cone(lx) + 2.0 * cylinder(ly) * cylinder(lx)) / ly
}

/// Step 3 for pixel `(x, y)` of a `(w, h)` picture: `light(x, y)` its light,
/// `vel(x, y)` the velocity step's texels (half vector, depth), `near` the
/// tile vector around it. Reads stay inside the picture.
pub fn gather(
    plan: &Plan,
    (x, y): (usize, usize),
    (w, h): (usize, usize),
    near: [f32; 2],
    light: impl Fn(usize, usize) -> [f32; 3],
    vel: impl Fn(usize, usize) -> [f32; 3],
) -> [f32; 3] {
    let c = light(x, y);
    if still(near) {
        return c;
    }
    let [vx, vy, zx] = vel(x, y);
    let own = len([vx, vy]);
    let near = blend(near, [vx, vy]);
    let s = plan.samples;
    let j = jitter(x as u32, y as u32);
    let mut total = s as f32 / (CENTRE * own.max(1.0));
    let mut sum = c.map(|v| v * total);
    for i in 0..s {
        if i == (s - 1) / 2 {
            continue;
        }
        let t = -1.0 + 2.0 * (i as f32 + j) / s as f32;
        let at = |p: usize, v: f32, n: usize| ((p as f32 + 0.5 + v * t).floor().max(0.0) as usize).min(n - 1);
        let (sx, sy) = (at(x, near[0], w), at(y, near[1], h));
        let [yx, yy, zy] = vel(sx, sy);
        let d = len([sx as f32 - x as f32, sy as f32 - y as f32]);
        let k = weight_of(d, (own, zx), (len([yx, yy]), zy));
        let l = light(sx, sy);
        (0..3).for_each(|n| sum[n] += l[n] * k);
        total += k;
    }
    sum.map(|v| v / total)
}

/// The tile `(x, y)` of a `(w, h)` picture takes its vector from: the pixel's own tile moved by a fixed
/// jitter of the pixel (up to half a tile each way), so where the tiles' vectors differ the edge between
/// them is dithered instead of a straight step.
pub fn near_tile((x, y): (usize, usize), (w, h): (usize, usize)) -> (usize, usize) {
    let (jx, jy) = (jitter(x as u32 ^ 0x5A5A, y as u32 + 0x1234), jitter(y as u32 ^ 0x3C3C, x as u32 + 0x4321));
    let at = |p: usize, j: f32, n: usize| {
        (((p as f32 + 0.5 + (j - 0.5) * TILE as f32).max(0.0) as usize) / TILE).min(n.div_ceil(TILE) - 1)
    };
    (at(x, jx, w), at(y, jy, h))
}

/// The vector the taps follow: the tile's, turned into the pixel's own where that is nearly as long
/// (and goes the same way), so a surface smears along its own movement and not its neighbours'.
pub fn blend(near: [f32; 2], own: [f32; 2]) -> [f32; 2] {
    let (ln, lo) = (len(near), len(own));
    if ln <= 0.0 || lo <= 0.0 {
        return near;
    }
    let cos = ((near[0] * own[0] + near[1] * own[1]) / (ln * lo)).max(0.0);
    let s = smooth(0.5, 0.9, lo / ln) * cos * cos;
    [near[0] + (own[0] - near[0]) * s, near[1] + (own[1] - near[1]) * s]
}

/// Whether a tile's vector is too short to smear anything.
pub fn still(near: [f32; 2]) -> bool {
    len(near) < MIN_SMEAR
}

/// Whether `a` is longer than `b` (the tile passes keep the first of equals).
pub fn longer(a: [f32; 2], b: [f32; 2]) -> bool {
    a[0] * a[0] + a[1] * a[1] > b[0] * b[0] + b[1] * b[1]
}
