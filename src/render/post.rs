//! Full-image effects after the pixel pass. They read the finished 8-bit
//! framebuffer and write a second buffer. Today: [`fxaa`] (anti-aliasing).

use super::parallel::{self, rows_per_band};
use super::target::row_chunks;
use crate::math::Vec3;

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
        for (row, y) in out.chunks_exact_mut(width).zip(y0..) {
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = fxaa_pixel(src, width, height, x, y);
            }
        }
    });
}

fn fxaa_pixel(img: &[u32], width: usize, height: usize, x: usize, y: usize) -> u32 {
    let at = |dx: isize, dy: isize| {
        let xx = (x as isize + dx).clamp(0, width as isize - 1) as usize;
        let yy = (y as isize + dy).clamp(0, height as isize - 1) as usize;
        img[yy * width + xx]
    };
    let centre = at(0, 0);
    let (nw, ne, sw, se, m) = (luma(at(-1, -1)), luma(at(1, -1)), luma(at(-1, 1)), luma(at(1, 1)), luma(centre));
    let lo = m.min(nw).min(ne).min(sw).min(se);
    let hi = m.max(nw).max(ne).max(sw).max(se);
    if hi - lo < (hi * EDGE_THRESHOLD).max(EDGE_THRESHOLD_MIN) {
        return centre; // not an edge
    }

    // Edge direction, scaled so the shorter axis is about one pixel.
    let (dir_x, dir_y) = (-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = ((nw + ne + sw + se) * 0.25 * REDUCE_MUL).max(REDUCE_MIN);
    let scale = 1.0 / (dir_x.abs().min(dir_y.abs()) + reduce);
    let (dir_x, dir_y) = ((dir_x * scale).clamp(-SPAN_MAX, SPAN_MAX), (dir_y * scale).clamp(-SPAN_MAX, SPAN_MAX));

    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let sample = |t: f32| bilinear(img, width, height, cx + dir_x * t, cy + dir_y * t);
    let near = (sample(1.0 / 3.0 - 0.5) + sample(2.0 / 3.0 - 0.5)) * 0.5;
    let far = near * 0.5 + (sample(-0.5) + sample(0.5)) * 0.25;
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

/// Blends the 4 pixels around (`x`, `y`); pixel centres are at +0.5.
fn bilinear(img: &[u32], width: usize, height: usize, x: f32, y: f32) -> Vec3 {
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

    #[test]
    fn one_pixel_image_works() {
        let mut dst = [0];
        fxaa(&[0x123456], &mut dst, 1, 1, 4);
        assert_eq!(dst, [0x123456]);
    }
}
