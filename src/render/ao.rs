//! Ambient occlusion from the depth of what shows: how much of the sky's
//! light reaches each pixel, 0 to 1 (`scene::Ao`). The card does the same
//! in `ps_ao` and `ps_ao_blur` (`gpu/ao.rs`).
//!
//! # The method, and why
//!
//! Ground-truth ambient occlusion's slices (Jimenez et al. 2016, as Intel's
//! XeGTAO) with a visibility bitmask (Therrien, Levesque, Gilet 2023)
//! instead of two horizon angles: each pixel searches a few directions on
//! screen, both ways, and every sample marks the sectors of the slice's
//! half circle it hides as bits of one 32-bit word, taking the occluder to
//! be `thickness` deep. So a thin post darkens only what is close behind
//! it (two horizons call everything behind it hidden), at about the
//! horizon method's cost. Sectors are spaced evenly in the sine of the angle
//! from the normal, so each covers an equal share of the slice's
//! cosine-weighted light (Lambert), and each slice counts as much as its
//! projected normal is long (GTAO's weight). The normal is the depth's own
//! (`ScreenSpace::normal`), as XeGTAO's default.
//!
//! Noise without a clock: the slice angles and sample offsets turn by the
//! fixed 4x4 pattern (`screen_space::noise`), and a 4x4 average that
//! leaves out what lies at another depth (`blur`) sees all 16 turns. The
//! raw value is kept in 8 bits between the two, as the card's R8 picture.
//!
//! At `ao-resolution 2` the raw value is worked out for one pixel of each
//! 2x2 block (a picture a quarter the size, its noise turning by its own
//! pixels) and `blur` does the spreading back: the same 4x4 block, of
//! samples, each weighed by the depth at the pixel it stands for, so the
//! result keeps depth edges at full size. A quarter of the raw work and
//! blur reads from a smaller picture; it loses lines thinner than about two
//! pixels (a crack's shade) and softens small leaves' occlusion.
//!
//! The result multiplies the sky's light on a surface and, through
//! specular occlusion, its reflection (`shading`), as the smaller of it and
//! the material's own occlusion map, as Filament does: never the sun or
//! lamps, which are shadowed by their own maps.

use super::screen_space::{noise, ScreenSpace};
use crate::math::Vec3;
use crate::scene::Ao;

/// Sectors of a slice's half circle: one bit each.
const SECTORS: f32 = 32.0;
/// The nearest sample's distance in pixels: nearer, a neighbour's depth
/// says more about the pixel grid than about the surface (XeGTAO keeps 1.3).
const NEAREST: f32 = 2.0;

/// Where a direction `d` from the pixel falls in the slice (its unit way
/// to the eye `v`, the slice's unit tangent `t`), as a share 0..1 of the
/// half circle round the normal at angle `n` (its cosine and sine): even in
/// the sine of the angle from the normal. Below the surface it is the end
/// of the way it was searched (`side` 1: 1, -1: 0), as straight behind
/// the pixel is both ends' and only the side tells which.
fn sector_share(d: Vec3, v: Vec3, t: Vec3, (cos_n, sin_n): (f32, f32), side: f32) -> f32 {
    let len = d.length();
    let end = if side > 0.0 { 1.0 } else { 0.0 };
    if len <= 0.0 {
        return end;
    }
    let (c, s) = (d.dot(v) / len, d.dot(t) / len);
    let (sin_r, cos_r) = (s * cos_n - c * sin_n, c * cos_n + s * sin_n);
    if cos_r >= 0.0 {
        (sin_r + 1.0) * 0.5
    } else {
        end
    }
}

/// The sector bits between two shares (in either order), each edge rounded
/// to the nearest sector edge, so a sliver at a flat surface's horizon hides nothing.
pub fn sector_bits(a: f32, b: f32) -> u32 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let start = ((lo * SECTORS + 0.5) as u32).min(32);
    let end = ((hi * SECTORS + 0.5) as u32).min(32);
    let span = end.saturating_sub(start);
    if span == 0 {
        0
    } else {
        (u32::MAX >> (32 - span)) << start
    }
}

// The Bayer turn has just sixteen values. Cache each supported slice count.
fn direction(slices: u32, i: u32, turn: f32) -> (f32, f32) {
    let pair = |n: u32, j: u32, t: f32| (std::f32::consts::PI * (j as f32 + t) / n as f32).sin_cos();
    if slices > 4 {
        return pair(slices, i, turn);
    }
    type Directions = [[[(f32, f32); 16]; 4]; 4];
    static TABLE: std::sync::OnceLock<Directions> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|n| {
            std::array::from_fn(|j| std::array::from_fn(|k| pair(n as u32 + 1, j as u32, (k as f32 + 0.5) / 16.0)))
        })
    });
    table[slices as usize - 1][i as usize][(turn * 16.0) as usize]
}

