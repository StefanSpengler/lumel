//! Sky color for any view direction: a gradient from horizon to zenith, a
//! warm glow around the sun and the sun's disc. Also used for fog (without
//! the disc) and for reflections. [`fill_background`] is the background pass.

use super::color;
use super::target::Band;
use crate::camera::RayBasis;
use crate::math::Vec3;
use crate::scene::Environment;

/// Cosine of the angle (about 1.5 degrees) inside which the sun disc is at full brightness.
const SUN_DISC_COS: f32 = 0.99966;
/// Cosine of the angle (about 1.7 degrees) where the disc's soft edge has faded to nothing.
const SUN_EDGE_COS: f32 = 0.99956;
/// The disc is this much brighter than sunlight, so it tone-maps to white.
const SUN_DISC_BRIGHTNESS: f32 = 30.0;

/// Full sky color looking along `dir` (unit vector), including the sun disc.
pub fn sky_color(env: &Environment, dir: Vec3) -> Vec3 {
    let cos = dir.dot(env.sun_dir);
    let disc = ((cos - SUN_EDGE_COS) / (SUN_DISC_COS - SUN_EDGE_COS)).clamp(0.0, 1.0);
    haze_color(env, dir) + env.sun_color * (disc * SUN_DISC_BRIGHTNESS)
}

/// Sky color without the sun disc. This is the color fog fades into.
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

/// Background pass, run after the triangles: paints the sky into every pixel
/// of the band that no surface covered (depth still infinite).
pub fn fill_background(band: &mut Band, env: &Environment, rays: &RayBasis) {
    let (width, height) = (band.width, band.image_height as f32);
    let Some(color) = band.color.as_deref_mut() else { return };
    let rows = color.chunks_exact_mut(width).zip(band.depth.chunks_exact(width)).zip(band.y0..band.y1);
    for ((color_row, depth_row), y) in rows {
        let ndc_y = 1.0 - 2.0 * (y as f32 + 0.5) / height;
        for (x, (pixel, depth)) in color_row.iter_mut().zip(depth_row).enumerate() {
            if depth.is_infinite() {
                let ndc_x = 2.0 * (x as f32 + 0.5) / width as f32 - 1.0;
                *pixel = color::encode(sky_color(env, rays.dir(ndc_x, ndc_y)));
            }
        }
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
    fn sun_disc_is_much_brighter_than_the_sky_next_to_it() {
        let env = Environment::default();
        let at_sun = sky_color(&env, env.sun_dir);
        let beside = sky_color(&env, (env.sun_dir + Vec3::new(0.1, 0.0, 0.0)).normalize());
        assert!(at_sun.x > 10.0 * beside.x);
    }
}
