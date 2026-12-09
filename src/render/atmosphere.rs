//! The physical sky's air and its two tables that depend only on it
//! (Hillaire 2020, "A Scalable and Production Ready Sky and Atmosphere
//! Rendering Technique"; Bruneton 2017's transmittance mapping):
//!
//! - **Transmittance** ([`TRANSMITTANCE`]: 256 x 64): how much light gets
//!   through the air from a point at radius r along a direction with cosine
//!   mu to the zenith, out to the top. 40 midpoint steps of optical depth.
//! - **Multiple scattering** ([`MULTI`]: 32 x 32): the light scattered two
//!   and more times, as an isotropic radiance per (sun cosine, height):
//!   64 directions, 20 steps each, second order over (1 - f_ms) (paper eq.
//!   5 to 10), the ground's bounce included.
//!
//! Both are built for a white sun of brightness 1 (the sun's color scales
//! the whole sky afterwards) and only when the medium changes
//! ([`Atmosphere::medium_key`]). `sky_view.rs` marches the view with them.
//!
//! A table's texel (i, j) sits at exactly (i / (w - 1), j / (h - 1)) and
//! [`Lut::sample`] blends the four around a point by hand, as
//! `shaders.hlsl`'s `sky_lut` does with `Load`: the card reads the very
//! texels the CPU built (`gpu::atmosphere` uploads them), so both renderers
//! sample the same numbers. Distances are km, coefficients per km.

use crate::math::Vec3;
use crate::scene::Atmosphere;
use std::f32::consts::PI;

/// Transmittance table size: (cosine, height).
pub const TRANSMITTANCE: (usize, usize) = (256, 64);
/// Multiple-scattering table side: (sun cosine, height).
pub const MULTI: usize = 32;
const TRANSMITTANCE_STEPS: usize = 40;
/// Directions per side of the multiple-scattering sphere (8 x 8 = 64).
const MULTI_DIRS: usize = 8;
const MULTI_STEPS: usize = 20;
/// Where in each step its sample sits (Hillaire's 0.3).
pub const SEGMENT: f32 = 0.3;
/// The eye's height above the ground for the sky, km (10 m).
pub const EYE_HEIGHT: f32 = 0.01;

/// A table of RGB texels (a spare fourth float each, as the card reads them), row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub width: usize,
    pub height: usize,
    pub texels: Vec<[f32; 4]>,
}

impl Lut {
    /// A `width` x `height` table whose texel at (u, v) in 0..=1 is `f(u, v)`,
    /// rows split over `threads` (the same texels for any count).
    pub fn build(width: usize, height: usize, threads: usize, f: impl Fn(f32, f32) -> [f32; 4] + Sync) -> Lut {
        let mut texels = vec![[0.0f32; 4]; width * height];
        // At least 8 rows a thread: a thread costs more than a few rows take.
        let rows_each = height.div_ceil(threads.min(height / 8).max(1));
        let (du, dv) = (1.0 / (width - 1) as f32, 1.0 / (height - 1) as f32);
        let fill = |k: usize, chunk: &mut [[f32; 4]]| {
            for (i, t) in chunk.iter_mut().enumerate() {
                let (x, y) = (i % width, k * rows_each + i / width);
                *t = f(x as f32 * du, y as f32 * dv);
            }
        };
        if rows_each >= height {
            fill(0, &mut texels);
        } else {
            std::thread::scope(|s| {
                for (k, chunk) in texels.chunks_mut(rows_each * width).enumerate() {
                    let fill = &fill;
                    s.spawn(move || fill(k, chunk));
                }
            });
        }
        Lut { width, height, texels }
    }

    /// The four texels around (u, v) (each clamped to 0..=1) blended by hand.
    #[inline(always)]
    pub fn sample(&self, u: f32, v: f32) -> Vec3 {
        let (at, tx, ty) = self.corner(u, v);
        let t = |i: usize| {
            let c = self.texels[i];
            Vec3::new(c[0], c[1], c[2])
        };
        let (a, b, c, d) = (t(at), t(at + 1), t(at + self.width), t(at + self.width + 1));
        let top = a + (b - a) * tx;
        let bottom = c + (d - c) * tx;
        top + (bottom - top) * ty
    }

    /// [`Lut::sample`] of the fourth channel, the same blend.
    #[inline(always)]
    pub fn sample_w(&self, u: f32, v: f32) -> f32 {
        let (at, tx, ty) = self.corner(u, v);
        let t = |i: usize| self.texels[i][3];
        let (a, b, c, d) = (t(at), t(at + 1), t(at + self.width), t(at + self.width + 1));
        let top = a + (b - a) * tx;
        let bottom = c + (d - c) * tx;
        top + (bottom - top) * ty
    }

