//! The light surfaces get from the sky and the ground (everything but the
//! sun's own beam, which `shading` adds as a light).
//!
//! - **Diffuse:** the sky ([`sky::haze_color4`] over the whole sphere: the
//!   gradient, the glow around the sun and the ground below the horizon)
//!   projected once onto nine spherical harmonics ([`SkyLight::of`]) and
//!   turned into irradiance with the cosine lobe's band factors (Ramamoorthi
//!   and Hanrahan 2001: about 1% error for a matte surface). A pixel then
//!   needs only a quadratic in its normal ([`SkyLight::irradiance4`]): the
//!   same multiplies and adds on the card, which gets the nine coefficients
//!   from the CPU. Worked out again only when the sky changes (`key`).
//! - **Specular:** [`specular_sky4`]: the sky along the reflected direction,
//!   bent toward the normal and blended toward the irradiance as roughness
//!   grows (a rough surface reflects a blurred sky; this blend is our
//!   inference, not from a source), weighted in `shading` by the split-sum
//!   table (`brdf::dfg`). The sun's disc is left out: the sun's highlight is
//!   its reflection.
//!
//! The physical sky (`sky-model physical`, `sky_view.rs`) lives here too, in
//! [`SkyLight::physical`], since everything that reads the sky already has
//! this. Its tables are built only when their inputs change: transmittance
//! and multiple scattering when the medium does, the views when the sun's
//! height (rounded, `sky_view::view_sun`) or Mie's g does; a sun that only
//! turns round projects the light again (cheap), and one that changes color
//! or brightness only rescales it. [`SkyLight::update`] (both renderers) keeps the small
//! [`AMBIENT_VIEW`] the harmonics come from, so both get the same sky light;
//! [`SkyLight::update_drawn`] (the CPU renderer) also the drawn [`VIEW`].
//! The physical sky's harmonics are divided by [`AMBIENT_FILL`], so the
//! default `ambient-brightness 1` lights with the sky's true light.

use super::aerial::{build_aerial, AERIAL, AERIAL_COARSE};
use super::atmosphere::Tables;
use super::lanes::{Vec3x4, F4};
use super::sky;
use super::sky_view::{build_view, view_sun, PhysicalSky, AMBIENT_VIEW, VIEW};
use crate::math::Vec3;
use crate::scene::{Environment, AMBIENT_FILL};
use std::sync::Arc;

/// Steps from pole to pole and around when projecting the gradient sky.
const GRID: (usize, usize) = (48, 96);
/// The same for the physical sky, whose light is projected again whenever the sun moves.
const PHYSICAL_GRID: (usize, usize) = (16, 32);

/// The sky's light as nine coefficients per channel, already turned into
/// "irradiance over π": evaluated at a normal it is what a white matte
/// surface facing that way sends back.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyLight {
    /// Order: 1, y, z, x, xy, yz, 3z² - 1, xz, x² - y² (each times its basis constant and band factor).
    pub sh: [Vec3; 9],
    /// What it was worked out from ([`key`]).
    key: [f32; 15],
    /// The physical sky, while the scene draws it.
    pub physical: Option<PhysicalSky>,
    /// The physical sky's harmonics for a white sun of brightness 1.
    unit_sh: [Vec3; 9],
    /// How many times each physical table was built.
    pub builds: Builds,
    /// The physical sky's tables while the gradient is drawn, so switching back costs nothing.
    parked: Option<PhysicalSky>,
}

/// Counts of table builds (tests hold the rebuild rules to them).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Builds {
    /// Transmittance and multiple scattering (together).
    pub tables: u32,
    pub ambient: u32,
    pub view: u32,
    pub aerial: u32,
    pub aerial_coarse: u32,
}

impl SkyLight {
    /// No light, and worked out from no sky (the first `update` fills it).
    pub const NONE: SkyLight = SkyLight {
        sh: [Vec3::ZERO; 9],
        key: [f32::NAN; 15],
        physical: None,
        unit_sh: [Vec3::ZERO; 9],
        builds: Builds { tables: 0, ambient: 0, view: 0, aerial: 0, aerial_coarse: 0 },
        parked: None,
    };
}

impl Default for SkyLight {
    fn default() -> Self {
        SkyLight::NONE
    }
}

