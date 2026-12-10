//! The fog's light volume (light shafts): for one camera, the light the fog
//! scatters toward the eye and what it lets through, along a ray per
//! column of the picture, at slice ends spaced as a share of their depth
//! ([`slice_depth`]: thinnest near the camera), out to the fog's `distance`.
//!
//! Why this way (froxels, Wronski 2014, Hillaire 2015, without history):
//! one small volume lights every surface, see-through object and the sky
//! with the same numbers, the sun's shadow comes from the zones the
//! surfaces already use and the lamps from the view's clusters, and the
//! cost depends on the grid, not the picture. A shadow's edge inside a
//! beam is far thinner than a slice, so where one point per slice lands
//! decides whether a column sees it: points at the same depths in every
//! column turned that into stripes a column wide, and too few slices let
//! light behind a wall into the slice in front of it. So the slices are
//! exponential, and each column's points sit at one of three offsets a
//! third of their stretch apart, shifted from row to row ([`interleave`]);
//! each slice then takes its light from the three columns around it in
//! its row (interleaved sampling, Keller and Heidrich 2001): three times
//! the points for the cost of one, spread over about a column. Only the
//! light is gathered, per share of the light hidden: the density is smooth
//! and stays each column's own. Only along the row: the rows below the
//! horizon run into the ground, where the sun's maps say shadow, and
//! gathered across rows that darkened the fog over far ground. Every
//! number is a fixed function of the column, so one picture is as clean
//! as the thousandth, nothing flickers or ghosts, and no history is kept
//! (a reprojected volume needs one, ghosts behind moving lamps and gives a
//! single picture nothing).
//!
//! Per column: a slice `k` from [`slice_depth`] `k` to `k + 1`; at each of
//! its points the density (`fog::density`), the sun times its phase and
//! shadow, each lamp of that point's cluster times its falloff, cone,
//! phase, spot shadow and `volumetric` strength; integrated over the
//! point's stretch in closed form (light `L (1 - e^-σh)`): the slice's own
//! light (times `light` and the albedo) and the share it hides. With the
//! light gathered, they sum front to back: texel `k` holds the light
//! scattered between the eye and slice end `k`, and what the fog lets
//! through to there (texel 0: none, all).
//!
//! The card builds the same texels (`gpu12/fog.rs`: `cs_fog_light` per
//! slice with the gather, `cs_fog_sum` per column) and samples them the
//! same way.

pub use super::fog_grid::{column_ndc, grid, interleave, slice_depth, slice_of};

use super::clusters::LightGrid;
use super::fog::{density, phase};
use super::spot_shadows::SpotShadows;
use super::sun_shadows::SunShadows;
use crate::camera::{Camera, RayBasis};
use crate::math::{Mat4, Vec3, Vec4};
use crate::scene::Environment;

/// A lamp's light in the fog is `brightness / max(d², NEAR2)`: kept finite
/// beside the lamp, where a slice is far wider than the bright spot.
pub const NEAR2: f32 = 0.25;

/// One camera's light volume.
#[derive(Default)]
pub struct FogVolume {
    /// Columns across, rows down, slices along the view, points per slice.
    pub cols: usize,
    pub rows: usize,
    pub slices: usize,
    pub samples: usize,
    /// How far it reaches along the view, metres.
    pub far: f32,
    /// Light scattered (xyz) and let through (w), per column `slices + 1` texels.
    pub texels: Vec<[f32; 4]>,
    /// Each slice's own light (xyz) and share hidden (w), per column `slices`.
    segments: Vec<[f32; 4]>,
    /// The sky's light the fog scatters, per unit it hides (`fog::ambient`).
    pub ambient: Vec3,
    /// How far the sky is: the camera's far plane (`fog::sky_seen`).
    pub sky_far: f32,
    eye: Vec3,
    /// The camera's unit forward: a point's depth is `(p - eye) · forward`.
    forward: Vec3,
    view_proj: Mat4,
}

/// What lights the fog: the sun's zones, the view's lamps and the sky (`fog::ambient`).
pub struct FogLights<'a> {
    pub sun: Option<&'a SunShadows>,
    pub lamps: Option<(&'a LightGrid, &'a SpotShadows)>,
    pub sky: Vec3,
}

impl FogVolume {
    /// Builds the volume of `camera`'s view of a `size` picture; `false`
    /// (nothing built) when the fog needs none (`Fog::volume`) or the camera is orthographic.
    pub fn build(
        &mut self,
        env: &Environment,
        camera: &Camera,
        size: (usize, usize),
        lights: FogLights,
        threads: usize,
    ) -> bool {
        self.build_grid(env, (camera, size), grid(env, size), lights, threads)
    }