    /// The first of the four texels around (u, v) and the blend weights.
    /// `max` then `min`, not `clamp`: a NaN coordinate reads the first texel instead of spreading.
    #[inline(always)]
    #[allow(clippy::manual_clamp)]
    fn corner(&self, u: f32, v: f32) -> (usize, f32, f32) {
        let (lx, ly) = ((self.width - 1) as f32, (self.height - 1) as f32);
        let fx = u.max(0.0).min(1.0) * lx;
        let fy = v.max(0.0).min(1.0) * ly;
        let x0 = fx.floor().min(lx - 1.0);
        let y0 = fy.floor().min(ly - 1.0);
        (y0 as usize * self.width + x0 as usize, fx - x0, fy - y0)
    }
}

/// A texel of three channels (the fourth 0).
pub fn rgb(c: Vec3) -> [f32; 4] {
    [c.x, c.y, c.z, 0.0]
}

/// The air at height `h` km: what scatters (Rayleigh per channel, Mie) and what dims.
pub struct Medium {
    pub rayleigh: Vec3,
    pub mie: f32,
    pub extinction: Vec3,
}

/// Per km in a per-megametre coefficient (the atmosphere's are written per Mm).
pub const PER_KM: f32 = 1e-3;

impl Medium {
    pub fn at(a: &Atmosphere, h: f32) -> Medium {
        let r = (-h / a.rayleigh_height).exp();
        let m = (-h / a.mie_height).exp();
        let ozone = (1.0 - (h - 25.0).abs() * (1.0 / 15.0)).max(0.0);
        let rayleigh = a.rayleigh * PER_KM * r;
        let mie = a.mie_scattering * PER_KM * m;
        let mie_ext = (a.mie_scattering * PER_KM + a.mie_absorption * PER_KM) * m;
        let extinction = rayleigh + Vec3::splat(mie_ext) + a.ozone * PER_KM * ozone;
        Medium { rayleigh, mie, extinction }
    }

    pub fn scattering(&self) -> Vec3 {
        self.rayleigh + Vec3::splat(self.mie)
    }
}

/// The planet's radius and the atmosphere's top, km.
pub fn radii(a: &Atmosphere) -> (f32, f32) {
    (a.planet_radius, a.planet_radius + a.height)
}

/// The eye's distance from the planet's centre, km.
pub fn eye_radius(a: &Atmosphere) -> f32 {
    a.planet_radius + EYE_HEIGHT
}

/// Distance from radius `r` along cosine `mu` to the sphere of radius `top` (inside it).
#[inline(always)]
pub fn to_top(r: f32, mu: f32, top: f32) -> f32 {
    (-r * mu + (r * r * (mu * mu - 1.0) + top * top).max(0.0).sqrt()).max(0.0)
}

/// Distance to the ground along cosine `mu` from radius `r`, if the ray meets it.
#[inline(always)]
pub fn to_ground(r: f32, mu: f32, bottom: f32) -> Option<f32> {
    let disc = r * r * (mu * mu - 1.0) + bottom * bottom;
    (mu < 0.0 && disc >= 0.0).then(|| (-r * mu - disc.sqrt()).max(0.0))
}

/// Whether a ray from radius `r` with cosine `mu` is in the planet's shadow (meets the ground).
#[inline(always)]
pub fn shadowed(r: f32, mu: f32, bottom: f32) -> bool {
    mu < 0.0 && r * r * (mu * mu - 1.0) + bottom * bottom >= 0.0
}

/// Light let through from radius `r` along cosine `mu` to the top (the ground ignored).
pub fn transmittance(a: &Atmosphere, r: f32, mu: f32) -> Vec3 {
    let (bottom, top) = radii(a);
    let t_max = to_top(r, mu, top);
    let dt = t_max / TRANSMITTANCE_STEPS as f32;
    let mut depth = Vec3::ZERO;
    for s in 0..TRANSMITTANCE_STEPS {
        let t = (s as f32 + 0.5) * dt;
        let rt = (r * r + t * t + 2.0 * r * t * mu).sqrt();
        depth += Medium::at(a, rt - bottom).extinction * dt;
    }
    Vec3::new((-depth.x).exp(), (-depth.y).exp(), (-depth.z).exp())
}