/// What the sky's light depends on (the sun's place and color, the sky's colors).
fn key(env: &Environment) -> [f32; 15] {
    let v = [env.sun_dir, env.sun_color, env.zenith, env.horizon, env.ground_bounce];
    std::array::from_fn(|i| {
        let c = v[i / 3];
        [c.x, c.y, c.z][i % 3]
    })
}

/// The nine real spherical harmonics' basis constants, in [`SkyLight::sh`] order.
pub(crate) const BASIS: [f64; 9] =
    [0.282_095, 0.488_603, 0.488_603, 0.488_603, 1.092_548, 1.092_548, 0.315_392, 1.092_548, 0.546_274];
/// The cosine lobe's band factors over π: 1, 2/3, 1/4.
pub(crate) const BAND: [f64; 9] = [1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];

/// The nine polynomials of a unit direction, in [`SkyLight::sh`] order (bounce light's probes use them too).
pub(crate) fn basis(d: [f64; 3]) -> [f64; 9] {
    let [x, y, z] = d;
    [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y]
}

/// Whether two lists of numbers are the same bits.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

impl SkyLight {
    /// The sky of `env`, projected (the gradient's: about 0.2 ms).
    pub fn of(env: &Environment) -> SkyLight {
        let mut light = SkyLight::NONE;
        light.update(env);
        light
    }

    /// Brings it up to date with `env`'s sky; does nothing when that is unchanged.
    pub fn update(&mut self, env: &Environment) {
        if env.atmosphere.physical {
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
            return self.update_physical(env, threads, false);
        }
        let k = key(env);
        let left = self.physical.take().map(|p| self.parked = Some(p)).is_some();
        if left || !same(&k, &self.key) {
            self.sh = project(GRID, |d| sky::haze_color4(env, d));
            self.key = k;
        }
    }

    /// [`SkyLight::update`], and the physical sky's drawn view too (the CPU
    /// renderer's: the card marches its own), on `threads` threads.
    pub fn update_drawn(&mut self, env: &Environment, threads: usize) {
        match env.atmosphere.physical {
            true => self.update_physical(env, threads, true),
            false => self.update(env),
        }
    }

    fn update_physical(&mut self, env: &Environment, threads: usize, drawn: bool) {
        let a = env.atmosphere;
        self.key = [f32::NAN; 15];
        let old = self.physical.take().or_else(|| self.parked.take());
        let tables = match &old {
            Some(p) if same(&p.tables.key, &a.medium_key()) => p.tables.clone(),
            _ => {
                self.builds.tables += 1;
                Arc::new(Tables::build(&a, threads))
            }
        };
        let (sun_dir, sun_mu) = (env.sun_dir, view_sun(env.sun_dir));
        let sun_moved = !old
            .as_ref()
            .is_some_and(|p| same(&[p.sun_dir.x, p.sun_dir.y, p.sun_dir.z], &[sun_dir.x, sun_dir.y, sun_dir.z]));
        let kept = old
            .filter(|p| Arc::ptr_eq(&p.tables, &tables) && same(&[p.sun_mu, p.atmosphere.mie_g], &[sun_mu, a.mie_g]));
        let fresh = kept.is_none();
        let ambient = match &kept {
            Some(p) => p.ambient.clone(),
            None => {
                self.builds.ambient += 1;
                // Tens of microseconds of work: starting threads would cost more (and far more on a busy machine).
                Arc::new(build_view(&a, &tables, sun_mu, AMBIENT_VIEW, 1))
            }
        };
        let white = Vec3::ONE * (1.0 / AMBIENT_FILL);
        let mut unit = PhysicalSky {
            atmosphere: a,
            sun_dir,
            sun_mu,
            tables: tables.clone(),
            ambient: ambient.clone(),
            view: None,
            aerial: None,
            aerial_coarse: None,
            ground_sky: kept.as_ref().map_or(Vec3::ZERO, |p| p.ground_sky),
        };
        if fresh {
            // The ground's light from the sky: the sky without it, its irradiance straight up.
            let haze = |d: Vec3x4| Vec3x4::new(std::array::from_fn(|i| unit.haze_unit(d.lane(i)) * white));
            let up = irradiance_up(&project(PHYSICAL_GRID, haze));
            unit.ground_sky = a.ground_albedo * up * AMBIENT_FILL;
        }
        if fresh || sun_moved {
            // The light turns with the sun's azimuth: projected again (cheap) whenever the sun moves.
            let haze = |d: Vec3x4| Vec3x4::new(std::array::from_fn(|i| unit.haze_unit(d.lane(i)) * white));
            self.unit_sh = project(PHYSICAL_GRID, haze);
        }
        let ground_sky = unit.ground_sky;
        // The aerial table goes with the drawn view (the same inputs), and only while a scale uses it.
        let kept_coarse = kept.as_ref().and_then(|p| p.aerial_coarse.clone());
        let aerial_coarse = match (a.aerial_scale > 0.0, kept_coarse) {
            (false, _) => None,
            (true, Some(t)) => Some(t),
            (true, None) => {
                self.builds.aerial_coarse += 1;
                // About as much work as the light's table: one thread, as there.
                Some(Arc::new(build_aerial(&a, &tables, sun_mu, AERIAL_COARSE, 1)))
            }
        };
        let kept_aerial = kept.as_ref().and_then(|p| p.aerial.clone());
        let aerial = match (drawn && a.aerial_scale > 0.0, kept_aerial) {
            (false, _) => None,
            (true, Some(t)) => Some(t),
            (true, None) => {
                self.builds.aerial += 1;
                Some(Arc::new(build_aerial(&a, &tables, sun_mu, AERIAL, threads)))
            }
        };
        let view = match (drawn, kept.and_then(|p| p.view)) {
            (false, _) => None,
            (true, Some(v)) => Some(v),
            (true, None) => {
                self.builds.view += 1;
                Some(Arc::new(build_view(&a, &tables, sun_mu, VIEW, threads)))
            }
        };
        let physical =
            PhysicalSky { atmosphere: a, sun_dir, sun_mu, tables, ambient, view, aerial, aerial_coarse, ground_sky };
        let scale = physical.scale();
        self.sh = self.unit_sh.map(|c| c * scale);
        self.physical = Some(physical);
    }
}

