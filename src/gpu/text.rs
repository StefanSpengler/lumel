//! Text on the graphics card: the same glyph quads as `text::draw` on the
//! CPU (`text::quads`), blended by the same integer rule in `ps_text`, so
//! both renderers give the same pixels. Each atlas is uploaded as an 8-bit
//! integer texture (again when it has grown). Per text block, in order:
//! clear its quads in a coverage target, add its glyphs' coverage there,
//! copy the picture under the block, then blend over that copy into the output.

use crate::text::{Quad, TextDraw};

/// Six vertices per quad, as raw 4-byte words: clip x and y (floats), the
/// offset from picture pixel to atlas texel (ints), and opacity + color (`gpu12::text` too).
pub(crate) fn vertices(quads: &[Quad], items: &[TextDraw], width: u32, height: u32) -> Vec<u32> {
    let (w, h) = (width as f32, height as f32);
    let mut out = Vec::with_capacity(quads.len() * 30);
    for q in quads {
        let d = &items[q.item];
        let color = (d.alpha as u32) << 24 | (d.color & 0xff_ffff);
        // Clamped far off the picture so the floats stay sane; the viewport cuts the rest.
        let x0 = q.x.clamp(-1 << 20, 1 << 20) as f32;
        let y0 = q.y.clamp(-1 << 20, 1 << 20) as f32;
        let (x1, y1) = (x0 + q.width as f32, y0 + q.height as f32);
        let to_atlas = [(q.atlas_x as i64 - q.x as i64) as i32, (q.atlas_y as i64 - q.y as i64) as i32];
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
            let clip = [x / w * 2.0 - 1.0, 1.0 - y / h * 2.0];
            out.extend_from_slice(&[clip[0].to_bits(), clip[1].to_bits()]);
            out.extend_from_slice(&[to_atlas[0] as u32, to_atlas[1] as u32, color]);
        }
    }
    out
}
