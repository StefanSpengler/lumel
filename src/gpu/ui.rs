//! The UI on the graphics card: the same pixel-aligned rectangles as
//! `ui::paint` draws on the CPU, as two triangles each, blended over the
//! output by the card's blender (`src * a + dst * (1 - a)` on the 8-bit
//! picture: the rule in `ui/draw.rs`), after post-processing and the boxes.

use crate::ui::Quad;

/// Floats per UI vertex: clip position (x, y, z, w) and color (r, g, b, a).
pub const FLOATS: usize = 8;

/// Triangle-list vertices for `quads` on a `width` x `height` picture, in order.
pub fn vertices(quads: &[Quad], width: usize, height: usize) -> Vec<f32> {
    let (w, h) = (width as f32, height as f32);
    let mut out = Vec::with_capacity(quads.len() * 6 * FLOATS);
    for q in quads.iter().filter(|q| q.rgba[3] > 0 && q.x0 < q.x1 && q.y0 < q.y1) {
        let color = q.rgba.map(|v| v as f32 / 255.0);
        let (x0, y0, x1, y1) = (q.x0 as f32, q.y0 as f32, q.x1 as f32, q.y1 as f32);
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        for i in [0, 1, 2, 0, 2, 3] {
            let (x, y) = corners[i];
            out.extend_from_slice(&[x / w * 2.0 - 1.0, 1.0 - y / h * 2.0, 0.0, 1.0]);
            out.extend_from_slice(&color);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_quad_is_two_triangles_and_clear_or_empty_ones_are_skipped() {
        let q = |x1, a| Quad { x0: 0, y0: 0, x1, y1: 10, rgba: [255, 0, 0, a] };
        let v = vertices(&[q(10, 255), q(10, 0), q(0, 255)], 20, 20);
        assert_eq!(v.len(), 6 * FLOATS);
        assert_eq!(&v[..8], &[-1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0], "top-left corner, opaque red");
    }
}