/// The unblurred occlusion at pixel `(x, y)` of a pane's `depth`: 1 fully
/// open, lower where the depth around hides the sky (1 where nothing was drawn).
/// `noise_at` is the pixel of the raw picture the noise pattern turns by (the
/// pixel itself at full resolution; the half-size picture's own pixel at half).
pub fn raw(space: &ScreenSpace, depth: &[f32], (x, y): (usize, usize), noise_at: (usize, usize), ao: &Ao) -> f32 {
    let d = depth[y * space.width() + x];
    if d >= 1.0 {
        return 1.0;
    }
    let p = space.point(x, y, d);
    let v = space.eye_way(p);
    let n = space.normal(depth, x, y, p);
    let (_, _, cw) = space.pixel(p);
    let (width, height) = (space.p2[2], space.p2[3]);
    // The radius across the screen, in pixels, at most a quarter of the pane's height.
    let radius = (ao.radius * space.p0[0] * 0.5 * width / cw).min(0.25 * height);
    if radius < NEAREST {
        return 1.0;
    }
    let (turn, shift) = noise(noise_at.0, noise_at.1);
    let (slices, steps) = (ao.slices.max(1), ao.steps.max(1));
    let (mut sum, mut weight) = (0.0f32, 0.0f32);
    for i in 0..slices {
        let (sn, cs) = direction(slices, i, turn);
        // On screen (y down) and in view space (y up).
        let along = Vec3::new(cs, -sn, 0.0);
        let t = (along - v * along.dot(v)).normalize();
        let axis = v.cross(t);
        let projected = n - axis * n.dot(axis);
        let len = projected.length();
        if len <= 1e-4 {
            continue;
        }
        let normal_angle = (projected.dot(v) / len, projected.dot(t) / len);
        let mut bits = 0u32;
        for side in [1.0f32, -1.0] {
            for j in 0..steps {
                let s = (j as f32 + shift) / steps as f32;
                let dist = NEAREST + s * s * (radius - NEAREST);
                let fx = x as f32 + 0.5 + side * cs * dist;
                let fy = y as f32 + 0.5 + side * sn * dist;
                if fx < 0.0 || fy < 0.0 || fx >= width || fy >= height {
                    break;
                }
                let dq = depth[fy as usize * space.width() + fx as usize];
                if dq >= 1.0 {
                    continue;
                }
                // At the sample's own place on the slice's line, with the depth of the pixel it falls in.
                let front = space.point_at(fx, fy, dq) - p;
                let back = front - v * ao.thickness;
                let a = sector_share(front, v, t, normal_angle, side);
                let b = sector_share(back, v, t, normal_angle, side);
                bits |= sector_bits(a, b);
            }
        }
        sum += len * (1.0 - bits.count_ones() as f32 / SECTORS);
        weight += len;
    }
    if weight > 0.0 {
        sum / weight
    } else {
        1.0
    }
}

/// A value 0..1 as an 8-bit picture keeps it (the card's UNORM: nearest).
pub fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The size of a raw picture made with `scale` pixels per sample.
pub fn raw_size(space: &ScreenSpace, scale: usize) -> (usize, usize) {
    (space.width().div_ceil(scale), space.height().div_ceil(scale))
}

