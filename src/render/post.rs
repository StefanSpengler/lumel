//! Full-image effects after the pixel pass. They read the finished 8-bit
//! framebuffer and write a second buffer. Today: [`fxaa`] (anti-aliasing).

use super::lanes::{Vec3x4, F4};
use super::parallel::{self, rows_per_band};
use super::target::row_chunks;
use crate::math::{floor, Vec3};

// FXAA settings (the classic values from Timothy Lottes' FXAA).
const EDGE_THRESHOLD: f32 = 1.0 / 8.0;
const EDGE_THRESHOLD_MIN: f32 = 1.0 / 32.0;
const REDUCE_MUL: f32 = 1.0 / 8.0;
const REDUCE_MIN: f32 = 1.0 / 128.0;
const SPAN_MAX: f32 = 8.0;

/// Fast approximate anti-aliasing: finds edges by brightness contrast and
/// blends along them. Reads `src`, writes `dst` (both `width` x `height`).
pub fn fxaa(src: &[u32], dst: &mut [u32], width: usize, height: usize, threads: usize) {
    assert!(src.len() == width * height && dst.len() == src.len(), "fxaa buffers have the wrong size");
    let chunks: Vec<_> = row_chunks(dst, width, rows_per_band(height, threads)).collect();
    parallel::run_each(chunks, threads, |(y0, out)| {
        // The brightness of the rows above, at and below the current row,
        // each pixel's computed once per band instead of five times.
        let luma_row = |y: usize, row: &mut Vec<f32>| {
            row.clear();
            row.extend(src[y * width..(y + 1) * width].iter().map(|&p| luma(p)));
        };
        let (mut up, mut mid, mut down) = (Vec::with_capacity(width), Vec::new(), Vec::with_capacity(width));
        luma_row(y0.saturating_sub(1), &mut up);
        luma_row(y0, &mut mid);
        for (row, y) in out.chunks_exact_mut(width).zip(y0..) {
            luma_row((y + 1).min(height - 1), &mut down);
            for (x, pixel) in row.iter_mut().enumerate() {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(width - 1));
                let lumas = [up[left], up[right], down[left], down[right], mid[x]];
                *pixel = fxaa_pixel(src, width, height, x, y, lumas);
            }
            std::mem::swap(&mut up, &mut mid);
            std::mem::swap(&mut mid, &mut down);
        }
    });
}

/// One output pixel. `lumas` is the brightness of the pixels at the four
/// diagonal neighbours (north-west, north-east, south-west, south-east,
/// clamped at the border) and of the pixel itself.
#[inline(always)]
fn fxaa_pixel(img: &[u32], width: usize, height: usize, x: usize, y: usize, lumas: [f32; 5]) -> u32 {
    let [nw, ne, sw, se, m] = lumas;
    // Lumas are never NaN, so these plain comparisons give exactly what
    // `f32::min` and `f32::max` would, at a fraction of the cost.
    let lo = min(min(min(min(m, nw), ne), sw), se);
    let hi = max(max(max(max(m, nw), ne), sw), se);
    if hi - lo < max(hi * EDGE_THRESHOLD, EDGE_THRESHOLD_MIN) {
        return img[y * width + x]; // not an edge
    }
    blend_edge(img, width, height, x, y, lumas, lo, hi)
}

