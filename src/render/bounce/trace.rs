//! One probe's update: its rays, what each meets and the light that comes
//! back along it, turned into the probe's harmonics and distance map.
//!
//! The rays go the same fixed directions every time (a spherical Fibonacci
//! set: even, no randomness), so a probe updated twice in the same light
//! holds the same numbers and nothing shimmers. Along a ray:
//! - nothing met: the sky ([`sky_radiance`]: rebuilt from the sky light's
//!   nine harmonics, times the ambient brightness, as the plain sky light is);
//! - a front face: its glow, plus its diffuse color times the light on it:
//!   the sun (one shadow ray), each lamp in reach (a shadow ray when the
//!   lamp casts shadows, as its own light does) and the light already
//!   bouncing there: the volume as it was (`before`) when light bounces
//!   again, else the plain sky light. All of it times the intensity;
//! - a back face: no light, and a short distance (the probe is likely
//!   inside something; a quarter of such rays and it counts nothing).

use super::volume::{texel_direction, Layout, Volume, FLOATS, OCT};
use super::world::World;
use crate::math::Vec3;
use crate::render::ambient::{basis, SkyLight, BAND, BASIS};
use crate::render::lights::{falloff, spot, Lamp};
use crate::scene::Environment;

/// Farthest a probe's ray looks, metres.
const FAR: f32 = 10_000.0;
/// How sharply a distance texel favours the rays nearest its middle (a power of the cosine).
const SHARPNESS: i32 = 16;
/// The share of rays meeting back faces that marks a probe as inside geometry.
const INSIDE: f32 = 0.25;

/// `count` unit directions spread evenly over the sphere (spherical Fibonacci).
pub fn directions(count: usize) -> Vec<Vec3> {
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..count)
        .map(|i| {
            let y = 1.0 - (i as f64 + 0.5) / count as f64 * 2.0;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let a = golden * i as f64;
            Vec3::new((r * a.cos()) as f32, y as f32, (r * a.sin()) as f32)
        })
        .collect()
}

/// The sky along the unit `d`, rebuilt from its light's nine harmonics
/// (`SkyLight::sh`, irradiance over π): each band's factor taken back out
/// leaves the sky's own brightness, smoothed to what nine harmonics hold
/// (Ramamoorthi and Hanrahan 2001), never below zero. Every renderer has
/// these nine numbers, and diffuse light needs no more of the sky; the
/// card's probe rays (`bounce_rays.hlsl`) rebuild the same.
pub fn sky_radiance(sh: &[Vec3; 9], d: Vec3) -> Vec3 {
    let (x, y, z) = (d.x, d.y, d.z);
    let poly = [1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y];
    let mut e = Vec3::ZERO;
    for k in 0..9 {
        e += sh[k] * (poly[k] / BAND[k] as f32);
    }
    e.max(Vec3::ZERO)
}

// Only ray count determines the Fibonacci directions. Preserve ray order
// within each texel so the two distance moments round exactly as before.
pub struct Weights {
    pub rays: usize,
    positive: Vec<(usize, f32)>,
    nearest: usize,
    sum: f32,
}

pub fn weights(dirs: &[Vec3]) -> Vec<Weights> {
    (0..OCT * OCT)
        .map(|i| {
            let c = texel_direction(i);
            let mut row = Weights { rays: dirs.len(), positive: Vec::new(), nearest: 0, sum: 0.0 };
            let mut best = f32::NEG_INFINITY;
            for (k, &d) in dirs.iter().enumerate() {
                let cos = c.dot(d);
                if cos > best {
                    best = cos;
                    row.nearest = k;
                }
                if cos > 0.0 {
                    let w = cos.powi(SHARPNESS);
                    row.sum += w;
                    row.positive.push((k, w));
                }
            }
            row
        })
        .collect()
}

/// What lights a ray's end.
pub struct Light<'a> {
    pub env: &'a Environment,
    pub sky: &'a SkyLight,
    pub lamps: &'a [Lamp],
    pub lamp_tree: Option<&'a crate::collision::Bvh>,
    /// The volume as it was, when light bounces again; `None`: hits get the plain sky light.
    pub before: Option<&'a Volume>,
    pub dirs: &'a [Vec3],
    pub weights: &'a [Weights],
}

