//! Which lights each part of the view shades (clustered forward shading).
//! The view is cut into 16 x 9 screen tiles and 24 depth slices (spaced
//! evenly in log depth, from the camera's near to its far plane): 3456
//! clusters. Once per camera and frame, [`LightGrid::build`] lists for each
//! cluster the lights whose range reaches into it, in scene order; a pixel
//! then shades only its cluster's lights, so the cost per pixel stays flat
//! however many lights the scene has. Both renderers read the same lists
//! (the card gets them as buffers), so they add the same lights in the same
//! order.
//!
//! A light goes into every cluster of the box around its range sphere (a
//! screen rectangle from the sphere's box projected, and its depth span), a
//! little bigger than needed (`MARGIN`), so a pixel that rounds into the
//! next cluster on the card still finds every light that reaches it: a
//! light missing from a cluster is out of range there, and adds 0 anyway.
//! A sphere reaching behind the camera covers the whole screen.
//!
//! # When there are too many
//!
//! A view shades at most [`MAX_VIEW_LIGHTS`] lights and a cluster at most
//! [`MAX_CLUSTER_LIGHTS`]: the first ones in scene order (the lowest
//! numbers). That rule is fixed and doesn't depend on the camera's place
//! within the view, so lights don't pop on and off as the camera moves, and
//! a scene says which lights matter most by listing them first. `inspect`
//! reports lights left out ([`LightGrid::left_out`], [`LightGrid::full`]).

use super::lights::{shine, Lamp};
use super::shading::Spec;
use super::spot_shadows::SpotShadows;
use crate::camera::Camera;
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::{MAX_CLUSTER_LIGHTS, MAX_VIEW_LIGHTS};

pub const TILES_X: usize = 16;
pub const TILES_Y: usize = 9;
pub const SLICES: usize = 24;
pub const CELLS: usize = TILES_X * TILES_Y * SLICES;
/// How much bigger than needed a light's box of clusters is: in screen
/// units (-1 to 1) across, and as a share of its depth.
const MARGIN: f32 = 1e-3;

/// One view's lights and the lights of each of its clusters.
pub struct LightGrid {
    /// The lights the view can see, in scene order (at most [`MAX_VIEW_LIGHTS`]).
    pub lamps: Vec<Lamp>,
    /// Per cluster: where its list starts in `items`, and how long it is.
    pub cells: Vec<[u32; 2]>,
    /// Every cluster's list, one after another: indices into `lamps`.
    pub items: Vec<u32>,
    /// World to clip space, as the geometry uses it.
    pub view_proj: Mat4,
    /// A world point's depth along the view is `row · (p, 1)`.
    pub depth_row: [f32; 4],
    pub near: f32,
    /// A depth's slice is `ln(depth / near) * slice_scale`.
    pub slice_scale: f32,
    /// Lights in view left out because the view had [`MAX_VIEW_LIGHTS`].
    pub left_out: usize,
    /// Clusters that had more than [`MAX_CLUSTER_LIGHTS`] and dropped the rest.
    pub full: usize,
    boxes: Vec<[usize; 6]>,
    counts: Vec<u32>,
}

impl Default for LightGrid {
    fn default() -> Self {
        LightGrid {
            lamps: Vec::new(),
            cells: Vec::new(),
            items: Vec::new(),
            view_proj: Mat4::IDENTITY,
            depth_row: [0.0; 4],
            near: 1.0,
            slice_scale: 1.0,
            left_out: 0,
            full: 0,
            boxes: Vec::new(),
            counts: Vec::new(),
        }
    }
}

fn tile(ndc: f32, tiles: usize) -> usize {
    ((ndc * 0.5 + 0.5) * tiles as f32).floor().clamp(0.0, tiles as f32 - 1.0) as usize
}

impl LightGrid {
    /// Lists the lights of each cluster of `camera`'s view (`aspect`: its
    /// width over height), from `lamps` in scene order. Keeps its buffers.
    pub fn build(&mut self, lamps: &[Lamp], camera: &Camera, aspect: f32) {
        let (view, proj) = (camera.view(), camera.projection(aspect));
        self.view_proj = proj * view;
        let d = view.m[2];
        self.depth_row = [-d[0], -d[1], -d[2], -d[3]];
        self.near = camera.near;
        self.slice_scale = SLICES as f32 / (camera.far / camera.near).ln();
        (self.left_out, self.full) = (0, 0);
        self.lamps.clear();
        self.boxes.clear();
        for lamp in lamps {
            let Some(b) = self.cluster_box(lamp, &view, &proj, camera) else { continue };
            if self.lamps.len() == MAX_VIEW_LIGHTS {
                self.left_out += 1;
                continue;
            }
            self.lamps.push(*lamp);
            self.boxes.push(b);
        }
        // Count, then fill: each cluster's list in scene order, the first ones kept.
        self.counts.clear();
        self.counts.resize(CELLS, 0);
        for b in &self.boxes {
            for_each_cell(b, |c| self.counts[c] += 1);
        }
        self.cells.clear();
        let mut start = 0;
        for &count in &self.counts {
            let kept = count.min(MAX_CLUSTER_LIGHTS as u32);
            self.full += (count > kept) as usize;
            self.cells.push([start, kept]);
            start += kept;
        }
        self.items.clear();
        self.items.resize(start as usize, 0);
        self.counts.fill(0);
        for (i, b) in self.boxes.iter().enumerate() {
            for_each_cell(b, |c| {
                let [start, kept] = self.cells[c];
                if self.counts[c] < kept {
                    self.items[(start + self.counts[c]) as usize] = i as u32;
                    self.counts[c] += 1;
                }
            });
        }
    }

