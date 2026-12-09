//! Aerial perspective under the physical sky (Hillaire 2020, section 5.5):
//! the air between the eye and a surface dims it and lays its own light
//! over it, `color * T + S`, from the same transmittance and
//! multiple-scattering tables as the sky.
//!
//! The table is distance-sliced over the sky view's directions, not over
//! the camera's frustum: its columns are the sky-view table's (azimuth from
//! the sun's, u = sin(Δ/2); elevation, rows crowded at the horizon, one row
//! on it), each column [`AERIAL`]'s slices out to [`AERIAL_FAR`] km of air
//! along that direction from the eye 10 m up, slice k at (k / (n - 1))²
//! of it (crowded near the eye, where surfaces are). A texel is the light
//! the air sends back along the way per unit sun (RGB) and the mean of its
//! transmittance (the paper keeps one too). It depends only on what the
//! sky-view table does (the tables, the sun's rounded height, Mie's g), so it
//! is built with it, not per camera: a camera that moves or turns costs
//! nothing, and so does a sun that only turns round.
//!
//! A surface `dist` metres away reads it at `dist * aerial-scale` metres of
//! air (beyond [`AERIAL_FAR`], the last slice), blending the eight texels
//! around the point by hand, as `shaders.hlsl`'s `sky_aerial_sample` does.
//! The CPU renderer builds it here; the card marches the same columns in
//! `cs_aerial` from the same transmittance and multiple-scattering texels.

use super::ambient::SkyLight;
use super::atmosphere::{eye_radius, mie_phase, radii, rayleigh_phase, shadowed, Medium, Tables, SEGMENT};
use super::lanes::{Vec3x4, F4};
use super::sky_view::{view_uv, PhysicalSky};
use crate::math::Vec3;
use crate::scene::Atmosphere;
use std::f32::consts::FRAC_PI_2;

/// (azimuth, elevation, distance slices, steps between two slices).
/// `aerial_size_study`, a gray surface 0 to 32 km away against a 96x97x96
/// table at 8 steps, in 8-bit levels after exposure: never off by more than
/// 1 at sun heights -2, 2 and 30 degrees (mean 0.02 to 0.04); 16x17 columns
/// reach 3 near a low sun. A pixel reads 8 texels whatever the size, and the
/// card marches this one in about 0.013 ms.
pub const AERIAL: (usize, usize, usize, usize) = (32, 33, 32, 2);
/// The particles' table, built with the sky's light on both renderers'
/// sky (the card's too, on the processor): particles are soft and the air
/// smooth, so small. In the same study it is off by at most 3 levels (mean
/// 0.14 to 0.22) and is built in about a quarter of a 16x17x16 one's time.
pub const AERIAL_COARSE: (usize, usize, usize, usize) = (16, 17, 8, 1);
/// How far along a direction the table reaches, km of air.
pub const AERIAL_FAR: f32 = 32.0;

/// The aerial-perspective table: column (y * width + x) holds its slices in a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Aerial {
    pub size: (usize, usize, usize, usize),
    pub texels: Vec<[f32; 4]>,
}

impl Aerial {
    /// The eight texels around (u, v, w) (each clamped to 0..=1) blended by
    /// hand: along the slices first, then across, as the card does.
    #[allow(clippy::manual_clamp)] // a NaN coordinate reads a texel instead of spreading
    pub fn sample(&self, u: f32, v: f32, w: f32) -> [f32; 4] {
        let (width, height, depth, _) = self.size;
        let (lx, ly, lz) = ((width - 1) as f32, (height - 1) as f32, (depth - 1) as f32);
        let fx = u.max(0.0).min(1.0) * lx;
        let fy = v.max(0.0).min(1.0) * ly;
        let fz = w.max(0.0).min(1.0) * lz;
        let (x0, y0, z0) = (fx.floor().min(lx - 1.0), fy.floor().min(ly - 1.0), fz.floor().min(lz - 1.0));
        let (tx, ty, tz) = (fx - x0, fy - y0, fz - z0);
        let column = y0 as usize * width + x0 as usize;
        let at = |c: usize| {
            let (a, b) = (self.texels[c * depth + z0 as usize], self.texels[c * depth + z0 as usize + 1]);
            std::array::from_fn::<f32, 4, _>(|i| a[i] + (b[i] - a[i]) * tz)
        };
        let (a, b, c, d) = (at(column), at(column + 1), at(column + width), at(column + width + 1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bottom = c[i] + (d[i] - c[i]) * tx;
            top + (bottom - top) * ty
        })
    }
}

/// The table for a sun whose height has sine `mu_s`, `size` as [`AERIAL`],
/// for a white sun of brightness 1, rows of columns split over `threads`
/// (the same texels for any count).
pub fn build_aerial(
    a: &Atmosphere,
    tables: &Tables,
    mu_s: f32,
    size: (usize, usize, usize, usize),
    threads: usize,
) -> Aerial {
    let (width, height, depth, _) = size;
    let r = eye_radius(a);
    let mu_s = mu_s.clamp(-1.0, 1.0);
    let sin_s = (1.0 - mu_s * mu_s).max(0.0).sqrt();
    let mut texels = vec![[0.0f32; 4]; width * height * depth];
    let (du, dv) = (1.0 / (width - 1) as f32, 1.0 / (height - 1) as f32);
    let rows_each = height.div_ceil(threads.min(height / 4).max(1));
    let fill = |k: usize, chunk: &mut [[f32; 4]]| {
        for (i, out) in chunk.chunks_mut(depth).enumerate() {
            let (x, y) = (i % width, k * rows_each + i / width);
            let (u, v) = (x as f32 * du, y as f32 * dv);
            let side = 1.0 - 2.0 * v;
            let e = side * side.abs() * FRAC_PI_2;
            let (mu, cos_e) = (e.sin(), e.cos());
            let c = 1.0 - 2.0 * u * u;
            let nu = cos_e * c * sin_s + mu * mu_s;
            column(a, tables, (r, mu, mu_s, nu), size, out);
        }
    };
    if rows_each >= height {
        fill(0, &mut texels);
    } else {
        std::thread::scope(|s| {
            for (k, chunk) in texels.chunks_mut(rows_each * width * depth).enumerate() {
                let fill = &fill;
                s.spawn(move || fill(k, chunk));
            }
        });
    }
    Aerial { size, texels }
}

