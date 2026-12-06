//! Pixel storage. A [`Framebuffer`] holds the color and depth of every pixel.
//! Parallel passes split buffers into runs of whole rows, one per task
//! ([`Band`] for color + depth, [`row_chunks`] for a single buffer), so no
//! locks are needed.

use super::parallel::rows_per_band;

pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    /// Pixels as `0x00RRGGBB` (already tone-mapped sRGB), row by row from the top.
    pub color: Vec<u32>,
    /// Depth per pixel: 0 = near plane, 1 = far plane, infinity = nothing drawn.
    pub depth: Vec<f32>,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Self {
        assert!(width > 0 && height > 0, "framebuffer must be at least 1x1, got {width}x{height}");
        Self { width, height, color: vec![0; width * height], depth: vec![f32::INFINITY; width * height] }
    }

    /// Splits the buffer into bands for `threads` threads.
    pub fn bands(&mut self, threads: usize) -> Vec<Band<'_>> {
        split_bands(self.width, self.height, Some(&mut self.color), &mut self.depth, threads)
    }
}

/// Rows `y0..y1` of an image. Slices hold only this band's rows:
/// pixel (x, y) is at `(y - y0) * width + x`.
pub struct Band<'a> {
    pub width: usize,
    /// Height of the whole image, not of this band.
    pub image_height: usize,
    pub y0: usize,
    pub y1: usize,
    /// `None` for depth-only passes (the shadow map).
    pub color: Option<&'a mut [u32]>,
    pub depth: &'a mut [f32],
}

/// Splits the row-major buffers of a `width` x `height` image into bands of
/// whole rows for `threads` threads, top to bottom. `color`, if given, must
/// be as long as `depth`.
pub fn split_bands<'a>(
    width: usize,
    height: usize,
    color: Option<&'a mut [u32]>,
    depth: &'a mut [f32],
    threads: usize,
) -> Vec<Band<'a>> {
    assert!(width > 0 && height > 0, "image must be at least 1x1, got {width}x{height}");
    assert_eq!(depth.len(), width * height, "depth buffer has the wrong size");
    if let Some(c) = &color {
        assert_eq!(c.len(), depth.len(), "color and depth buffers differ in size");
    }
    let rows = rows_per_band(height, threads);
    let mut colors = color.map(|c| row_chunks(c, width, rows));
    row_chunks(depth, width, rows)
        .map(|(y0, depth)| Band {
            width,
            image_height: height,
            y0,
            y1: y0 + depth.len() / width,
            color: colors.as_mut().and_then(Iterator::next).map(|(_, c)| c),
            depth,
        })
        .collect()
}

/// Splits a row-major buffer `width` pixels wide into chunks of `rows` whole
/// rows (the last may be shorter). Yields (first row, the chunk's pixels).
pub fn row_chunks<T>(buf: &mut [T], width: usize, rows: usize) -> impl Iterator<Item = (usize, &mut [T])> {
    buf.chunks_mut(width * rows).enumerate().map(move |(i, chunk)| (i * rows, chunk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_every_row_once() {
        for threads in [1, 3, 7, 50] {
            let mut fb = Framebuffer::new(4, 10);
            let bands = fb.bands(threads);
            assert_eq!(bands[0].y0, 0);
            assert_eq!(bands.last().unwrap().y1, 10);
            for pair in bands.windows(2) {
                assert_eq!(pair[0].y1, pair[1].y0);
            }
            for b in &bands {
                assert_eq!(b.depth.len(), (b.y1 - b.y0) * 4);
                assert_eq!(b.color.as_ref().unwrap().len(), b.depth.len());
                assert_eq!(b.image_height, 10);
            }
        }
    }

    #[test]
    fn depth_only_bands_have_no_color() {
        let mut depth = vec![0.0; 6];
        assert!(split_bands(2, 3, None, &mut depth, 2).iter().all(|b| b.color.is_none()));
    }

    #[test]
    fn row_chunks_report_their_first_row() {
        let mut buf = vec![0u8; 3 * 5];
        let starts: Vec<usize> = row_chunks(&mut buf, 3, 2).map(|(y0, _)| y0).collect();
        assert_eq!(starts, [0, 2, 4]);
    }
}
