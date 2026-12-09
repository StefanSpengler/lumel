//! The physical sky as the eye sees it (Hillaire 2020, section 5.3): the
//! sky-view table, marched for one sun height from the eye 10 m above the
//! ground, and read for any view direction; the sun's disc on top.
//!
//! The table's columns go by the view's azimuth from the sun's, u = sin(Δ/2)
//! (the sky is the same either side of the sun's plane, so 0 to 180
//! degrees); its rows by elevation e, v = (1 - sqrt(e / 90°)) / 2 above the
//! horizon and (1 + sqrt(-e / 90°)) / 2 below: rows crowd at the horizon,
//! where the sky changes fastest, and an odd row count puts one row exactly
//! on it, so the horizon has no seam. Only the sun's height matters: a sun
//! that only turns round keeps the table. Below the horizon a ray ends on
//! the ground, lit by the sun through the air, so reflections and the sky's
//! light from below see lit ground (no `ground-color` here). The ground's
//! light from the sky itself is added when the table is read: a texel's
//! fourth channel is the air's transmittance to the ground (0 for a ray
//! that meets none) and [`PhysicalSky::ground_sky`] the ground's light
//! from the sky (albedo times the sky's irradiance over π, from the
//! harmonics of the same sky without it), so the distant ground is never
//! darker than the sky lights it, at twilight too.
//!
//! Elevation is `FRAC_PI_2 - acos_fast(y)`, a polynomial exact at the
//! horizon and the zenith, the same operations as `shaders.hlsl`'s
//! `sky_view_uv`. Both renderers march the same table: the CPU here, the
//! card in `cs_sky_view` from the very transmittance and multiple-scattering
//! texels the CPU built.
//!
//! Sizes: [`VIEW`] (drawn) and [`AMBIENT_VIEW`] (the sky's light, projected
//! to harmonics by `ambient`); see `ambient.rs` for when each is built.

use super::atmosphere::{eye_radius, march, radii, shadowed, Lut, Phase, Tables};
use crate::math::Vec3;
use crate::scene::Atmosphere;
use std::f32::consts::FRAC_PI_2;

/// The drawn table: (azimuth, elevation) texels, and steps per ray (crowded near the eye).
/// Chosen by `view_size_study` against 384x217 at 40 steps, in 8-bit levels
/// after exposure: 128x73 at 30 steps is never off by more than 2 and almost
/// never by more than 1 (0.02%), for two thirds of the work of 192x109 at 20
/// steps (worst 2, 2.7% off by more than 1); the steps matter more than the
/// texels, and 96x55 loses the sun's glow (worst 12).
pub const VIEW: (usize, usize, usize) = (128, 73, 30);
/// The table the sky's light is projected from: the light is smooth, so small and coarse.
pub const AMBIENT_VIEW: (usize, usize, usize) = (32, 17, 10);
/// The disc's soft edge, radians (0.1 degrees: about a pixel at a 60 degree view on 720 rows).
pub const DISC_EDGE: f32 = 0.001_745;

/// acos(x) to within 1.4e-4 radians (Abramowitz and Stegun 4.4.45 with its
/// constant set to π/2, so it is exact at 0 and ±1).
#[inline(always)]
pub fn acos_fast(x: f32) -> f32 {
    let a = x.abs();
    let r = (1.0 - a).max(0.0).sqrt() * (FRAC_PI_2 + a * (-0.212_114_4 + a * (0.074_261 - 0.018_729_3 * a)));
    if x < 0.0 {
        std::f32::consts::PI - r
    } else {
        r
    }
}

/// The (u, v) in the sky-view table of unit view direction `dir` with the sun along `sun`.
#[inline(always)]
pub fn view_uv(dir: Vec3, sun: Vec3) -> (f32, f32) {
    let e = FRAC_PI_2 - acos_fast(dir.y.clamp(-1.0, 1.0));
    let k = (e.abs() * (1.0 / FRAC_PI_2)).sqrt();
    let v = if e >= 0.0 { 0.5 - 0.5 * k } else { 0.5 + 0.5 * k };
    let along = dir.x * sun.x + dir.z * sun.z;
    let lengths = ((dir.x * dir.x + dir.z * dir.z) * (sun.x * sun.x + sun.z * sun.z)).sqrt();
    let c = if lengths > 1e-12 { (along / lengths).clamp(-1.0, 1.0) } else { 1.0 };
    ((0.5 - 0.5 * c).max(0.0).sqrt(), v)
}

/// The sun's height the views are marched for: its sine, the height
/// rounded to [`SUN_STEP`] degrees (a pure function of the sun, so the same
/// sun always gets the same sky; a moving sun builds a view about every
/// [`SUN_STEP`] it climbs, and a sun that only turns round, none).
pub fn view_sun(sun_dir: Vec3) -> f32 {
    let height = (sun_dir.y as f64).clamp(-1.0, 1.0).asin().to_degrees();
    ((height / SUN_STEP as f64).round() * SUN_STEP as f64).to_radians().sin() as f32
}

