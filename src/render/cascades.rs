//! Sun shadow zones (cascaded shadow maps): the camera's view out to
//! `Environment::shadow_distance` is cut into 1 to 4 slices by depth, near
//! ones short and detailed, far ones long and coarse, each with a shadow map
//! of its own. [`Zones::plan`] works out every zone's matrix and numbers on
//! the CPU once per camera; both renderers use them as they are (the card
//! through `gpu::sun_shadows`).
//!
//! Stable by design, so shadow edges never crawl when the camera moves or turns:
//! - Fixed splits: slice ends depend only on the lens and the properties
//!   (`shadow-split` blends even and logarithmic), never on what is in view.
//! - Each zone covers the bounding sphere of its slice, whose size depends
//!   only on the lens, so a turn changes nothing about a zone's scale.
//! - The sphere's centre is snapped to whole 3x3 blocks of texels of the
//!   sun's fixed grid: moving the camera shifts a map by whole texels, never
//!   by a fraction, and lighter shadows' 3x3 pattern stays on the world.
//! - Casters are drawn on that grid with a depth range that stays put
//!   (`sun_grid`), so a map moved by whole texels holds the same bits.
//!
//! Lookups (`sun_shadows`, `shadow_lit` in `shaders.hlsl`): a point's
//! depth along the camera's view picks its zone ([`Zones::pick`]); in the
//! last [`BAND`] of a zone the next zone blends in, and over the last
//! `shadow-fade` of the distance shadows fade out, both continuous, so a
//! point the two renderers round to different sides of an edge differs by
//! almost nothing. The filter is a 3-texel box (it averages the 3x3 pattern
//! of lighter shadows exactly) widened by `widen` texels so the soft edge is
//! `shadow-softness` metres in every zone (at least 3 and at most 6 of its
//! texels); the normal offset and depth bias grow with the filter's width in metres.

use super::casters::{self, Slice};
use super::sun_grid::Grid;
use crate::camera::{Camera, Projection};
use crate::math::{Mat4, Vec3};
use crate::scene::Environment;

/// The most zones a view has.
pub const MAX_CASCADES: usize = 4;
/// The last share of a zone's depth where the next zone blends in.
pub const BAND: f32 = 0.2;
/// The filter's narrowest width in texels: a box this wide averages the 3x3
/// pattern of lighter shadows exactly.
pub const BOX: f32 = 3.0;
/// The most texels the box is widened by for softness.
pub const MAX_WIDEN: f32 = 3.0;
/// Lookups start this many filter widths (in metres) off the surface.
const NORMAL_OFFSET: f32 = 0.57;
/// Depth tolerance, in filter widths (metres).
const DEPTH_BIAS: f32 = 0.34;

/// One zone: its map's matrix and how to read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascade {
    /// World to the zone's shadow-map clip space.
    pub light_vp: Mat4,
    /// Depth tolerance in depth-buffer units.
    pub bias: f32,
    /// How far lookups start off the surface, in metres.
    pub normal_offset: f32,
    /// Texels the 3-texel box filter is widened by (0 to [`MAX_WIDEN`]).
    pub widen: f32,
    /// A texel's width in metres.
    pub texel: f32,
    /// View depth where the next zone starts blending in, and where this zone ends.
    pub blend_from: f32,
    pub end: f32,
    /// In the sun's view (`Zones::sun_view`): the map's centre (x, y), its
    /// half width, and its depth range (z from `low` to `high`, high towards the sun).
    pub center: [f32; 2],
    pub radius: f32,
    pub low: f32,
    pub high: f32,
    /// Texels along each side of its map (`shadow-resolution` times its `shadow-zone-scale`).
    pub size: usize,
    /// The smallest caster it draws, in metres across (`shadow-min-caster`; 0: all).
    pub min_caster: f32,
    /// Its map is drawn again every this many world steps (`shadow-zone-refresh`; 1: every frame).
    pub refresh: u32,
    /// Where its map lies on the sun's grid, and how casters are drawn into it (`sun_grid`).
    pub grid: Grid,
}

