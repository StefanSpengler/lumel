//! The fog as one medium on both renderers (`scene::Fog`, its notes): how
//! much of it lies between the eye and a point (its optical depth: the
//! density's integral, in closed form for the height falloff), where it is
//! thicker (the fixed noise), how it scatters light (Henyey-Greenstein),
//! and how a surface is seen through it ([`fogged`]): faded into the haze
//! by what the fog lets through, plus the light the volume
//! (`fog_volume`) scattered toward the eye in front of it.
//!
//! With falloff 0, no noise and no light the result is the old distance
//! fog to the bit (`1 - exp(-dist * density)`), so scenes that set none of
//! the new properties draw as before. The card runs the same maths
//! (`fog_*` in `shaders.hlsl`).

use super::fog_volume::FogVolume;
use crate::math::Vec3;
use crate::scene::{Environment, Fog};

/// The largest exponent the height term takes, so far below the fog's
/// height the density stays finite.
const MAX_EXPONENT: f32 = 40.0;

/// The density's height term at `y`: 1 at the fog's height, thinner above.
pub fn height_term(fog: &Fog, y: f32) -> f32 {
    (-fog.falloff * (y - fog.height)).min(MAX_EXPONENT).exp()
}

/// How much fog lies between `from` and `to`, `dist` apart (the density's
/// integral along the line, closed form). Falloff 0: `dist * density`, the old fog.
pub fn optical_depth(env: &Environment, from: Vec3, to: Vec3, dist: f32) -> f32 {
    let fog = &env.fog;
    if fog.falloff == 0.0 {
        return dist * env.fog_density;
    }
    // The height term's exponents at both ends; the mean of exp over a line
    // between them is the larger end's term times the mean of exp(-x t), x
    // the gap, t in 0..1. Taken from the larger end, nothing overflows or
    // underflows to 0 times infinity however far above the fog the eye is.
    let exponent = |y: f32| (-fog.falloff * (y - fog.height)).min(MAX_EXPONENT);
    let (a, b) = (exponent(from.y), exponent(to.y));
    let x = (a - b).abs();
    // Near 0 its series, so a level ray has no 0/0.
    let mean = if x < 1e-4 { 1.0 - 0.5 * x } else { (1.0 - (-x).exp()) / x };
    dist * env.fog_density * a.max(b).exp() * mean
}

/// A fixed hash of a lattice point to 0..1 (no randomness: the same point, the same number).
fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 * (1.0 / 16_777_216.0)
}

/// Value noise at `p` (lattice spacing 1): the eight corners' hashes blended smoothly.
fn value_noise(p: Vec3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty, tz) = (s(p.x - fx), s(p.y - fy), s(p.z - fz));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let row = |y: i32, z: i32| lerp(hash(ix, y, z), hash(ix + 1, y, z), tx);
    let near = lerp(row(iy, iz), row(iy + 1, iz), ty);
    let far = lerp(row(iy, iz + 1), row(iy + 1, iz + 1), ty);
    lerp(near, far, tz)
}

/// The noise's factor on the density at `p`: 1 without noise, else between
/// `1 - noise` and `1 + noise` (two octaves, the second a little over twice as fine).
pub fn noise_term(fog: &Fog, p: Vec3) -> f32 {
    if fog.noise <= 0.0 {
        return 1.0;
    }
    let q = p * (1.0 / fog.noise_size.max(0.01));
    let n = (2.0 * value_noise(q) + value_noise(q * 2.03 + Vec3::splat(17.0))) * (1.0 / 3.0);
    (1.0 + fog.noise * (2.0 * n - 1.0)).max(0.0)
}

/// The fog's density (extinction per metre) at `p`.
pub fn density(env: &Environment, p: Vec3) -> f32 {
    env.fog_density * height_term(&env.fog, p.y) * noise_term(&env.fog, p)
}

/// Henyey-Greenstein: the share of light turned by an angle with cosine
/// `cos` from its way, per steradian (anisotropy `g`).
pub fn phase(g: f32, cos: f32) -> f32 {
    let d = (1.0 + g * g - 2.0 * g * cos).max(1e-6);
    (1.0 - g * g) * (1.0 / (4.0 * std::f32::consts::PI)) / (d * d.sqrt())
}

/// The sky's light the fog in the light volume scatters toward the eye
/// looking along `dir`, per unit of what it hides: the sky around that way
/// (its harmonics: smooth, no sun disc, no sharp horizon) times the mirrored
/// sky's strength and the fog's colour. Unlike the haze it carries no sun
/// glow; the sun comes in shadowed, through the volume. (The hook for
/// bounce light: probes' irradiance can stand in for the sky's here.)
pub fn sky_part(env: &Environment, irradiance: Vec3) -> Vec3 {
    irradiance * env.sky_reflect * env.fog.albedo
}

/// A surface's light `color` at `world`, `dist` from where its pixel looks
/// from (`eye`), seen through the fog. Without the light volume: faded
/// into `haze` by the medium (the old fog when it has no height). With it
/// (and its `sky`, [`sky_part`] that way): out to the volume's reach the
/// fog hides it behind the sky's light and the sun's and lamps' scattered
/// toward the eye; past it, the rest of the way fades into the haze.
pub fn fogged(
    env: &Environment,
    volume: Option<(&FogVolume, Vec3)>,
    (color, haze): (Vec3, Vec3),
    eye: Vec3,
    world: Vec3,
    dist: f32,
) -> Vec3 {
    let Some((v, sky)) = volume else {
        let fog = 1.0 - (-optical_depth(env, eye, world, dist)).exp();
        return color.lerp(haze, fog);
    };
    let (light, through) = v.sample(world);
    let depth = v.depth(world);
    // Past the volume's reach, the rest of the way in closed form.
    let beyond = if depth > v.far {
        let edge = eye + (world - eye) * (v.far / depth);
        let rest = optical_depth(env, eye, world, dist) - optical_depth(env, eye, edge, dist * (v.far / depth));
        (-rest.max(0.0)).exp()
    } else {
        1.0
    };
    color * (through * beyond) + sky * (1.0 - through) + haze * (through * (1.0 - beyond)) + light
}
