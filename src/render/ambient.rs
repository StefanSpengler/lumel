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

use super::lanes::{Vec3x4, F4};
use super::sky;
use crate::math::Vec3;
use crate::scene::Environment;

/// Steps from pole to pole and around when projecting the sky.
const RINGS: usize = 48;
const SEGMENTS: usize = 96;

/// The sky's light as nine coefficients per channel, already turned into
/// "irradiance over π": evaluated at a normal it is what a white matte
/// surface facing that way sends back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyLight {
    /// Order: 1, y, z, x, xy, yz, 3z² - 1, xz, x² - y² (each times its basis constant and band factor).
    pub sh: [Vec3; 9],
    /// What it was worked out from ([`key`]).
    key: [f32; 15],
}

impl SkyLight {
    /// No light, and worked out from no sky (the first `update` fills it).
    pub const NONE: SkyLight = SkyLight { sh: [Vec3::ZERO; 9], key: [f32::NAN; 15] };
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
const BASIS: [f64; 9] =
    [0.282_095, 0.488_603, 0.488_603, 0.488_603, 1.092_548, 1.092_548, 0.315_392, 1.092_548, 0.546_274];
/// The cosine lobe's band factors over π: 1, 2/3, 1/4.
const BAND: [f64; 9] = [1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];

fn basis(d: [f64; 3]) -> [f64; 9] {
    let [x, y, z] = d;
    [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y]
}

impl SkyLight {
    /// The sky of `env`, projected (about 0.2 ms).
    pub fn of(env: &Environment) -> SkyLight {
        let mut sums = [[0.0f64; 3]; 9];
        let mut dirs: Vec<([f64; 3], f64)> = Vec::with_capacity(RINGS * SEGMENTS);
        for i in 0..RINGS {
            let theta = (i as f64 + 0.5) / RINGS as f64 * std::f64::consts::PI;
            let weight =
                theta.sin() * (std::f64::consts::PI / RINGS as f64) * (std::f64::consts::TAU / SEGMENTS as f64);
            for j in 0..SEGMENTS {
                let phi = (j as f64 + 0.5) / SEGMENTS as f64 * std::f64::consts::TAU;
                dirs.push(([theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()], weight));
            }
        }
        for quad in dirs.chunks(4) {
            let d: [Vec3; 4] = std::array::from_fn(|k| {
                let (p, _) = quad[k % quad.len()];
                Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
            });
            let sky = sky::haze_color4(env, Vec3x4::new(d));
            for (k, &(p, w)) in quad.iter().enumerate() {
                let c = sky.lane(k);
                for (s, b) in sums.iter_mut().zip(basis(p)) {
                    s[0] += c.x as f64 * b * w;
                    s[1] += c.y as f64 * b * w;
                    s[2] += c.z as f64 * b * w;
                }
            }
        }
        let sh = std::array::from_fn(|i| {
            // Projection times the basis constant twice (once to project, once
            // to evaluate) and the band factor: evaluation is then the bare polynomial.
            let k = BASIS[i] * BASIS[i] * BAND[i];
            Vec3::new((sums[i][0] * k) as f32, (sums[i][1] * k) as f32, (sums[i][2] * k) as f32)
        });
        SkyLight { sh, key: key(env) }
    }

    /// Brings it up to date with `env`'s sky; does nothing when that is unchanged.
    pub fn update(&mut self, env: &Environment) {
        let k = key(env);
        if k.iter().zip(&self.key).any(|(a, b)| a.to_bits() != b.to_bits()) {
            *self = SkyLight::of(env);
        }
    }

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
    let sharp = sky::haze_color4(env, bent);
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
        let first = light;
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