/// Every zone of one camera's view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zones {
    pub cascades: [Cascade; MAX_CASCADES],
    /// How many of `cascades` are used (1 to 4).
    pub count: usize,
    /// The camera's position and unit forward: a point's depth is `(p - eye) . forward`.
    pub eye: Vec3,
    pub forward: Vec3,
    /// Shadows fade out from `fade_from` and are gone at `distance` (view depths).
    pub fade_from: f32,
    pub distance: f32,
    /// Texels along each side of the largest map.
    pub size: usize,
    /// World to the sun's view: x and y across, z towards the sun (no move).
    pub sun_view: Mat4,
    /// Unit direction towards the sun.
    pub sun: Vec3,
    /// Per zone, the part of the view that reads it (`casters`).
    pub slices: [Slice; MAX_CASCADES],
}

const EMPTY: Cascade = Cascade {
    light_vp: Mat4 { m: [[0.0; 4]; 4] },
    bias: 0.0,
    normal_offset: 0.0,
    widen: 0.0,
    texel: 0.0,
    blend_from: 0.0,
    end: 0.0,
    center: [0.0; 2],
    radius: 0.0,
    low: 0.0,
    high: 0.0,
    size: 0,
    min_caster: 0.0,
    refresh: 1,
    grid: Grid { texel: 0.0, size: 0, origin: [0; 2], anchor: [0; 2], top: 0.0, depth: 1.0 },
};

impl Zones {
    /// The zones of `camera`'s view of a picture `aspect` wide (width / height) under `env`'s sun.
    pub fn plan(env: &Environment, camera: &Camera, aspect: f32) -> Zones {
        let count = env.shadow_cascades.clamp(1, MAX_CASCADES);
        let base = env.shadow_resolution.max(16);
        let near = camera.near.max(0.01);
        let distance = env.shadow_distance.min(camera.far).max(near * 1.01);
        let splits = splits(near, distance, count, env.shadow_split.clamp(0.0, 1.0));
        let up = if env.sun_dir.y.abs() > 0.99 { Vec3::new(0.0, 0.0, -1.0) } else { Vec3::UP };
        let sun_view = Mat4::look_at(Vec3::ZERO, -env.sun_dir, up);
        let (eye, forward) = (camera.position, camera.forward());
        let lens = Lens::of(camera, aspect);
        let mut cascades = [EMPTY; MAX_CASCADES];
        let mut slices = [casters::EVERYWHERE; MAX_CASCADES];
        let mut start = near;
        for (i, c) in cascades.iter_mut().take(count).enumerate() {
            let end = splits[i + 1];
            let blend_from = if i + 1 < count { end - BAND * (end - splits[i]) } else { end };
            let (depth, sphere) = lens.sphere(start, end);
            let scale = env.shadow_zone_scale[i].clamp(0.0, 1.0);
            let size = if scale < 1.0 { ((base as f32 * scale).round() as usize).max(16) } else { base };
            *c = fit(env, sun_view, eye + forward * depth, sphere, size);
            (c.blend_from, c.end, c.size) = (blend_from, end, size);
            c.min_caster = env.shadow_min_caster[i].max(0.0) * c.texel;
            c.refresh = env.shadow_zone_refresh[i].max(1);
            // The first zone is read from the eye on (nothing nearer than `near` shows anyway).
            // A map kept for later steps serves other views, so it keeps every caster that reaches it.
            let from = if i == 0 { 0.0 } else { start };
            if c.refresh == 1 {
                slices[i] = Slice::new(camera, aspect, (from, end), env.sun_dir, c);
            }
            start = blend_from;
        }
        let fade_from = distance * (1.0 - env.shadow_fade.clamp(0.0, 1.0));
        let size = cascades[..count].iter().map(|c| c.size).max().unwrap_or(base);
        Zones { cascades, count, eye, forward, fade_from, distance, size, sun_view, sun: env.sun_dir, slices }
    }

    /// A world point's depth along the camera's view.
    pub fn depth(&self, p: Vec3) -> f32 {
        (p - self.eye).dot(self.forward)
    }

    /// The zone a point at view `depth` reads and how much of the next one
    /// blends in (0 to 1); `None` past the shadow distance (no shadow there).
    pub fn pick(&self, depth: f32) -> Option<(usize, f32)> {
        if depth.is_nan() || depth >= self.distance {
            return None;
        }
        let mut i = 0;
        while i + 1 < self.count && depth >= self.cascades[i].end {
            i += 1;
        }
        let c = &self.cascades[i];
        let next = if i + 1 < self.count && depth > c.blend_from {
            (depth - c.blend_from) / (c.end - c.blend_from)
        } else {
            0.0
        };
        Some((i, next))
    }

