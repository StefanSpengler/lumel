//! Plain 2D drawing on `0x00RRGGBB` pixel buffers: lines, filled rectangles,
//! number labels and pasting one picture into another. Debug overlays and
//! filmstrips draw with this (and UI text, until real fonts join). Imports
//! nothing from the rest of the crate. `font.rs` is the 3x5 label font
//! (digits, A-Z, a few signs; `has` says which).

pub mod font;

/// A pixel buffer to draw on, row by row from the top-left. Drawing outside
/// it is clipped, never a panic.
pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a mut [u32],
}

/// Color of label text.
pub const LABEL_TEXT: u32 = 0xffffff;
/// Color of the plate behind label text.
pub const LABEL_PLATE: u32 = 0x101010;

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], width: usize, height: usize) -> Self {
        assert_eq!(pixels.len(), width * height, "canvas buffer has the wrong size");
        Self { width, height, pixels }
    }

    /// Sets one pixel; does nothing outside the canvas.
    pub fn set(&mut self, x: i64, y: i64, color: u32) {
        if (0..self.width as i64).contains(&x) && (0..self.height as i64).contains(&y) {
            self.pixels[y as usize * self.width + x as usize] = color;
        }
    }

    /// Fills `w` x `h` pixels from (x, y); the part outside the canvas is skipped.
    pub fn fill_rect(&mut self, x: i64, y: i64, w: usize, h: usize, color: u32) {
        let span = |start: i64, length: usize, size: usize| {
            let end = start.saturating_add(i64::try_from(length).unwrap_or(i64::MAX));
            (start.clamp(0, size as i64) as usize, end.clamp(0, size as i64) as usize)
        };
        let ((x0, x1), (y0, y1)) = (span(x, w, self.width), span(y, h, self.height));
        for row in y0..y1 {
            self.pixels[row * self.width + x0..row * self.width + x1.max(x0)].fill(color);
        }
    }

    /// A line 2 pixels thick (so it survives a picture being shrunk) between
    /// two points in pixel coordinates. Ends far outside the canvas are fine.
    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), color: u32) {
        let Some(((x0, y0), (x1, y1))) = clip_to(from, to, self.width as f32, self.height as f32) else { return };
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y) = ((x0 + (x1 - x0) * t).floor() as i64, (y0 + (y1 - y0) * t).floor() as i64);
            self.fill_rect(x, y, 2, 2, color);
        }
    }

    /// Draws `text` with its top-left corner at (x, y), each font pixel
    /// `scale` x `scale` screen pixels. Returns the width drawn.
    pub fn text(&mut self, x: i64, y: i64, text: &str, scale: usize, color: u32) -> usize {
        for (rx, ry, w, h, c) in text_rects(x, y, text, scale, color) {
            self.fill_rect(rx, ry, w, h, c);
        }
        (text.chars().count() * (font::WIDTH + 1) * scale).saturating_sub(scale)
    }

    /// White `text` on a dark plate, centred on (x, y), so it reads on any background.
    pub fn label(&mut self, x: f32, y: f32, text: &str, scale: usize) {
        for (rx, ry, w, h, c) in label_rects(x, y, text, scale) {
            self.fill_rect(rx, ry, w, h, c);
        }
    }
}

/// One filled rectangle: x, y, width, height and color.
pub type Rect = (i64, i64, usize, usize, u32);

/// The rectangles [`Canvas::text`] fills: one per lit font pixel.
fn text_rects(x: i64, y: i64, text: &str, scale: usize, color: u32) -> Vec<Rect> {
    let advance = (font::WIDTH + 1) * scale;
    let mut rects = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let left = x + (i * advance) as i64;
        for (row, bits) in font::glyph(c).iter().enumerate() {
            for col in 0..font::WIDTH {
                if bits & (1 << (font::WIDTH - 1 - col)) != 0 {
                    rects.push((left + (col * scale) as i64, y + (row * scale) as i64, scale, scale, color));
                }
            }
        }
    }
    rects
}

/// The rectangles [`Canvas::label`] fills, plate first, so the GPU overlay
/// draws labels exactly as the CPU does.
pub fn label_rects(x: f32, y: f32, text: &str, scale: usize) -> Vec<Rect> {
    let (w, h) = ((text.chars().count() * (font::WIDTH + 1)).saturating_sub(1) * scale, font::HEIGHT * scale);
    let (left, top) = ((x - w as f32 / 2.0).round() as i64, (y - h as f32 / 2.0).round() as i64);
    let pad = scale as i64;
    let mut rects = vec![(left - pad, top - pad, w + 2 * scale, h + 2 * scale, LABEL_PLATE)];
    rects.extend(text_rects(left, top, text, scale, LABEL_TEXT));
    rects
}