/// Harmonics `sh` evaluated straight up ([`SkyLight::irradiance4`]'s sum at (0, 1, 0)).
fn irradiance_up(sh: &[Vec3; 9]) -> Vec3 {
    (sh[0] + sh[1] - sh[6] - sh[8]).max(Vec3::ZERO)
}

/// The sky `sky` (four unit directions at a time) projected onto the nine harmonics.
fn project((rings, segments): (usize, usize), color: impl Fn(Vec3x4) -> Vec3x4) -> [Vec3; 9] {
    {
        let mut sums = [[0.0f64; 3]; 9];
        let mut dirs: Vec<([f64; 3], f64)> = Vec::with_capacity(rings * segments);
        for i in 0..rings {
            let theta = (i as f64 + 0.5) / rings as f64 * std::f64::consts::PI;
            let weight =
                theta.sin() * (std::f64::consts::PI / rings as f64) * (std::f64::consts::TAU / segments as f64);
            for j in 0..segments {
                let phi = (j as f64 + 0.5) / segments as f64 * std::f64::consts::TAU;
                dirs.push(([theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()], weight));
            }
        }
        for quad in dirs.chunks(4) {
            let d: [Vec3; 4] = std::array::from_fn(|k| {
                let (p, _) = quad[k % quad.len()];
                Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
            });
            let colors = color(Vec3x4::new(d));
            for (k, &(p, w)) in quad.iter().enumerate() {
                let c = colors.lane(k);
                for (s, b) in sums.iter_mut().zip(basis(p)) {
                    s[0] += c.x as f64 * b * w;
                    s[1] += c.y as f64 * b * w;
                    s[2] += c.z as f64 * b * w;
                }
            }
        }
        std::array::from_fn(|i| {
            // Projection times the basis constant twice (once to project, once
            // to evaluate) and the band factor: evaluation is then the bare polynomial.
            let k = BASIS[i] * BASIS[i] * BAND[i];
            Vec3::new((sums[i][0] * k) as f32, (sums[i][1] * k) as f32, (sums[i][2] * k) as f32)
        })
    }
}

