//! Sky color for any view direction: a gradient from horizon to zenith, a
//! warm glow around the sun and the sun's disc. Also used for fog (without
//! the disc) and for reflections. [`fill_background`] is the background pass.
//! [`haze4`] and [`sky4`] pick the physical sky (`sky_view.rs`) instead
//! when the scene draws it; everything that reads the sky goes through them.
//!
//! The renderer runs the four-direction forms ([`sky_color4`],
//! [`haze_color4`]). `sky_color` and `haze_color` (tests only) are the same
//! math for one direction, written plainly; tests hold the four-direction
//! forms to them bit for bit, so change both together.

use super::ambient::SkyLight;
use super::fog_volume::FogVolume;
use super::half;
use super::lanes::{Vec3x4, F4};
use super::target::Band;
use crate::camera::RayBasis;
#[cfg(test)]
use crate::math::Vec3;
use crate::scene::Environment;

/// Cosine of the angle (about 1.5 degrees) inside which the sun disc is at full brightness.
const SUN_DISC_COS: f32 = 0.99966;
/// Cosine of the angle (about 1.7 degrees) where the disc's soft edge has faded to nothing.
const SUN_EDGE_COS: f32 = 0.99956;
/// The disc is this much brighter than sunlight, so it tone-maps to white.
const SUN_DISC_BRIGHTNESS: f32 = 30.0;

/// Full sky color looking along `dir` (unit vector), including the sun disc.
#[cfg(test)]
pub fn sky_color(env: &Environment, dir: Vec3) -> Vec3 {
    let cos = dir.dot(env.sun_dir);
    let disc = ((cos - SUN_EDGE_COS) / (SUN_DISC_COS - SUN_EDGE_COS)).clamp(0.0, 1.0);
    haze_color(env, dir) + env.sun_color * (disc * SUN_DISC_BRIGHTNESS)
}

/// Sky color without the sun disc. This is the color fog fades into.
#[cfg(test)]
pub fn haze_color(env: &Environment, dir: Vec3) -> Vec3 {
    let base = if dir.y >= 0.0 {
        env.horizon.lerp(env.zenith, dir.y.sqrt())
    } else {
        // Below the horizon: fade towards the ground's color (seen in reflections).
        env.horizon.lerp(env.ground_bounce, (-dir.y * 4.0).min(1.0))
    };
    let toward_sun = dir.dot(env.sun_dir).max(0.0);
    let glow = toward_sun.powi(8) * 0.06 + toward_sun.powi(64) * 0.25;
    base + env.sun_color * glow
}

/// Full sky color looking along each of four unit directions, including the sun disc.
pub fn sky_color4(env: &Environment, dir: Vec3x4) -> Vec3x4 {
    let cos = dir.dot(Vec3x4::splat(env.sun_dir));
    let disc = (cos - F4::splat(SUN_EDGE_COS)) / F4::splat(SUN_DISC_COS - SUN_EDGE_COS);
    // `clamp(0.0, 1.0)`, which keeps NaN.
    let (zero, one) = (F4::splat(0.0), F4::splat(1.0));
    let disc = zero.gt(disc).select(zero, disc);
    let disc = disc.gt(one).select(one, disc);
    haze_color4(env, dir) + Vec3x4::splat(env.sun_color) * (disc * F4::splat(SUN_DISC_BRIGHTNESS))
}

/// Sky color without the sun disc, for four directions. This is the color fog fades into.
pub fn haze_color4(env: &Environment, dir: Vec3x4) -> Vec3x4 {
    let horizon = Vec3x4::splat(env.horizon);
    let above = horizon.lerp(Vec3x4::splat(env.zenith), dir.y.sqrt());
    let below = horizon.lerp(Vec3x4::splat(env.ground_bounce), (-dir.y * F4::splat(4.0)).min(F4::splat(1.0)));
    let base = Vec3x4::select(dir.y.ge(F4::splat(0.0)), above, below);
    let toward_sun = dir.dot(Vec3x4::splat(env.sun_dir)).max(F4::splat(0.0));
    // powi(8) and powi(64) by repeated squaring, as the compiler expands them.
    let p2 = toward_sun * toward_sun;
    let p8 = {
        let p4 = p2 * p2;
        p4 * p4
    };
    let p64 = {
        let p16 = p8 * p8;
        let p32 = p16 * p16;
        p32 * p32
    };
    let glow = p8 * F4::splat(0.06) + p64 * F4::splat(0.25);
    base + Vec3x4::splat(env.sun_color) * glow
}

/// The sky without the disc along four unit directions: the physical sky's
/// (`sky_view`) while the scene draws it, else the gradient.
#[inline(always)]
pub fn haze4(env: &Environment, light: &SkyLight, dir: Vec3x4) -> Vec3x4 {
    match &light.physical {
        Some(p) => Vec3x4::new(std::array::from_fn(|i| p.haze(dir.lane(i)))),
        None => haze_color4(env, dir),
    }
}