/// The occlusion at pixel `(x, y)`: the 4x4 block from 2 left and up to 1
/// right and down of the raw values (8 bits, `raw` as [`to_byte`] keeps
/// it), each counted less the further its depth is from the pixel's (none
/// past a tenth of the distance), then raised to `intensity`. With `scale`
/// 2 the raw picture is half size (sample `(i, j)` stands for pixel `(2i, 2j)`,
/// whose depth weighs it) and the block is of those samples, centred on the
/// pixel: the depth-aware spread back to full size.
pub fn blur(
    space: &ScreenSpace,
    depth: &[f32],
    (raw, scale): (&[u8], usize),
    (x, y): (usize, usize),
    intensity: f32,
) -> f32 {
    let w = space.width();
    let d = depth[y * w + x];
    if d >= 1.0 {
        return 1.0;
    }
    let (rw, rh) = raw_size(space, scale);
    let z = space.z_of(d);
    let k_scale = 10.0 / z.abs().max(1e-3);
    // Where the block starts: the pixel itself at full size; the sample at or just past it at half.
    let (bx, by) = ((x + scale / 2) / scale, (y + scale / 2) / scale);
    let (mut sum, mut weight) = (0.0f32, 0.0f32);
    for dy in -2i64..2 {
        for dx in -2i64..2 {
            let (qx, qy) = (bx as i64 + dx, by as i64 + dy);
            if qx < 0 || qy < 0 || qx >= rw as i64 || qy >= rh as i64 {
                continue;
            }
            let i = qy as usize * scale * w + qx as usize * scale;
            if depth[i] >= 1.0 {
                continue;
            }
            let k = (1.0 - (space.z_of(depth[i]) - z).abs() * k_scale).max(0.0);
            sum += k * (raw[qy as usize * rw + qx as usize] as f32 / 255.0);
            weight += k;
        }
    }
    let ao = if weight > 0.0 { sum / weight } else { 1.0 };
    ao.powf(intensity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    #[test]
    fn sector_bits_cover_the_span_between_two_shares() {
        assert_eq!(sector_bits(0.0, 1.0), u32::MAX);
        assert_eq!(sector_bits(0.5, 0.5), 0);
        assert_eq!(sector_bits(1.0, 0.75), 0xff00_0000);
        assert_eq!(sector_bits(0.0, 0.01), 0, "a sliver under half a sector hides nothing");
        assert_eq!(sector_bits(0.99, 1.0), 0);
    }

    /// A camera above a floor (depth from its plane), and the same floor with a wall standing on it.
    fn floor_and_wall() -> (ScreenSpace, Vec<f32>, Vec<f32>) {
        let (w, h) = (96, 64);
        let cam = Camera::new(Vec3::new(0.0, 2.0, 4.0)).looking_at(Vec3::new(0.0, 0.0, 0.0));
        let (proj, view) = (cam.projection(w as f32 / h as f32), cam.view());
        let space = ScreenSpace::new(&proj, (w, h));
        let depth_of = |wall: bool| {
            let mut out = vec![f32::INFINITY; w * h];
            let inv = |x: usize, y: usize| {
                let dir = cam.ray_basis(w as f32 / h as f32);
                let nx = (x as f32 + 0.5) * 2.0 / w as f32 - 1.0;
                let ny = 1.0 - (y as f32 + 0.5) * 2.0 / h as f32;
                dir.forward + dir.right * nx + dir.up * ny
            };
            for y in 0..h {
                for x in 0..w {
                    let ray = inv(x, y);
                    let mut t = if ray.y < 0.0 { -cam.position.y / ray.y } else { f32::INFINITY };
                    if wall && ray.z < 0.0 {
                        // A wall at z = 0 standing up to 1 m.
                        let tw = -cam.position.z / ray.z;
                        let hit = cam.position + ray * tw;
                        if hit.y >= 0.0 && hit.y <= 1.0 && tw < t {
                            t = tw;
                        }
                    }
                    if t.is_finite() {
                        let c = proj.transform(view.transform(crate::math::Vec4::point(cam.position + ray * t)));
                        out[y * w + x] = c.z / c.w * 0.5 + 0.5;
                    }
                }
            }
            out
        };
        (space, depth_of(false), depth_of(true))
    }

    #[test]
    fn an_open_floor_is_open_and_the_foot_of_a_wall_is_darker() {
        let (space, floor, wall) = floor_and_wall();
        let ao = Ao { on: true, ..Ao::default() };
        // Find a floor pixel just in front of the wall's foot: the lowest wall pixel's column, a few rows down.
        let w = space.width();
        let foot = (0..space.height()).rev().find(|&y| (wall[y * w + 48] - floor[y * w + 48]).abs() > 1e-6).unwrap();
        let below = (48, foot + 2);
        let open = raw(&space, &floor, below, below, &ao);
        let corner = raw(&space, &wall, below, below, &ao);
        assert!(open > 0.97, "a flat floor is open: {open}");
        assert!(corner < open - 0.1, "the foot of a wall is darker: {corner} against {open}");
    }

    #[test]
    fn the_blur_of_an_even_picture_is_that_picture_and_intensity_powers_it() {
        let (space, floor, _) = floor_and_wall();
        let raw = vec![to_byte(0.5); floor.len()];
        let at = (40, 50);
        assert!((blur(&space, &floor, (&raw, 1), at, 1.0) - 128.0 / 255.0).abs() < 1e-6);
        assert!((blur(&space, &floor, (&raw, 1), at, 2.0) - (128.0f32 / 255.0).powi(2)).abs() < 1e-5);
        // The same at half size: a half-size even picture spreads back to the same value everywhere.
        let (rw, rh) = raw_size(&space, 2);
        let half = vec![to_byte(0.5); rw * rh];
        for at in [(40, 50), (41, 51), (0, space.height() - 1), (space.width() - 1, space.height() - 1)] {
            assert!((blur(&space, &floor, (&half, 2), at, 1.0) - 128.0 / 255.0).abs() < 1e-6, "{at:?}");
        }
    }

    #[test]
    fn half_size_occlusion_stays_near_full_size_at_a_walls_foot() {
        let (space, _, wall) = floor_and_wall();
        let ao = Ao { on: true, ..Ao::default() };
        let (w, h) = (space.width(), space.height());
        let full: Vec<u8> =
            (0..w * h).map(|i| to_byte(raw(&space, &wall, (i % w, i / w), (i % w, i / w), &ao))).collect();
        let (rw, rh) = raw_size(&space, 2);
        let half: Vec<u8> = (0..rw * rh)
            .map(|i| to_byte(raw(&space, &wall, (i % rw * 2, i / rw * 2), (i % rw, i / rw), &ao)))
            .collect();
        let (mut sum, mut n) = (0.0, 0);
        for y in 0..h {
            for x in 0..w {
                let a = blur(&space, &wall, (&full, 1), (x, y), 1.0);
                let b = blur(&space, &wall, (&half, 2), (x, y), 1.0);
                sum += (a - b).abs();
                n += 1;
            }
        }
        assert!(sum / (n as f32) < 0.03, "mean difference {}", sum / n as f32);
    }
}