    /// The clusters a light's range can reach (tiles x, y and slices, each
    /// first and last), or `None` if it reaches nothing in view.
    fn cluster_box(&self, lamp: &Lamp, view: &Mat4, proj: &Mat4, camera: &Camera) -> Option<[usize; 6]> {
        let (c, r) = (view.transform_point(lamp.at), lamp.range);
        let depth = -c.z;
        let (front, back) = (depth - r, depth + r);
        if back < camera.near || front > camera.far {
            return None;
        }
        let s0 = self.slice(front.max(camera.near) * (1.0 - MARGIN));
        let s1 = self.slice(back.min(camera.far) * (1.0 + MARGIN));
        let whole = [0, TILES_X - 1, 0, TILES_Y - 1, s0, s1];
        if camera.parallel().is_none() && front <= 1e-3 {
            return Some(whole); // reaches behind the camera: anywhere on screen
        }
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for corner in 0..8 {
            let s = |bit: usize| if corner & bit == 0 { -r } else { r };
            let p = proj.transform(Vec4::point(c + Vec3::new(s(1), s(2), s(4))));
            let (x, y) = (p.x / p.w, p.y / p.w);
            (lo, hi) = ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]);
        }
        let (lo, hi) = (lo.map(|v| v - MARGIN), hi.map(|v| v + MARGIN));
        if hi[0] < -1.0 || lo[0] > 1.0 || hi[1] < -1.0 || lo[1] > 1.0 {
            return None;
        }
        // Screen y runs down: the top tile comes from the highest point.
        Some([tile(lo[0], TILES_X), tile(hi[0], TILES_X), tile(-hi[1], TILES_Y), tile(-lo[1], TILES_Y), s0, s1])
    }

    fn slice(&self, depth: f32) -> usize {
        let s = ((depth.max(self.near) / self.near).ln() * self.slice_scale).floor();
        s.clamp(0.0, SLICES as f32 - 1.0) as usize
    }

    /// The cluster a world point on screen falls in. The card works it out
    /// the same way (`cluster_of` in `shaders.hlsl`).
    pub fn cell(&self, p: Vec3) -> usize {
        let m = &self.view_proj.m;
        let row = |r: &[f32; 4]| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3];
        let (x, y, w) = (row(&m[0]), row(&m[1]), row(&m[3]));
        let (tx, ty) = (tile(x / w, TILES_X), tile(-(y / w), TILES_Y));
        (self.slice(row(&self.depth_row)) * TILES_Y + ty) * TILES_X + tx
    }

    /// The lights that may reach the world point `p` (indices into `lamps`, in scene order).
    pub fn lights_at(&self, p: Vec3) -> &[u32] {
        let [start, count] = self.cells[self.cell(p)];
        &self.items[start as usize..(start + count) as usize]
    }

    /// The lights that reach the world point `p` (ignoring which way the
    /// surface faces; a shadowed spot's shadow counts, looked up as if the
    /// surface faced the spot): each one's place in `Scene::lights` and its
    /// light there (its brightest color channel times the falloff, cone and shadow).
    pub fn reaching(&self, p: Vec3, spots: &SpotShadows) -> Vec<(u32, f32)> {
        let mut out = Vec::new();
        for &i in self.lights_at(p) {
            let lamp = &self.lamps[i as usize];
            let to = lamp.at - p;
            let d2 = to.dot(to);
            let l = to * (1.0 / d2.sqrt().max(1e-6));
            let k = super::lights::falloff(d2, lamp.inv_range2)
                * super::lights::spot(-l.dot(lamp.dir), lamp.scale, lamp.offset)
                * lamp.shadow.map_or(1.0, |t| spots.lit(t, p, l, l, d2.sqrt()));
            if k > 0.0 {
                out.push((lamp.index, k * lamp.color.x.max(lamp.color.y).max(lamp.color.z)));
            }
        }
        out
    }

    /// Everything the lights of `world`'s cluster add there, in their order
    /// ([`shine`]): the light for the diffuse part and the highlight.
    /// `spots` has the shadowed spots' tiles.
    pub fn shade(&self, world: Vec3, n: Vec3, v: Vec3, spec: &Spec, spots: &SpotShadows) -> (Vec3, Vec3) {
        let (mut light, mut highlight) = (Vec3::ZERO, Vec3::ZERO);
        for &i in self.lights_at(world) {
            if let Some((l, h)) = shine(&self.lamps[i as usize], world, n, v, spec, spots) {
                (light, highlight) = (light + l, highlight + h);
            }
        }
        (light, highlight)
    }
}

/// Runs `f` on every cluster in the box (tiles x, y and slices, each first and last).
fn for_each_cell(b: &[usize; 6], mut f: impl FnMut(usize)) {
    for s in b[4]..=b[5] {
        for y in b[2]..=b[3] {
            for x in b[0]..=b[1] {
                f((s * TILES_Y + y) * TILES_X + x);
            }
        }
    }
}

#[cfg(test)]
#[path = "clusters_tests.rs"]
mod tests;