impl SkyLight {
    /// Irradiance over π at four unit normals, never below zero. `shaders.hlsl`'s
    /// `sky_irradiance` is the same sum in the same order.
    #[inline(always)]
    pub fn irradiance4(&self, n: Vec3x4) -> Vec3x4 {
        let (x, y, z) = (n.x, n.y, n.z);
        let s = |i: usize| Vec3x4::splat(self.sh[i]);
        let e = s(0)
            + s(1) * y
            + s(2) * z
            + s(3) * x
            + s(4) * (x * y)
            + s(5) * (y * z)
            + s(6) * (F4::splat(3.0) * z * z - F4::splat(1.0))
            + s(7) * (x * z)
            + s(8) * (x * x - y * y);
        let zero = F4::splat(0.0);
        Vec3x4 { x: e.x.max(zero), y: e.y.max(zero), z: e.z.max(zero) }
    }

    /// [`SkyLight::irradiance4`] for one normal (the same operations).
    #[cfg(test)]
    pub fn irradiance(&self, n: Vec3) -> Vec3 {
        self.irradiance4(Vec3x4::splat(n)).lane(0)
    }
}

/// The sky a surface with unit normal `n`, unit view `v` and `α` (squared
/// perceptual roughness) reflects: along the mirrored view bent toward the
/// normal by `α`, from the sharp sky (smooth) to the irradiance (rough).
/// Also returns the unbent mirrored direction (for the horizon fade).
#[inline(always)]
pub fn specular_sky4(env: &Environment, light: &SkyLight, n: Vec3x4, v: Vec3x4, a: F4) -> (Vec3x4, Vec3x4) {
    // Vec3::reflect: d - n * (2 * d.dot(n)), with d = -v.
    let d = -v;
    let r = d - n * (F4::splat(2.0) * d.dot(n));
    let bent = r.lerp(n, a).normalize();
    let sharp = sky::haze4(env, light, bent);
    let blurred = light.irradiance4(bent);
    (sharp.lerp(blurred, a), r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_sky_lights_every_way_alike() {
        // One color all round (no sun glow, same above and below): a matte
        // surface sends back that color whichever way it faces.
        let c = Vec3::new(0.3, 0.5, 0.8);
        let env = Environment { zenith: c, horizon: c, ground_bounce: c, sun_color: Vec3::ZERO, ..Default::default() };
        let light = SkyLight::of(&env);
        for n in [Vec3::UP, -Vec3::UP, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.3, -0.5, 0.81).normalize()] {
            let e = light.irradiance(n);
            assert!((e - c).length() < 0.003, "{n:?}: {e:?}");
        }
    }

    #[test]
    fn the_sky_lights_from_above_and_the_ground_from_below() {
        let env = Environment { sun_color: Vec3::ZERO, ..Default::default() };
        let light = SkyLight::of(&env);
        let (up, down) = (light.irradiance(Vec3::UP), light.irradiance(-Vec3::UP));
        assert!(up.z > down.z && up.z > up.x, "blue from above: {up:?} {down:?}");
        assert!(down.x > down.z, "the warm ground from below: {down:?}");
        // The ground's own color straight down, within the band limit's error.
        assert!((down - env.ground_bounce).length() < 0.06, "{down:?}");
    }

    #[test]
    fn it_is_worked_out_again_only_when_the_sky_changes() {
        let mut env = Environment::default();
        let mut light = SkyLight::default();
        light.update(&env);
        let first = light.clone();
        env.step += 7;
        env.fog_density = 0.5;
        light.update(&env);
        assert_eq!(light, first, "steps and fog leave the sky's light alone");
        env.zenith = Vec3::new(1.0, 0.0, 0.0);
        light.update(&env);
        assert!(light.sh[0] != first.sh[0]);
        assert_eq!(SkyLight::of(&env), SkyLight::of(&env), "the same bits every time");
    }

    #[test]
    fn a_rough_surface_reflects_the_blurred_sky_and_a_smooth_one_the_sky() {
        let env = Environment::default();
        let light = SkyLight::of(&env);
        let n = Vec3x4::splat(Vec3::UP);
        let v = Vec3x4::splat(Vec3::new(0.0, 0.6, 0.8));
        let (smooth, r) = specular_sky4(&env, &light, n, v, F4::splat(0.0));
        assert!((r.lane(0) - Vec3::new(0.0, 0.6, -0.8)).length() < 1e-6);
        let sky = sky::haze_color4(&env, r).lane(0);
        assert!((smooth.lane(0) - sky).length() < 1e-6);
        let (rough, _) = specular_sky4(&env, &light, n, v, F4::splat(1.0));
        assert!((rough.lane(0) - light.irradiance(Vec3::UP)).length() < 1e-6);
    }
}
