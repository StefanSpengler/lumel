//! Pixel storage. A [`Framebuffer`] holds the light, the display color and
//! the depth of every pixel. Parallel passes split buffers into runs of whole
//! rows, one per task ([`Band`] for pixels + depth, [`row_chunks`] for a
//! single buffer), so no locks are needed.

use super::parallel::rows_per_band;
use super::raster::{DepthTriangle, ScreenTriangle};

pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    /// The scene's light per pixel as four halves (`half`), like the card's
    /// RGBA16F target; a debug view keeps its `0x00RRGGBB` color in the low bits.
    pub hdr: Vec<u64>,
    /// Pixels as `0x00RRGGBB` (tone-mapped sRGB, `tone`), row by row from the top.
    pub color: Vec<u32>,
    /// Depth per pixel: 0 = near plane, 1 = far plane, infinity = nothing drawn.
    pub depth: Vec<f32>,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Self {
        assert!(width > 0 && height > 0, "framebuffer must be at least 1x1, got {width}x{height}");
        let n = width * height;
        Self { width, height, hdr: vec![0; n], color: vec![0; n], depth: vec![f32::INFINITY; n] }
    }

    /// Splits the light buffer and depth into bands for `threads` threads.
    pub fn bands(&mut self, threads: usize) -> Vec<Band<'_, u64>> {
        split_bands(self.width, self.height, Some(&mut self.hdr), &mut self.depth, threads)
    }

    /// Splits the display colors and depth into bands (tests draw plain colors).
    #[cfg(test)]
    pub fn color_bands(&mut self, threads: usize) -> Vec<Band<'_>> {
        split_bands(self.width, self.height, Some(&mut self.color), &mut self.depth, threads)
    }
}

/// Rows `y0..y1` of an image. Slices hold only this band's rows:
/// pixel (x, y) is at `(y - y0) * width + x`. `P` is what a pixel holds.
pub struct Band<'a, P = u32> {
    pub width: usize,
    /// Height of the whole image, not of this band.
    pub image_height: usize,
    pub y0: usize,
    pub y1: usize,
    /// `None` for depth-only passes (the shadow map).
    pub color: Option<&'a mut [P]>,
    pub depth: &'a mut [f32],
}

/// Splits the row-major buffers of a `width` x `height` image into bands of
/// whole rows for `threads` threads, top to bottom. `color`, if given, must
/// be as long as `depth`.
pub fn split_bands<'a, P>(
    width: usize,
    height: usize,
    color: Option<&'a mut [P]>,
    depth: &'a mut [f32],
    threads: usize,
) -> Vec<Band<'a, P>> {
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

/// For each band of rows, the triangles that reach into it, so a band only
/// looks at those instead of the whole list. Kept between frames to reuse
/// its memory.
#[derive(Default)]
pub struct Bins {
    rows_per_band: usize,
    lists: Vec<Vec<u32>>,
}

/// A triangle's rows `y0..y1` (setup only makes them inside the image).
pub trait Rows {
    fn rows(&self) -> (usize, usize);
}

impl Rows for ScreenTriangle {
    fn rows(&self) -> (usize, usize) {
        (self.y0, self.y1)
    }
}

impl Rows for DepthTriangle {
    fn rows(&self) -> (usize, usize) {
        (self.y0 as usize, self.y1 as usize)
    }
}

impl Bins {
    /// Sorts `triangles` into bands of `rows_per_band` rows for an image `height` rows tall.
    pub fn sort(&mut self, triangles: &[impl Rows], height: usize, rows_per_band: usize) {
        let bands = height.div_ceil(rows_per_band);
        self.rows_per_band = rows_per_band;
        self.lists.resize_with(bands, Vec::new);
        for list in &mut self.lists {
            list.clear();
        }
        for (index, t) in triangles.iter().enumerate() {
            let (y0, y1) = t.rows();
            for list in &mut self.lists[y0 / rows_per_band..=(y1 - 1) / rows_per_band] {
                list.push(index as u32);
            }
        }
    }

    /// The triangles (indices into the sorted list, in list order) that may
    /// reach the rows of the band that starts at row `y0`.
    pub fn of_row(&self, y0: usize) -> &[u32] {
        &self.lists[y0 / self.rows_per_band]
    }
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
    fn bins_list_each_triangle_in_every_band_it_reaches_in_order() {
        use crate::math::{Vec3, Vec4};
        use crate::render::geometry::{setup_triangle, ClipVertex, Cull};
        let cv = |x: f32, y: f32| ClipVertex { clip: Vec4::new(x, y, 0.0, 1.0), world: Vec3::ZERO, normal: Vec3::UP };
        let mut list = Vec::new();
        for (y0, y1) in [(-1.0, 1.0), (-0.9, -0.8), (0.5, 0.95), (-0.2, 0.3), (0.99, 1.0)] {
            setup_triangle(&[cv(-1.0, y0), cv(1.0, y0), cv(0.0, y1)], (8, 50), Cull::Off, 0, &mut list);
        }
        let mut fb = Framebuffer::new(8, 50);
        let mut bins = Bins::default();
        for threads in [1, 3, 7] {
            bins.sort(&list, 50, rows_per_band(50, threads));
            for band in fb.bands(threads) {
                let want: Vec<u32> = (0..list.len() as u32)
                    .filter(|&i| list[i as usize].y0 < band.y1 && list[i as usize].y1 > band.y0)
                    .collect();
                assert_eq!(bins.of_row(band.y0), want, "band {}..{} with {threads} threads", band.y0, band.y1);
            }
        }
    }

    #[test]
    fn depth_only_bands_have_no_color() {
        let mut depth = vec![0.0; 6];
        assert!(split_bands::<u32>(2, 3, None, &mut depth, 2).iter().all(|b| b.color.is_none()));
    }

    #[test]
    fn row_chunks_report_their_first_row() {
        let mut buf = vec![0u8; 3 * 5];
        let starts: Vec<usize> = row_chunks(&mut buf, 3, 2).map(|(y0, _)| y0).collect();
        assert_eq!(starts, [0, 2, 4]);
    }
}