fn min(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

fn max(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

/// The blend for a pixel on an edge (about one pixel in twenty).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn blend_edge(img: &[u32], width: usize, height: usize, x: usize, y: usize, lumas: [f32; 5], lo: f32, hi: f32) -> u32 {
    let [nw, ne, sw, se, _] = lumas;

    // Edge direction, scaled so the shorter axis is about one pixel.
    let (dir_x, dir_y) = (-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = ((nw + ne + sw + se) * 0.25 * REDUCE_MUL).max(REDUCE_MIN);
    let scale = 1.0 / (dir_x.abs().min(dir_y.abs()) + reduce);
    let (dir_x, dir_y) = ((dir_x * scale).clamp(-SPAN_MAX, SPAN_MAX), (dir_y * scale).clamp(-SPAN_MAX, SPAN_MAX));

    // The four samples along the edge, one per lane.
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let t = F4::new([1.0 / 3.0 - 0.5, 2.0 / 3.0 - 0.5, -0.5, 0.5]);
    let samples =
        bilinear4(img, width, height, F4::splat(cx) + F4::splat(dir_x) * t, F4::splat(cy) + F4::splat(dir_y) * t);
    let sample = |i: usize| samples.lane(i);
    let near = (sample(0) + sample(1)) * 0.5;
    let far = near * 0.5 + (sample(2) + sample(3)) * 0.25;
    let far_luma = luma_of(far);
    pack(if far_luma < lo || far_luma > hi { near } else { far })
}

/// Perceived brightness of a pixel, 0..1.
fn luma(p: u32) -> f32 {
    luma_of(unpack(p))
}

fn luma_of(c: Vec3) -> f32 {
    (c.x * 0.299 + c.y * 0.587 + c.z * 0.114) / 255.0
}

/// Pixel to color with channels 0..255.
fn unpack(p: u32) -> Vec3 {
    Vec3::new(((p >> 16) & 0xff) as f32, ((p >> 8) & 0xff) as f32, (p & 0xff) as f32)
}

fn pack(c: Vec3) -> u32 {
    let ch = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
    (ch(c.x) << 16) | (ch(c.y) << 8) | ch(c.z)
}

/// For each lane, blends the 4 pixels around (`x`, `y`); pixel centres are at +0.5.
fn bilinear4(img: &[u32], width: usize, height: usize, x: F4, y: F4) -> Vec3x4 {
    let (fx, fy) = (x - F4::splat(0.5), y - F4::splat(0.5));
    let (x0, y0) = (fx.map(floor), fy.map(floor));
    let (tx, ty) = (fx - x0, fy - y0);
    let (x0, y0, x1, y1) =
        (x0.to_array(), y0.to_array(), (x0 + F4::splat(1.0)).to_array(), (y0 + F4::splat(1.0)).to_array());
    let px = |xs: [f32; 4], ys: [f32; 4]| {
        Vec3x4::new(std::array::from_fn(|i| {
            let xi = (xs[i] as isize).clamp(0, width as isize - 1) as usize;
            let yi = (ys[i] as isize).clamp(0, height as isize - 1) as usize;
            unpack(img[yi * width + xi])
        }))
    };
    let top = px(x0, y0).lerp(px(x1, y0), tx);
    let bottom = px(x0, y1).lerp(px(x1, y1), tx);
    top.lerp(bottom, ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fxaa_leaves_flat_areas_alone() {
        let src = vec![0x336699; 16 * 16];
        let mut dst = vec![0; 16 * 16];
        fxaa(&src, &mut dst, 16, 16, 3);
        assert_eq!(src, dst);
    }

    #[test]
    fn fxaa_softens_a_jagged_diagonal() {
        let (w, h) = (16, 16);
        // Staircase edge: white on and below the diagonal, black above.
        let src: Vec<u32> = (0..w * h).map(|i| if i % w <= i / w { 0xffffff } else { 0 }).collect();
        let mut dst = vec![0; w * h];
        fxaa(&src, &mut dst, w, h, 2);
        let in_between = dst.iter().filter(|&&p| p != 0 && p != 0xffffff).count();
        assert!(in_between > 0, "edge pixels get blended");
        assert_eq!(dst[(h - 1) * w], 0xffffff, "the bottom-left corner is far from the edge and stays");
    }

    /// The plain per-pixel FXAA from before the luma rows: five clamped reads,
    /// the standard `min`/`max`, `f32::floor`. The fast version must match it bit for bit.
    fn reference(img: &[u32], width: usize, height: usize) -> Vec<u32> {
        let bilinear = |x: f32, y: f32| {
            let (fx, fy) = (x - 0.5, y - 0.5);
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - x0, fy - y0);
            let px = |xi: f32, yi: f32| {
                let xi = (xi as isize).clamp(0, width as isize - 1) as usize;
                let yi = (yi as isize).clamp(0, height as isize - 1) as usize;
                unpack(img[yi * width + xi])
            };
            let top = px(x0, y0).lerp(px(x0 + 1.0, y0), tx);
            let bottom = px(x0, y0 + 1.0).lerp(px(x0 + 1.0, y0 + 1.0), tx);
            top.lerp(bottom, ty)
        };
        let mut out = Vec::with_capacity(img.len());
        for y in 0..height {
            for x in 0..width {
                let at = |dx: isize, dy: isize| {
                    let xx = (x as isize + dx).clamp(0, width as isize - 1) as usize;
                    let yy = (y as isize + dy).clamp(0, height as isize - 1) as usize;
                    img[yy * width + xx]
                };
                let centre = at(0, 0);
                let (nw, ne, sw, se) = (luma(at(-1, -1)), luma(at(1, -1)), luma(at(-1, 1)), luma(at(1, 1)));
                let m = luma(centre);
                let lo = m.min(nw).min(ne).min(sw).min(se);
                let hi = m.max(nw).max(ne).max(sw).max(se);
                if hi - lo < (hi * EDGE_THRESHOLD).max(EDGE_THRESHOLD_MIN) {
                    out.push(centre);
                    continue;
                }
                let (dir_x, dir_y) = (-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
                let reduce = ((nw + ne + sw + se) * 0.25 * REDUCE_MUL).max(REDUCE_MIN);
                let scale = 1.0 / (dir_x.abs().min(dir_y.abs()) + reduce);
                let (dir_x, dir_y) =
                    ((dir_x * scale).clamp(-SPAN_MAX, SPAN_MAX), (dir_y * scale).clamp(-SPAN_MAX, SPAN_MAX));
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let sample = |t: f32| bilinear(cx + dir_x * t, cy + dir_y * t);
                let near = (sample(1.0 / 3.0 - 0.5) + sample(2.0 / 3.0 - 0.5)) * 0.5;
                let far = near * 0.5 + (sample(-0.5) + sample(0.5)) * 0.25;
                let far_luma = luma_of(far);
                out.push(pack(if far_luma < lo || far_luma > hi { near } else { far }));
            }
        }
        out
    }

    #[test]
    fn fxaa_matches_the_plain_version_bit_for_bit() {
        // Noise with hard edges, at sizes that leave short last bands and one-pixel sides.
        let mut seed = 12345u32;
        for (w, h) in [(37, 23), (1, 9), (9, 1), (64, 64), (5, 2)] {
            let img: Vec<u32> = (0..w * h)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    if seed >> 31 == 1 {
                        seed >> 8
                    } else {
                        0x102030
                    }
                })
                .collect();
            for threads in [1, 3, 16] {
                let mut dst = vec![0; w * h];
                fxaa(&img, &mut dst, w, h, threads);
                assert_eq!(dst, reference(&img, w, h), "{w}x{h}, {threads} threads");
            }
        }
    }

    #[test]
    fn one_pixel_image_works() {
        let mut dst = [0];
        fxaa(&[0x123456], &mut dst, 1, 1, 4);
        assert_eq!(dst, [0x123456]);
    }
}