impl Canvas<'_> {
    /// Copies `src` (`src_width` pixels wide) with its top-left corner at (x, y).
    pub fn paste(&mut self, src: &[u32], src_width: usize, x: usize, y: usize) {
        for (row, line) in src.chunks(src_width.max(1)).enumerate() {
            for (col, &p) in line.iter().enumerate() {
                self.set((x + col) as i64, (y + row) as i64, p);
            }
        }
    }
}

/// Cuts the segment `a`-`b` to the rectangle 0..w x 0..h (plus a 2 pixel
/// margin). `None` if nothing is left or a coordinate is not a number. Works
/// in f64 so ends a billion pixels away still clip to the right place, and
/// keeps the result inside the margin even for ends beyond that.
pub fn clip_to(a: (f32, f32), b: (f32, f32), w: f32, h: f32) -> Option<((f32, f32), (f32, f32))> {
    if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (a, b, w, h) = ((a.0 as f64, a.1 as f64), (b.0 as f64, b.1 as f64), w as f64, h as f64);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    // Liang-Barsky: each side of the rectangle trims the range of t.
    for (p, q) in [(-dx, a.0 + 2.0), (dx, w + 2.0 - a.0), (-dy, a.1 + 2.0), (dy, h + 2.0 - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    let keep = |x: f64, y: f64| (x.clamp(-2.0, w + 2.0) as f32, y.clamp(-2.0, h + 2.0) as f32);
    (t0 <= t1).then(|| (keep(a.0 + dx * t0, a.1 + dy * t0), keep(a.0 + dx * t1, a.1 + dy * t1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(pixels: &[u32], color: u32) -> usize {
        pixels.iter().filter(|&&p| p == color).count()
    }

    #[test]
    fn horizontal_line_is_two_pixels_thick() {
        let mut px = vec![0; 10 * 10];
        Canvas::new(&mut px, 10, 10).line((2.0, 4.0), (7.0, 4.0), 1);
        assert_eq!(count(&px, 1), 7 * 2, "x 2..=8, rows 4 and 5");
        assert_eq!(px[4 * 10 + 2], 1);
    }

    #[test]
    fn lines_far_outside_or_broken_do_not_panic_or_hang() {
        let mut px = vec![0; 8 * 8];
        let mut c = Canvas::new(&mut px, 8, 8);
        c.line((-1e9, -1e9), (1e9, 1e9), 1);
        c.line((f32::NAN, 0.0), (3.0, 3.0), 2);
        c.line((100.0, 100.0), (200.0, 100.0), 3);
        assert!(count(&px, 1) > 0 && count(&px, 2) == 0 && count(&px, 3) == 0);

        // Ends a billion pixels away still give the full row, and absurd ones no panic.
        let mut px = vec![0; 16 * 8];
        Canvas::new(&mut px, 16, 8).line((-1e9, 3.0), (1e9, 3.0), 4);
        assert_eq!(count(&px, 4), 16 * 2, "rows 3 and 4, all the way across");
        let mut c = Canvas::new(&mut px, 16, 8);
        c.line((-1.595e35, 5.0), (1.338e35, 2.0), 5);
        c.fill_rect(i64::MAX - 1, i64::MIN, usize::MAX, usize::MAX, 6);
        assert_eq!(count(&px, 6), 0, "a rectangle that starts beyond the edge draws nothing");
    }

    #[test]
    fn text_and_labels_draw_where_asked() {
        let mut px = vec![0; 20 * 12];
        let mut c = Canvas::new(&mut px, 20, 12);
        assert_eq!(c.text(1, 1, "10", 1, 5), 7);
        assert_eq!(px[20 + 2], 5, "top of the 1, at (2, 1)");
        let mut px = vec![0; 20 * 12];
        Canvas::new(&mut px, 20, 12).label(10.0, 6.0, "8", 1);
        // The 8 spans x 9..=11, y 4..=8; its upper hole is at (10, 5).
        assert_eq!(px[5 * 20 + 10], LABEL_PLATE, "the 8's hole shows the plate");
        assert_eq!(px[4 * 20 + 9], LABEL_TEXT);
        assert_eq!(count(&px, LABEL_TEXT), 13, "pixels in an 8");
    }

    #[test]
    fn paste_copies_and_clips() {
        let mut px = vec![0; 4 * 4];
        Canvas::new(&mut px, 4, 4).paste(&[1, 2, 3, 4], 2, 3, 3);
        assert_eq!(px[3 * 4 + 3], 1);
        assert_eq!(count(&px, 2) + count(&px, 3) + count(&px, 4), 0, "the rest falls outside");
    }
}