impl Light<'_> {
    /// The plain sky light at a surface facing `n`: irradiance over π times the ambient brightness.
    fn sky_fill(&self, n: Vec3) -> Vec3 {
        let one = crate::render::lanes::Vec3x4::splat(n);
        self.sky.irradiance4(one).lane(0) * self.env.ambient
    }

    /// The sky along `d`: what the plain sky light is made of.
    fn sky_along(&self, d: Vec3) -> Vec3 {
        sky_radiance(&self.sky.sh, d) * self.env.ambient
    }

    /// The light on a surface at `p` facing `n`, that its diffuse color sends back.
    fn on_surface(&self, world: &World, p: Vec3, n: Vec3, ids: &mut Vec<u32>) -> Vec3 {
        let env = self.env;
        let lift = p + n * (1e-3 + p.length() * 1e-5);
        let mut light = Vec3::ZERO;
        let nol = n.dot(env.sun_dir);
        if nol > 0.0 && env.sun_color != Vec3::ZERO && !(env.sun_shadows && world.blocked(lift, env.sun_dir, FAR)) {
            light += env.sun_color * nol;
        }
        if let Some(tree) = self.lamp_tree {
            ids.clear();
            tree.visit(&|b| b.contains(p), &mut |i| ids.push(i));
            ids.sort_unstable(); // preserve light accumulation order
        }
        let indexed = self.lamp_tree.is_some();
        for i in 0..if indexed { ids.len() } else { self.lamps.len() } {
            let lamp = &self.lamps[if indexed { ids[i] as usize } else { i }];
            let to = lamp.at - p;
            let d2 = to.dot(to);
            if d2 * lamp.inv_range2 >= 1.0 {
                continue;
            }
            let d = d2.sqrt().max(1e-6);
            let l = to * (1.0 / d);
            let nol = n.dot(l);
            if nol <= 0.0 {
                continue;
            }
            let k = falloff(d2, lamp.inv_range2) * spot(-l.dot(lamp.dir), lamp.scale, lamp.offset);
            if k <= 0.0 || (lamp.shadow.is_some() && world.blocked(lift, l, d - 2e-3)) {
                continue;
            }
            light += lamp.color * (k * nol);
        }
        let sky = self.sky_fill(n);
        light
            + match self.before.and_then(|v| v.sample(p, n, n, n)) {
                Some((e, keep)) => sky.lerp(e, keep),
                None => sky,
            }
    }
}

/// Probe `index` of `layout` updated: its harmonics and its distance map.
pub fn probe(world: &World, light: &Light, layout: &Layout, index: usize) -> ([f32; FLOATS], [[f32; 2]; OCT * OCT]) {
    let at = layout.position(layout.cell(index));
    let env = light.env;
    let intensity = env.bounce.intensity;
    let mut sums = [[0.0f64; 3]; 9];
    let mut dist = Vec::with_capacity(light.dirs.len());
    let mut ids = Vec::new();
    let mut back = 0usize;
    for &d in light.dirs {
        let (radiance, t) = match world.nearest(at, d, FAR) {
            None => (light.sky_along(d), layout.reach),
            Some(h) if !h.front => {
                back += 1;
                (Vec3::ZERO, (h.t * 0.2).min(layout.reach))
            }
            Some(h) => {
                let p = at + d * h.t;
                (
                    (h.glow + h.albedo * light.on_surface(world, p, h.normal, &mut ids)) * intensity,
                    h.t.min(layout.reach),
                )
            }
        };
        dist.push(t);
        let b = basis([d.x as f64, d.y as f64, d.z as f64]);
        for (s, b) in sums.iter_mut().zip(b) {
            s[0] += radiance.x as f64 * b;
            s[1] += radiance.y as f64 * b;
            s[2] += radiance.z as f64 * b;
        }
    }
    let mut out = [0.0f32; FLOATS];
    // The sphere's area shared by the rays; then, as `ambient::project`, the
    // basis constant twice and the cosine lobe's band factor.
    let per_ray = 4.0 * std::f64::consts::PI / light.dirs.len().max(1) as f64;
    for (k, s) in sums.iter().enumerate() {
        let f = per_ray * BASIS[k] * BASIS[k] * BAND[k];
        for c in 0..3 {
            out[3 * k + c] = (s[c] * f) as f32;
        }
    }
    out[27] = if (back as f32) < INSIDE * light.dirs.len() as f32 { 1.0 } else { 0.0 };
    let mut depth = [[0.0f32; 2]; OCT * OCT];
    for (texel, row) in depth.iter_mut().zip(light.weights) {
        let (mut m, mut m2) = (0.0, 0.0);
        for &(i, w) in &row.positive {
            let t = dist[i];
            m += w * t;
            m2 += w * t * t;
        }
        let t = dist[row.nearest];
        *texel = if row.sum > 1e-6 { [m / row.sum, m2 / row.sum] } else { [t, t * t] };
    }
    (out, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directions_are_unit_and_balanced() {
        let dirs = directions(128);
        let sum = dirs.iter().fold(Vec3::ZERO, |s, d| s + *d);
        assert!(dirs.iter().all(|d| (d.length() - 1.0).abs() < 1e-5));
        assert!(sum.length() < 0.05 * 128.0 / 10.0, "{sum:?}");
    }
}