/// One column: from the eye along cosine `mu` (sun cosine `mu_s`, cosine
/// `nu` to the sun), the light gathered and the mean transmittance at each
/// slice, the air sampled `size.3` times between two slices (where the
/// sky's march samples them, [`SEGMENT`] into each step); below the ground
/// the air is taken as at it, above the atmosphere's top there is none.
fn column(
    a: &Atmosphere,
    tables: &Tables,
    (r, mu, mu_s, nu): (f32, f32, f32, f32),
    size: (usize, usize, usize, usize),
    out: &mut [[f32; 4]],
) {
    let radii = radii(a);
    let (bottom, top) = radii;
    let (pr, pm) = (rayleigh_phase(nu), mie_phase(a.mie_g, nu));
    let (mut light, mut through) = (Vec3::ZERO, Vec3::ONE);
    let (last, n) = ((size.2 - 1) as f32, size.3 as f32);
    out[0] = [0.0, 0.0, 0.0, 1.0];
    for (k, texel) in out.iter_mut().enumerate().skip(1) {
        let (a0, a1) = ((k - 1) as f32 / last, k as f32 / last);
        let (d0, d1) = (a0 * a0 * AERIAL_FAR, a1 * a1 * AERIAL_FAR);
        for s in 0..size.3 {
            let t0 = d0 + (d1 - d0) * (s as f32 / n);
            let t1 = d0 + (d1 - d0) * ((s as f32 + 1.0) / n);
            let t = t0 + (t1 - t0) * SEGMENT;
            let dt = t1 - t0;
            let rt = (r * r + t * t + 2.0 * r * t * mu).sqrt().max(bottom);
            if rt >= top {
                continue; // above the atmosphere: no air
            }
            let mu_t = ((r * mu_s + t * nu) / rt).clamp(-1.0, 1.0);
            let m = Medium::at(a, rt - bottom);
            let ext = m.extinction.max(Vec3::splat(1e-7));
            let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());
            let sun = if shadowed(rt, mu_t, bottom) { Vec3::ZERO } else { tables.sun(rt, mu_t, radii) };
            let source =
                sun * (m.rayleigh * pr + Vec3::splat(m.mie * pm)) + tables.multi(rt, mu_t, radii) * m.scattering();
            let share = (Vec3::ONE - step_t) * Vec3::new(1.0 / ext.x, 1.0 / ext.y, 1.0 / ext.z);
            light += through * source * share;
            through = through * step_t;
        }
        *texel = [light.x, light.y, light.z, (through.x + through.y + through.z) * (1.0 / 3.0)];
    }
}

/// Km of air per metre to a surface (the card's `sky_aerial`, the same product).
pub fn per_metre(a: &Atmosphere) -> f32 {
    a.aerial_scale * 0.001
}

/// `color` of a surface `dist` metres away along unit `dir` (eye to it),
/// seen through the air: as it is without a table (the gradient, or
/// `aerial-scale 0`).
#[inline(always)]
pub fn apply(sky: &PhysicalSky, color: Vec3, dir: Vec3, dist: f32) -> Vec3 {
    match sky.aerial.as_deref().and_then(|table| between(sky, table, dir, dist)) {
        Some((through, light)) => color * through + light,
        None => color,
    }
}

/// The air between the eye and a particle `dist` metres away along unit
/// `dir`, from [`AERIAL_COARSE`]: what gets through and the light it adds
/// (`None`: no air to speak of). The same on both renderers: the card colours
/// particles on the processor, where the table is built for both.
pub fn particle_air(sky: &PhysicalSky, dir: Vec3, dist: f32) -> Option<(f32, Vec3)> {
    between(sky, sky.aerial_coarse.as_deref()?, dir, dist)
}

/// What `table` says gets through `dist` metres along `dir`, and the light
/// the air there adds (the sky's sun and brightness applied).
#[inline(always)]
fn between(sky: &PhysicalSky, table: &Aerial, dir: Vec3, dist: f32) -> Option<(f32, Vec3)> {
    let air = dist * per_metre(&sky.atmosphere);
    if air <= 0.0 {
        return None;
    }
    let (u, v) = view_uv(dir, sky.sun_dir);
    let s = table.sample(u, v, (air * (1.0 / AERIAL_FAR)).sqrt());
    Some((s[3], Vec3::new(s[0], s[1], s[2]) * sky.scale()))
}

/// [`apply`] for four surfaces, under `light`'s sky (the gradient's: as they are).
#[inline(always)]
pub fn apply4(light: &SkyLight, color: Vec3x4, dir: Vec3x4, dist: F4) -> Vec3x4 {
    match &light.physical {
        Some(p) if p.aerial.is_some() => {
            let d = dist.to_array();
            Vec3x4::new(std::array::from_fn(|i| apply(p, color.lane(i), dir.lane(i), d[i])))
        }
        _ => color,
    }
}