    /// [`build`](Self::build) with `cols` x `rows` columns, `slices` slices and `samples` points in each.
    pub fn build_grid(
        &mut self,
        env: &Environment,
        (camera, size): (&Camera, (usize, usize)),
        (cols, rows, slices, samples): (usize, usize, usize, usize),
        lights: FogLights,
        threads: usize,
    ) -> bool {
        if !env.fog.volume(env.fog_density) || camera.parallel().is_some() {
            return false;
        }
        let aspect = size.0 as f32 / size.1 as f32;
        (self.cols, self.rows, self.slices, self.samples, self.far) = (cols, rows, slices, samples, env.fog.distance);
        (self.eye, self.forward) = (camera.position, camera.forward());
        (self.ambient, self.sky_far) = (lights.sky, camera.far);
        self.view_proj = camera.projection(aspect) * camera.view();
        let rays = camera.ray_basis(aspect);
        let (mut segments, mut texels) = (std::mem::take(&mut self.segments), std::mem::take(&mut self.texels));
        segments.resize(cols * slices * rows, [0.0; 4]);
        texels.resize(cols * (slices + 1) * rows, [0.0; 4]);
        let this = &*self;
        let work: Vec<(usize, &mut [[f32; 4]])> = segments.chunks_mut(cols * slices).enumerate().collect();
        super::parallel::run_each(work, threads, |(row, out)| {
            for (col, column) in out.chunks_mut(slices).enumerate() {
                this.march(env, &rays, (col, row), &lights, column);
            }
        });
        let work: Vec<(usize, &mut [[f32; 4]])> = texels.chunks_mut(cols * (slices + 1)).enumerate().collect();
        super::parallel::run_each(work, threads, |(row, out)| {
            for (col, column) in out.chunks_mut(slices + 1).enumerate() {
                this.sum(&segments, (col, row), column);
            }
        });
        (self.segments, self.texels) = (segments, texels);
        true
    }

    /// Each column's slices: the light each scatters toward the eye, and the
    /// share of what comes through it that it hides (`1 - e^-τ`).
    fn march(
        &self,
        env: &Environment,
        rays: &RayBasis,
        (col, row): (usize, usize),
        lights: &FogLights,
        out: &mut [[f32; 4]],
    ) {
        let d = self.ray(rays, (col, row));
        let len = d.length();
        let dir = d * (1.0 / len);
        let fog = &env.fog;
        let sun = env.sun_color * phase(fog.anisotropy, dir.dot(env.sun_dir));
        let tint = super::fog::scatter(fog);
        // Unlit (only uneven) it lets through what it lets through, and scatters nothing.
        let lit_by = fog.lit().then_some(lights);
        let n = self.samples as f32;
        let offset = interleave(col, row);
        for (k, segment) in out.iter_mut().enumerate() {
            let (z0, z1) = (slice_depth(k, self.slices, self.far), slice_depth(k + 1, self.slices, self.far));
            let dz = (z1 - z0) / n;
            let h = dz * len;
            let (mut seg, mut kept) = (Vec3::ZERO, 1.0f32);
            for j in 0..self.samples {
                let p = self.eye + d * (z0 + (j as f32 + offset) * dz);
                let sigma = density(env, p);
                let lit = lit_by.map_or(Vec3::ZERO, |lights| {
                    // A sun that sends nothing this way (below the horizon) needs no shadow.
                    let shadow = match lights.sun {
                        Some(s) if sun != Vec3::ZERO => s.sample(p, env.sun_dir),
                        _ => 1.0,
                    };
                    sun * shadow + lamps_at(lights, p, dir, fog.anisotropy)
                });
                let e = (-sigma * h).exp();
                seg += lit * (kept * (1.0 - e));
                kept *= e;
            }
            let seg = seg * tint;
            *segment = [seg.x, seg.y, seg.z, 1.0 - kept];
        }
    }

    /// One column's texels, front to back. Each slice keeps its own share
    /// hidden (the fog's density is smooth: it needs no more points) and
    /// takes its light per share hidden from its row's three columns around
    /// it (on the picture), whose points sit a third of their stretch apart
    /// ([`interleave`]): the shadows' and lamps' edges are what need them.
    fn sum(&self, segments: &[[f32; 4]], (col, row): (usize, usize), out: &mut [[f32; 4]]) {
        let (c0, c1) = (col.saturating_sub(1), (col + 1).min(self.cols - 1));
        let (mut light, mut through) = (Vec3::ZERO, 1.0f32);
        out[0] = [0.0, 0.0, 0.0, 1.0];
        for (k, texel) in out.iter_mut().enumerate().skip(1) {
            let at = |c: usize| segments[(row * self.cols + c) * self.slices + k - 1];
            let (mut sum, mut hidden) = (Vec3::ZERO, 0.0f32);
            for c in c0..=c1 {
                let t = at(c);
                sum += Vec3::new(t[0], t[1], t[2]);
                hidden += t[3];
            }
            let own = at(col)[3];
            let seg = if hidden > 0.0 { sum * (own / hidden) } else { Vec3::ZERO };
            light += seg * through;
            through *= 1.0 - own;
            *texel = [light.x, light.y, light.z, through];
        }
    }