/// What the sunlight on the ground near the eye is times: zero once the sun is below the horizon.
pub fn sun_transmittance(a: &Atmosphere, sun_dir: Vec3) -> Vec3 {
    let r = eye_radius(a);
    if shadowed(r, sun_dir.y, a.planet_radius) {
        return Vec3::ZERO;
    }
    transmittance(a, r, sun_dir.y)
}

/// Bruneton's (u, v) of (r, mu) in the transmittance table.
#[inline(always)]
pub fn transmittance_uv(r: f32, mu: f32, (bottom, top): (f32, f32)) -> (f32, f32) {
    let h = (top * top - bottom * bottom).sqrt();
    let rho = (r * r - bottom * bottom).max(0.0).sqrt();
    let d = to_top(r, mu, top);
    let (d_min, d_max) = (top - r, rho + h);
    ((d - d_min) / (d_max - d_min).max(1e-6), rho / h)
}

/// The (r, mu) a transmittance texel at (u, v) stands for.
fn transmittance_ray(u: f32, v: f32, (bottom, top): (f32, f32)) -> (f32, f32) {
    let h = (top * top - bottom * bottom).sqrt();
    let rho = h * v;
    let r = (rho * rho + bottom * bottom).sqrt();
    let (d_min, d_max) = (top - r, rho + h);
    let d = d_min + u * (d_max - d_min);
    let mu = if d == 0.0 { 1.0 } else { ((h * h - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0) };
    (r, mu)
}

/// The tables that depend only on the medium.
#[derive(Clone, Debug, PartialEq)]
pub struct Tables {
    pub transmittance: Lut,
    pub multi: Lut,
    /// What they were built from ([`Atmosphere::medium_key`]).
    pub key: [f32; 15],
}

impl Tables {
    pub fn build(a: &Atmosphere, threads: usize) -> Tables {
        let radii = radii(a);
        let (w, h) = TRANSMITTANCE;
        let transmittance = Lut::build(w, h, threads, |u, v| {
            let (r, mu) = transmittance_ray(u, v, radii);
            rgb(transmittance(a, r, mu))
        });
        let mut tables =
            Tables { transmittance, multi: Lut { width: 0, height: 0, texels: Vec::new() }, key: a.medium_key() };
        let multi = Lut::build(MULTI, MULTI, threads, |u, v| rgb(multi_texel(a, &tables, u * 2.0 - 1.0, v)));
        tables.multi = multi;
        tables
    }

    /// Light let through from (r, mu) to the top, from the table.
    #[inline(always)]
    pub fn sun(&self, r: f32, mu: f32, radii: (f32, f32)) -> Vec3 {
        let (u, v) = transmittance_uv(r, mu, radii);
        self.transmittance.sample(u, v)
    }

    /// The isotropic multiple-scattering radiance at (r, sun cosine), from the table.
    #[inline(always)]
    pub fn multi(&self, r: f32, mu_s: f32, (bottom, top): (f32, f32)) -> Vec3 {
        self.multi.sample(mu_s * 0.5 + 0.5, (r - bottom) / (top - bottom))
    }
}

/// One ray's march: what reaches the eye per unit sunlight and (for the
/// multiple-scattering table) f_ms, the share scattered once more.
pub struct March {
    pub light: Vec3,
    pub f_ms: Vec3,
    /// For a ray that ends on the ground, the air's transmittance to it (gray: the channels' mean); else 0.
    pub ground: f32,
}

/// How a march weighs the sun's light.
#[derive(Clone, Copy)]
pub enum Phase {
    /// The same every way (the multiple-scattering table; no multiple-scattering term).
    Isotropic,
    /// Rayleigh and Cornette-Shanks Mie at the ray's cosine to the sun, plus multiple scattering.
    View,
}

/// Rayleigh's phase at cosine `c`.
#[inline(always)]
pub fn rayleigh_phase(c: f32) -> f32 {
    3.0 / (16.0 * PI) * (1.0 + c * c)
}

/// Cornette-Shanks' phase at cosine `c` with anisotropy `g`.
#[inline(always)]
pub fn mie_phase(g: f32, c: f32) -> f32 {
    let k = 3.0 / (8.0 * PI) * (1.0 - g * g) / (2.0 + g * g);
    let d = (1.0 + g * g - 2.0 * g * c).max(1e-6);
    k * (1.0 + c * c) / (d * d.sqrt())
}

/// Marches from radius `r` along cosine `mu` (sun cosine `mu_s`, cosine
/// `nu` between ray and sun) to the top or the ground, `steps` steps
/// (`squared`: crowded near the eye, as the sky view's are), adding the lit
/// ground's light where it ends on it.
#[allow(clippy::too_many_arguments)]
pub fn march(
    a: &Atmosphere,
    tables: &Tables,
    (r, mu, mu_s, nu): (f32, f32, f32, f32),
    steps: usize,
    squared: bool,
    phase: Phase,
) -> March {
    let radii = radii(a);
    let (bottom, top) = radii;
    let ground = to_ground(r, mu, bottom);
    let t_max = ground.unwrap_or_else(|| to_top(r, mu, top));
    let (mut light, mut f_ms, mut through) = (Vec3::ZERO, Vec3::ZERO, Vec3::ONE);
    let phases = match phase {
        Phase::Isotropic => None,
        Phase::View => Some((rayleigh_phase(nu), mie_phase(a.mie_g, nu))),
    };
    let n = steps as f32;
    for s in 0..steps {
        let (t0, t1) = if squared {
            let (a0, a1) = (s as f32 / n, (s as f32 + 1.0) / n);
            (a0 * a0 * t_max, a1 * a1 * t_max)
        } else {
            (s as f32 / n * t_max, (s as f32 + 1.0) / n * t_max)
        };
        let t = t0 + (t1 - t0) * SEGMENT;
        let dt = t1 - t0;
        let rt = (r * r + t * t + 2.0 * r * t * mu).sqrt().max(bottom);
        let mu_t = ((r * mu_s + t * nu) / rt).clamp(-1.0, 1.0);
        let m = Medium::at(a, rt - bottom);
        let scattering = m.scattering();
        let ext = m.extinction.max(Vec3::splat(1e-7));
        let step_t = Vec3::new((-ext.x * dt).exp(), (-ext.y * dt).exp(), (-ext.z * dt).exp());
        let sun = if shadowed(rt, mu_t, bottom) { Vec3::ZERO } else { tables.sun(rt, mu_t, radii) };
        let source = match phases {
            None => sun * scattering * (1.0 / (4.0 * PI)),
            Some((pr, pm)) => {
                sun * (m.rayleigh * pr + Vec3::splat(m.mie * pm)) + tables.multi(rt, mu_t, radii) * scattering
            }
        };
        let share = (Vec3::ONE - step_t) * Vec3::new(1.0 / ext.x, 1.0 / ext.y, 1.0 / ext.z);
        light += through * source * share;
        f_ms += through * scattering * share;
        through = through * step_t;
    }
    if let Some(t) = ground {
        // The lit ground where the ray ends, through the air in front of it.
        let mu_g = ((r * mu_s + t * nu) / bottom).clamp(-1.0, 1.0);
        let sun = tables.sun(bottom, mu_g, radii) * mu_g.max(0.0);
        light += through * sun * a.ground_albedo * (1.0 / PI);
    }
    let ground = if ground.is_some() { (through.x + through.y + through.z) * (1.0 / 3.0) } else { 0.0 };
    March { light, f_ms, ground }
}

/// A multiple-scattering texel: sun cosine `mu_s`, height share `v`.
fn multi_texel(a: &Atmosphere, tables: &Tables, mu_s: f32, v: f32) -> Vec3 {
    let (bottom, top) = radii(a);
    let r = (bottom + v * (top - bottom)).clamp(bottom + 1e-3, top - 1e-3);
    let sin_s = (1.0 - mu_s * mu_s).max(0.0).sqrt();
    let (mut l2, mut f_ms) = (Vec3::ZERO, Vec3::ZERO);
    for i in 0..MULTI_DIRS {
        for j in 0..MULTI_DIRS {
            let theta = 2.0 * PI * (i as f32 + 0.5) / MULTI_DIRS as f32;
            let mu = 1.0 - 2.0 * (j as f32 + 0.5) / MULTI_DIRS as f32;
            let sin = (1.0 - mu * mu).max(0.0).sqrt();
            let nu = sin_s * sin * theta.cos() + mu_s * mu;
            let m = march(a, tables, (r, mu, mu_s, nu), MULTI_STEPS, false, Phase::Isotropic);
            l2 += m.light;
            f_ms += m.f_ms;
        }
    }
    let count = (MULTI_DIRS * MULTI_DIRS) as f32;
    let (l2, f_ms) = (l2 * (1.0 / count), f_ms * (1.0 / count));
    let inv = |x: f32| 1.0 / (1.0 - x).max(1e-3);
    l2 * Vec3::new(inv(f_ms.x), inv(f_ms.y), inv(f_ms.z))
}
