//! The fog's light volume (light shafts): for one camera, the light the fog
//! scatters toward the eye and what it lets through, along a ray per
//! column of the picture, at slice ends spaced as squares (fine near the
//! camera, coarse far, as `aerial`), out to the fog's `distance`.
//!
//! Why this way (froxels without history): one small volume lights every
//! surface, see-through object and the sky with the same numbers, the sun's
//! shadow comes from the zones the surfaces already use and the lamps from
//! the view's clusters, and the cost depends on the grid, not the picture.
//! Without temporal reprojection nothing ghosts or depends on earlier
//! frames; instead each slice takes `samples` fixed points spread over its
//! own depth (no jitter, no noise), so shafts stay put and never flicker.
//! Should temporal anti-aliasing want to denoise a coarser volume later, the
//! points' place in the slice is the one thing to offset by frame number.
//!
//! Per column: a slice `k` from depth `far ((k-1)/S)²` to `far (k/S)²`;
//! at each of its points the density (`fog::density`), the sun times its
//! phase and shadow, each lamp of that point's cluster times its falloff,
//! cone, phase, spot shadow and `volumetric` strength; integrated over the
//! point's stretch in closed form (light `L (1 - e^-σh)`). The slice's
//! light (times `light` and the albedo) and optical depth then sum front
//! to back: texel `k` holds the light scattered between the eye and slice
//! end `k`, and what the fog lets through to there (texel 0: none, all).
//!
//! The card builds the same texels (`gpu/fog.rs`: `cs_fog_light` per
//! slice, `cs_fog_sum` per column) and samples them the same way.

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

/// The columns, rows, slices and samples of a `size` picture with the scene's fog quality.
pub fn grid(env: &Environment, (width, height): (usize, usize)) -> (usize, usize, usize, usize) {
    let (pixels, slices, samples) = env.fog.quality.grid();
    (width.div_ceil(pixels).max(1), height.div_ceil(pixels).max(1), slices, samples)
}

/// Column `i` of `n`'s centre in NDC.
pub fn column_ndc(i: usize, n: usize) -> f32 {
    (i as f32 + 0.5) / n as f32 * 2.0 - 1.0
}

/// Depth of slice end `k` of `slices`, out to `far`.
pub fn slice_depth(k: usize, slices: usize, far: f32) -> f32 {
    let t = k as f32 / slices as f32;
    far * (t * t)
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
        if !env.fog.volume(env.fog_density) || camera.parallel().is_some() {
            return false;
        }
        let aspect = size.0 as f32 / size.1 as f32;
        let (cols, rows, slices, samples) = grid(env, size);
        (self.cols, self.rows, self.slices, self.samples, self.far) = (cols, rows, slices, samples, env.fog.distance);
        (self.eye, self.forward) = (camera.position, camera.forward());
        (self.ambient, self.sky_far) = (lights.sky, camera.far);
        self.view_proj = camera.projection(aspect) * camera.view();
        let rays = camera.ray_basis(aspect);
        let per_row = cols * (slices + 1);
        let mut texels = std::mem::take(&mut self.texels);
        texels.resize(per_row * rows, [0.0; 4]);
        let this = &*self;
        let work: Vec<(usize, &mut [[f32; 4]])> = texels.chunks_mut(per_row).enumerate().collect();
        super::parallel::run_each(work, threads, |(row, out)| {
            for (col, column) in out.chunks_mut(slices + 1).enumerate() {
                this.march(env, &rays, (col, row), &lights, column);
            }
        });
        self.texels = texels;
        true
    }

    /// One column's texels, front to back.
    fn march(
        &self,
        env: &Environment,
        rays: &RayBasis,
        (col, row): (usize, usize),
        lights: &FogLights,
        out: &mut [[f32; 4]],
    ) {
        let (x, y) = (column_ndc(col, self.cols), -column_ndc(row, self.rows));
        let d = rays.forward + rays.right * x + rays.up * y;
        let len = d.length();
        let dir = d * (1.0 / len);
        let fog = &env.fog;
        let sun = env.sun_color * phase(fog.anisotropy, dir.dot(env.sun_dir));
        let tint = super::fog::scatter(fog);
        // Unlit (only uneven) it lets through what it lets through, and scatters nothing.
        let lit_by = fog.lit().then_some(lights);
        let (mut light, mut through) = (Vec3::ZERO, 1.0f32);
        out[0] = [0.0, 0.0, 0.0, 1.0];
        let n = self.samples as f32;
        for (k, texel) in out.iter_mut().enumerate().skip(1) {
            let (z0, z1) = (slice_depth(k - 1, self.slices, self.far), slice_depth(k, self.slices, self.far));
            let dz = (z1 - z0) / n;
            let h = dz * len;
            let (mut seg, mut kept, mut depth) = (Vec3::ZERO, 1.0f32, 0.0f32);
            for j in 0..self.samples {
                let p = self.eye + d * (z0 + (j as f32 + 0.5) * dz);
                let sigma = density(env, p);
                let lit = lit_by.map_or(Vec3::ZERO, |lights| {
                    let shadow = lights.sun.map_or(1.0, |s| s.sample(p, env.sun_dir));
                    sun * shadow + lamps_at(lights, p, dir, fog.anisotropy)
                });
                let e = (-sigma * h).exp();
                seg += lit * (kept * (1.0 - e));
                kept *= e;
                depth += sigma * h;
            }
            light += seg * tint * through;
            through *= (-depth).exp();
            *texel = [light.x, light.y, light.z, through];
        }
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
        let fz = (self.depth(p) / self.far).clamp(0.0, 1.0).sqrt() * self.slices as f32;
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
fn lamps_at(lights: &FogLights, p: Vec3, dir: Vec3, g: f32) -> Vec3 {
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
