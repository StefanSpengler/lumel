//! The boxes overlay on the graphics card: the same lines and labels as
//! `render::overlay` works out for the CPU, turned into small quads in
//! pixel space (lines 2 pixels thick, labels from the same font rectangles).

use crate::canvas::{clip_to, label_rects};
use crate::render::overlay::BoxesOverlay;

/// Floats per overlay vertex: clip position (x, y, z, w) and color (r, g, b).
const FLOATS: usize = 7;

/// Triangle-list vertices for the overlay on a `width` x `height` picture.
pub fn vertices(overlay: &BoxesOverlay, width: usize, height: usize) -> Vec<f32> {
    let (w, h) = (width as f32, height as f32);
    let mut out = Vec::new();
    for &(from, to, color) in &overlay.lines {
        let Some(((x0, y0), (x1, y1))) = clip_to(from, to, w, h) else { continue };
        let (x0, y0, x1, y1) = (x0.floor(), y0.floor(), x1.floor(), y1.floor());
        // The CPU sweeps a 2x2 square along the line; cover the same band.
        let corners = if (x1 - x0).abs() >= (y1 - y0).abs() {
            let ((ax, ay), (bx, by)) = if x0 <= x1 { ((x0, y0), (x1, y1)) } else { ((x1, y1), (x0, y0)) };
            [(ax, ay), (bx + 2.0, by), (bx + 2.0, by + 2.0), (ax, ay + 2.0)]
        } else {
            let ((ax, ay), (bx, by)) = if y0 <= y1 { ((x0, y0), (x1, y1)) } else { ((x1, y1), (x0, y0)) };
            [(ax, ay), (ax + 2.0, ay), (bx + 2.0, by + 2.0), (bx, by + 2.0)]
        };
        quad(&mut out, corners, color, w, h);
    }
    for ((x, y), text) in &overlay.labels {
        for (rx, ry, rw, rh, color) in label_rects(*x, *y, text, overlay.scale) {
            let (x0, y0, x1, y1) = (rx as f32, ry as f32, rx as f32 + rw as f32, ry as f32 + rh as f32);
            quad(&mut out, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)], color, w, h);
        }
    }
    out
}

/// Two triangles for the quad `c` (pixel corners in order), both windings
/// drawn because culling is off for the overlay.
fn quad(out: &mut Vec<f32>, c: [(f32, f32); 4], color: u32, w: f32, h: f32) {
    let rgb = [(color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff].map(|v| v as f32 / 255.0);
    for i in [0, 1, 2, 0, 2, 3] {
        let (x, y) = c[i];
        out.extend_from_slice(&[x / w * 2.0 - 1.0, 1.0 - y / h * 2.0, 0.0, 1.0, rgb[0], rgb[1], rgb[2]]);
    }
}

/// Vertices in a list made by [`vertices`].
pub fn count(floats: &[f32]) -> u32 {
    (floats.len() / FLOATS) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_its_plate_and_font_pixels_as_quads() {
        let overlay = BoxesOverlay { lines: vec![], labels: vec![((50.0, 50.0), "1".to_string())], scale: 1 };
        let v = vertices(&overlay, 100, 100);
        // plate + the 8 lit pixels of the digit 1 (font.rs), 6 vertices each
        assert_eq!(count(&v), (1 + 8) * 6);
        let lines = BoxesOverlay { lines: vec![((10.0, 10.0), (60.0, 20.0), 0xff0000)], labels: vec![], scale: 1 };
        assert_eq!(count(&vertices(&lines, 100, 100)), 6);
        let off_screen =
            BoxesOverlay { lines: vec![((-50.0, -50.0), (-40.0, -45.0), 0xff0000)], labels: vec![], scale: 1 };
        assert_eq!(count(&vertices(&off_screen, 100, 100)), 0);
    }
}