/// The full sky along four unit directions, the disc included ([`haze4`]'s choice of sky).
pub fn sky4(env: &Environment, light: &SkyLight, dir: Vec3x4) -> Vec3x4 {
    match &light.physical {
        Some(p) => Vec3x4::new(std::array::from_fn(|i| p.sky(dir.lane(i)))),
        None => sky_color4(env, dir),
    }
}

/// Background pass, run after the triangles: paints the sky into every pixel
/// of the band that no surface covered (depth still infinite), as light in
/// halves, times the pre-exposure `pre` (`Film::pre_scale`). Four sky pixels
/// at a time; the colors are the same as one at a time.
pub fn fill_background(
    band: &mut Band<u64>,
    (env, light, fog): (&Environment, &SkyLight, Option<&FogVolume>),
    rays: &RayBasis,
    pre: F4,
) {
    let (width, height) = (band.width, band.image_height as f32);
    let Some(color) = band.color.as_deref_mut() else { return };
    // Sky pixels waiting for their color: index into the band, ndc x, ndc y.
    let mut queue = [(0usize, 0.0f32, 0.0f32); 4];
    let mut queued = 0;
    let paint = |queue: &[(usize, f32, f32); 4], count: usize, color: &mut [u64]| {
        let (nx, ny) = (F4::new(queue.map(|q| q.1)), F4::new(queue.map(|q| q.2)));
        // RayBasis::dir: (forward + right * ndc_x + up * ndc_y).normalize()
        let dir = Vec3x4::splat(rays.forward) + Vec3x4::splat(rays.right) * nx + Vec3x4::splat(rays.up) * ny;
        let dir = dir.normalize();
        let mut sky = sky4(env, light, dir);
        if let Some(v) = fog {
            // The fog of the whole light volume in front of the sky (`fog::fogged`).
            let around = light.irradiance4(dir);
            sky = Vec3x4::new(std::array::from_fn(|k| {
                let (scattered, through) = v.far_light(queue[k].1, queue[k].2);
                let part = super::fog::sky_part(env, around.lane(k));
                sky.lane(k) * through + part * (1.0 - through) + scattered
            }));
        }
        let pixels = half::pack4(sky * pre);
        for (q, p) in queue.iter().zip(pixels).take(count) {
            color[q.0] = p;
        }
    };
    for (row, y) in (band.y0..band.y1).enumerate() {
        let ndc_y = 1.0 - 2.0 * (y as f32 + 0.5) / height;
        let start = row * width;
        for (x, depth) in band.depth[start..start + width].iter().enumerate() {
            if depth.is_infinite() {
                let ndc_x = 2.0 * (x as f32 + 0.5) / width as f32 - 1.0;
                queue[queued] = (start + x, ndc_x, ndc_y);
                queued += 1;
                if queued == 4 {
                    paint(&queue, 4, color);
                    queued = 0;
                }
            }
        }
    }
    if queued > 0 {
        let first = queue[0];
        queue[queued..].fill(first); // spare lanes repeat a real pixel; only `queued` are written
        paint(&queue, queued, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zenith_is_a_deeper_blue_than_the_horizon() {
        let env = Environment::default();
        let up = haze_color(&env, Vec3::UP);
        // Horizontal and facing away from the sun, so no glow.
        let horizon = haze_color(&env, Vec3::new(-env.sun_dir.x, 0.0, -env.sun_dir.z).normalize());
        assert!(up.z > up.x, "straight up is blue");
        assert!(up.x + up.y + up.z < horizon.x + horizon.y + horizon.z, "and darker than the horizon");
    }

    #[test]
    fn four_directions_at_once_match_one_at_a_time() {
        let env = Environment::default();
        let same = |a: Vec3, b: Vec3| [a.x, a.y, a.z].map(f32::to_bits) == [b.x, b.y, b.z].map(f32::to_bits);
        // Directions all over the sphere, plus straight at the sun, its edge and the horizon.
        let mut dirs = vec![env.sun_dir, Vec3::UP, -Vec3::UP, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -0.0, 1.0)];
        dirs.push((env.sun_dir + Vec3::new(0.02, 0.0, 0.0)).normalize());
        for i in 0..400 {
            let (a, b) = (i as f32 * 0.37, i as f32 * 0.11 - 20.0);
            dirs.push(Vec3::new(a.sin() * b.cos(), b.sin(), a.cos() * b.cos()));
        }
        for quad in dirs.chunks(4) {
            let d: [Vec3; 4] = std::array::from_fn(|i| quad[i % quad.len()]);
            let (sky, haze) = (sky_color4(&env, Vec3x4::new(d)), haze_color4(&env, Vec3x4::new(d)));
            for (i, &dir) in d.iter().enumerate() {
                assert!(same(sky.lane(i), sky_color(&env, dir)), "sky {dir:?}");
                assert!(same(haze.lane(i), haze_color(&env, dir)), "haze {dir:?}");
            }
        }
    }

    #[test]
    fn sun_disc_is_much_brighter_than_the_sky_next_to_it() {
        let env = Environment::default();
        let at_sun = sky_color(&env, env.sun_dir);
        let beside = sky_color(&env, (env.sun_dir + Vec3::new(0.1, 0.0, 0.0)).normalize());
        assert!(at_sun.x > 10.0 * beside.x);
    }
}