    /// Column (`col`, `row`)'s ray through its centre, one metre of depth long.
    fn ray(&self, rays: &RayBasis, (col, row): (usize, usize)) -> Vec3 {
        let (x, y) = (column_ndc(col, self.cols), -column_ndc(row, self.rows));
        rays.forward + rays.right * x + rays.up * y
    }

    /// Where the camera is, and its unit forward.
    pub fn eye(&self) -> Vec3 {
        self.eye
    }

    pub fn forward(&self) -> Vec3 {
        self.forward
    }

    /// A world point's depth along the view.
    pub fn depth(&self, p: Vec3) -> f32 {
        (p - self.eye).dot(self.forward)
    }

    /// The light scattered toward the eye in front of `p` and what the fog
    /// lets through to it, blended from the eight texels around it.
    pub fn sample(&self, p: Vec3) -> (Vec3, f32) {
        let c = self.view_proj.transform(Vec4::point(p));
        let w = if c.w.abs() > 1e-6 { c.w } else { 1e-6 };
        let fx = (c.x / w * 0.5 + 0.5) * self.cols as f32 - 0.5;
        let fy = (0.5 - c.y / w * 0.5) * self.rows as f32 - 0.5;
        let fz = slice_of(self.depth(p), self.far) * self.slices as f32;
        self.texel_at(fx, fy, fz)
    }

    /// The whole volume in front of the sky at NDC (x, y): the light it
    /// scattered toward the eye and what it lets through.
    pub fn far_light(&self, x: f32, y: f32) -> (Vec3, f32) {
        let fx = (x * 0.5 + 0.5) * self.cols as f32 - 0.5;
        let fy = (0.5 - y * 0.5) * self.rows as f32 - 0.5;
        self.texel_at(fx, fy, self.slices as f32)
    }

    /// The texels around (fx, fy, fz) (column, row, slice end), blended by hand along the slices first.
    pub fn texel_at(&self, fx: f32, fy: f32, fz: f32) -> (Vec3, f32) {
        let clamp = |f: f32, n: usize| f.clamp(0.0, (n - 1) as f32);
        let (fx, fy, fz) = (clamp(fx, self.cols), clamp(fy, self.rows), clamp(fz, self.slices + 1));
        let (x0, y0, z0) = (fx.floor(), fy.floor(), fz.floor());
        let (tx, ty, tz) = (fx - x0, fy - y0, fz - z0);
        let (x0, y0, z0) = (x0 as usize, y0 as usize, z0 as usize);
        let (x1, y1, z1) = ((x0 + 1).min(self.cols - 1), (y0 + 1).min(self.rows - 1), (z0 + 1).min(self.slices));
        let d = self.slices + 1;
        let at = |x: usize, y: usize| {
            let base = (y * self.cols + x) * d;
            let (a, b) = (self.texels[base + z0], self.texels[base + z1]);
            [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * tz)
        };
        let lerp = |a: [f32; 4], b: [f32; 4], t: f32| [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t);
        let top = lerp(at(x0, y0), at(x1, y0), tx);
        let bottom = lerp(at(x0, y1), at(x1, y1), tx);
        let v = lerp(top, bottom, ty);
        (Vec3::new(v[0], v[1], v[2]), v[3])
    }
}

/// The lamps' light at `p` in the fog, seen along `dir` (anisotropy `g`).
pub(super) fn lamps_at(lights: &FogLights, p: Vec3, dir: Vec3, g: f32) -> Vec3 {
    let Some((grid, spots)) = lights.lamps else { return Vec3::ZERO };
    let mut sum = Vec3::ZERO;
    for &i in grid.lights_at(p) {
        let lamp = &grid.lamps[i as usize];
        let to = lamp.at - p;
        let d2 = to.dot(to);
        let x = d2 * lamp.inv_range2;
        if x >= 1.0 || lamp.volume <= 0.0 {
            continue;
        }
        let d = d2.sqrt();
        let l = to * (1.0 / d.max(1e-6));
        let w = (1.0 - x * x).clamp(0.0, 1.0);
        let k = w * w / d2.max(NEAR2) * super::lights::spot(-l.dot(lamp.dir), lamp.scale, lamp.offset);
        if k <= 0.0 {
            continue;
        }
        let k = match lamp.shadow {
            Some(tile) => k * spots.lit(tile, p, l, l, d),
            None => k,
        };
        sum += lamp.color * (k * lamp.volume * phase(g, l.dot(dir)));
    }
    sum
}