    /// `lit` (0 shadowed to 1 lit) after the fade at view `depth`.
    pub fn faded(&self, lit: f32, depth: f32) -> f32 {
        if depth > self.fade_from {
            1.0 - (1.0 - lit) * ((self.distance - depth) / (self.distance - self.fade_from))
        } else {
            lit
        }
    }
}

/// The view depths where zones meet: `count + 1` of them from `near` to
/// `far`, each `split` of the way from the even to the logarithmic one.
fn splits(near: f32, far: f32, count: usize, split: f32) -> [f32; MAX_CASCADES + 1] {
    let mut d = [far; MAX_CASCADES + 1];
    for (i, d) in d.iter_mut().enumerate().take(count + 1) {
        let f = i as f32 / count as f32;
        let even = near + (far - near) * f;
        let log = near * (far / near).powf(f);
        *d = even + (log - even) * split;
    }
    (d[0], d[count]) = (near, far);
    d
}

/// How wide the view is: per unit of depth (perspective) or fixed (orthographic).
enum Lens {
    /// The squared half diagonal at depth 1.
    Perspective(f32),
    /// The squared half diagonal.
    Orthographic(f32),
}

impl Lens {
    fn of(camera: &Camera, aspect: f32) -> Lens {
        match camera.projection {
            Projection::Perspective => {
                // Wide enough for a lens's fit and shift (`Camera::covering_tangents`).
                let (tx, ty) = camera.covering_tangents(aspect);
                Lens::Perspective(tx * tx + ty * ty)
            }
            Projection::Orthographic => {
                let (hy, hx) = (camera.ortho_size * 0.5, camera.ortho_size * 0.5 * aspect);
                let [sx, sy] = camera.shift.map(|s| 1.0 + 2.0 * s.abs());
                let (hx, hy) = if camera.shift == [0.0; 2] { (hx, hy) } else { (hx * sx, hy * sy) };
                Lens::Orthographic(hx * hx + hy * hy)
            }
        }
    }

    /// The smallest sphere centred on the view's axis that holds the slice
    /// from depth `a` to `b`: its centre's depth and its radius.
    fn sphere(&self, a: f32, b: f32) -> (f32, f32) {
        match *self {
            Lens::Perspective(k2) => {
                let c = ((a + b) * (1.0 + k2) * 0.5).min(b);
                let near = ((c - a) * (c - a) + k2 * a * a).sqrt();
                let far = ((b - c) * (b - c) + k2 * b * b).sqrt();
                (c, near.max(far))
            }
            Lens::Orthographic(k2) => {
                let h = (b - a) * 0.5;
                (a + h, (h * h + k2).sqrt())
            }
        }
    }
}

/// How many texels the box is widened by, for texels `texel` metres wide.
fn widen(softness: f32, texel: f32) -> f32 {
    (softness / texel - BOX).clamp(0.0, MAX_WIDEN)
}

/// The zone holding the sphere at `center` (world) with `sphere` radius.
fn fit(env: &Environment, sun_view: Mat4, center: Vec3, sphere: f32, size: usize) -> Cascade {
    let res = size as f32;
    // Room for the filter, the normal offset and the snap (up to 1.5 texels each way).
    let rough = 2.0 * sphere / res;
    let width = (BOX + widen(env.shadow_softness, rough)) * rough;
    let radius = sphere + width * (0.5 + NORMAL_OFFSET) + 3.0 * rough;
    let texel = 2.0 * radius / res;
    let widen = widen(env.shadow_softness, texel);
    let width = (BOX + widen) * texel;
    // Snapped to the sun's grid of whole 3x3 blocks, which never moves: by
    // whole texels so edges don't crawl, by whole blocks so a lighter
    // shadow's pattern (`translucent::covers`, by map texel) stays on the world.
    let q = sun_view.transform_point(center);
    // Casters up to the shadow distance towards the sun still reach it.
    let (low, high) = (q.z - radius, q.z + radius + env.shadow_distance);
    let grid = Grid::new(q, texel, size, (radius, env.shadow_distance));
    Cascade {
        light_vp: grid.light_vp(&sun_view),
        bias: DEPTH_BIAS * width / grid.depth,
        normal_offset: NORMAL_OFFSET * width,
        widen,
        texel,
        blend_from: 0.0,
        end: 0.0,
        center: grid.center(),
        radius,
        low,
        high,
        grid,
        ..EMPTY
    }
}

#[cfg(test)]
#[path = "cascades_tests.rs"]
mod tests;