/// Degrees of sun height per view build (the sky's colors change far less in one).
pub const SUN_STEP: f32 = 0.05;

/// The sky-view table for a sun whose height has sine `mu_s`, (width,
/// height, steps per ray) `size`, for a white sun of brightness 1.
pub fn build_view(a: &Atmosphere, tables: &Tables, mu_s: f32, size: (usize, usize, usize), threads: usize) -> Lut {
    let r = eye_radius(a);
    let mu_s = mu_s.clamp(-1.0, 1.0);
    let sin_s = (1.0 - mu_s * mu_s).max(0.0).sqrt();
    let steps = size.2;
    Lut::build(size.0, size.1, threads, |u, v| {
        let side = 1.0 - 2.0 * v;
        let e = side * side.abs() * FRAC_PI_2;
        let (mu, cos_e) = (e.sin(), e.cos());
        let c = 1.0 - 2.0 * u * u;
        let nu = cos_e * c * sin_s + mu * mu_s;
        let m = march(a, tables, (r, mu, mu_s, nu), steps, true, Phase::View);
        [m.light.x, m.light.y, m.light.z, m.ground]
    })
}

/// The physical sky of one sun and atmosphere: its tables, and the views built from them.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysicalSky {
    pub atmosphere: Atmosphere,
    /// The sun now (its azimuth turns the views, its disc is drawn there).
    pub sun_dir: Vec3,
    /// The sine of the sun height the views were marched for ([`view_sun`]).
    pub sun_mu: f32,
    pub tables: std::sync::Arc<Tables>,
    /// [`AMBIENT_VIEW`], for the sky's light.
    pub ambient: std::sync::Arc<Lut>,
    /// [`VIEW`], drawn by the CPU renderer (the card marches its own).
    pub view: Option<std::sync::Arc<Lut>>,
    /// The aerial-perspective table (`aerial.rs`), built with `view` while `aerial-scale` is above 0.
    pub aerial: Option<std::sync::Arc<super::aerial::Aerial>>,
    /// The particles' small aerial table ([`super::aerial::AERIAL_COARSE`]),
    /// built for both renderers while `aerial-scale` is above 0.
    pub aerial_coarse: Option<std::sync::Arc<super::aerial::Aerial>>,
    /// The ground's light from the sky per unit sun (albedo times the sky's
    /// irradiance over π), added where a view ray meets the ground.
    pub ground_sky: Vec3,
}

impl PhysicalSky {
    /// What the sky's color is times: the sun above the air and the sky's brightness.
    pub fn scale(&self) -> Vec3 {
        self.atmosphere.sun * self.atmosphere.brightness
    }

    /// The sky along unit `dir` without the disc (what fog fades into and mirrors show).
    #[inline(always)]
    pub fn haze(&self, dir: Vec3) -> Vec3 {
        self.haze_unit(dir) * self.scale()
    }

    /// [`PhysicalSky::haze`] for a white sun of brightness 1 and the sky's
    /// brightness 1: the drawn view if built, else the ambient one.
    #[inline(always)]
    pub fn haze_unit(&self, dir: Vec3) -> Vec3 {
        self.haze_in(self.view.as_deref().unwrap_or(&self.ambient), dir)
    }

    /// [`PhysicalSky::haze`] from the small sky-light table, the same on both
    /// renderers (the card colours particles on the processor, where only it is built).
    pub fn haze_coarse(&self, dir: Vec3) -> Vec3 {
        self.haze_in(&self.ambient, dir) * self.scale()
    }

    #[inline(always)]
    fn haze_in(&self, lut: &Lut, dir: Vec3) -> Vec3 {
        let (u, v) = view_uv(dir, self.sun_dir);
        let air = lut.sample(u, v);
        if v <= 0.5 {
            return air; // above the horizon row no ray meets the ground
        }
        air + self.ground_sky * lut.sample_w(u, v)
    }

    /// The sky along unit `dir` with the sun's disc, dimmed and reddened by the air before it.
    pub fn sky(&self, dir: Vec3) -> Vec3 {
        self.haze(dir) + self.disc(dir) * self.atmosphere.sun
    }

    /// The disc along `dir` per unit sun: full inside its radius, fading
    /// over [`DISC_EDGE`], darker toward its rim, gone below the ground.
    pub fn disc(&self, dir: Vec3) -> Vec3 {
        let a = &self.atmosphere;
        let radius = a.sun_size.max(0.0) * (0.5 * std::f32::consts::PI / 180.0);
        let theta = (dir - self.sun_dir).length();
        let fade = ((radius + DISC_EDGE - theta) * (1.0 / DISC_EDGE)).clamp(0.0, 1.0);
        let r = eye_radius(a);
        if fade <= 0.0 || radius <= 0.0 || shadowed(r, dir.y, a.planet_radius) {
            return Vec3::ZERO;
        }
        let q = (theta / radius).min(1.0);
        let limb = 1.0 - 0.6 * (1.0 - (1.0 - q * q).sqrt());
        self.tables.sun(r, dir.y, radii(a)) * (fade * limb * a.disc_brightness)
    }
}
