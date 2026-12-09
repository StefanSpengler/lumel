//! Drawing laid-out text over a finished picture (after post-processing).
//!
//! The rule, the same on both renderers (the graphics card's `ps_text_*` in
//! `gpu/shaders.hlsl` does this exact integer math):
//! - Each [`TextDraw`] is drawn in list order over what is there.
//! - Within one, the coverage of its glyphs adds up per pixel (two glyphs
//!   sharing an edge pixel fill it), capped at 255.
//! - That coverage times the draw's alpha: `k = (min(sum, 255) * alpha + 127) / 255`.
//! - Each channel of the 8-bit sRGB picture becomes
//!   `(color * k + picture * (255 - k) + 127) / 255`: blended in display
//!   (sRGB) space, no gamma conversion.
//!
//! Glyphs land on whole pixels and read the atlas one texel per pixel, so
//! nothing is filtered and the card can match the CPU to the bit.

use super::atlas::Glyphs;
use super::Layout;

/// One block of text to draw: its top-left corner in pixels, its color
/// (`0x00RRGGBB`) and opacity (255 = solid).
#[derive(Clone, Copy, Debug)]
pub struct TextDraw<'a> {
    pub layout: &'a Layout,
    pub x: i32,
    pub y: i32,
    pub color: u32,
    pub alpha: u8,
    /// Only pixels inside this rectangle (x0, y0, x1, y1) are drawn: glyph
    /// quads are cut to it before either renderer sees them.
    pub clip: Option<[i32; 4]>,
}

impl<'a> TextDraw<'a> {
    /// Solid text of `color` with its block's top-left at (`x`, `y`).
    pub fn new(layout: &'a Layout, x: i32, y: i32, color: u32) -> Self {
        TextDraw { layout, x, y, color, alpha: 255, clip: None }
    }
}

/// One glyph's rectangle on the picture and where it is in its atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quad {
    /// Which [`TextDraw`] it belongs to.
    pub item: usize,
    /// Its atlas, an index into [`Glyphs::atlases`].
    pub atlas: usize,
    /// Top-left on the picture (may be off it), and size.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Top-left in the atlas.
    pub atlas_x: u32,
    pub atlas_y: u32,
}

/// Every glyph of `items` that has pixels, in order, baking any glyph not
/// yet in its atlas. Both renderers draw from this list.
pub fn quads(glyphs: &mut Glyphs, items: &[TextDraw]) -> Vec<Quad> {
    glyphs.start_draw();
    let out = quads_once(glyphs, items);
    // An atlas that filled up during this draw starts again empty and holds
    // only this draw's glyphs (once: if they alone don't fit, the rest draw nothing).
    if glyphs.empty_full() {
        return quads_once(glyphs, items);
    }
    out
}

fn quads_once(glyphs: &mut Glyphs, items: &[TextDraw]) -> Vec<Quad> {
    let mut out = Vec::new();
    for (item, d) in items.iter().enumerate() {
        let atlas = glyphs.atlas(&d.layout.font, d.layout.px);
        for g in &d.layout.glyphs {
            let e = glyphs.atlases[atlas].entry(g.glyph);
            if e.width == 0 {
                continue;
            }
            let q = Quad {
                item,
                atlas,
                x: d.x.saturating_add(g.x + e.left),
                y: d.y.saturating_add(g.y + e.top),
                width: e.width,
                height: e.height,
                atlas_x: e.x,
                atlas_y: e.y,
            };
            match d.clip {
                None => out.push(q),
                Some(c) => out.extend(cut(q, c)),
            }
        }
    }
    out
}

/// The part of `q` inside rectangle `c` (x0, y0, x1, y1), reading the same atlas texels.
fn cut(q: Quad, c: [i32; 4]) -> Option<Quad> {
    let x0 = (q.x as i64).max(c[0] as i64);
    let y0 = (q.y as i64).max(c[1] as i64);
    let x1 = (q.x as i64 + q.width as i64).min(c[2] as i64);
    let y1 = (q.y as i64 + q.height as i64).min(c[3] as i64);
    (x0 < x1 && y0 < y1).then(|| Quad {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        atlas_x: q.atlas_x + (x0 - q.x as i64) as u32,
        atlas_y: q.atlas_y + (y0 - q.y as i64) as u32,
        ..q
    })
}

/// The part of `quad` on a `width` x `height` picture: (x0, y0, x1, y1), or None.
pub(crate) fn clip(q: &Quad, width: usize, height: usize) -> Option<(usize, usize, usize, usize)> {
    let x0 = q.x.max(0) as i64;
    let y0 = q.y.max(0) as i64;
    let x1 = (q.x as i64 + q.width as i64).min(width as i64);
    let y1 = (q.y as i64 + q.height as i64).min(height as i64);
    (x0 < x1 && y0 < y1).then_some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
}

/// The blend of one channel: `color` over `under` with weight `k` (0-255).
pub fn blend(color: u32, under: u32, k: u32) -> u32 {
    (color * k + under * (255 - k) + 127) / 255
}

/// Draws `items` over `pixels` (`0x00RRGGBB`, `width` x `height`, rows from the top).
pub fn draw(pixels: &mut [u32], width: usize, height: usize, glyphs: &mut Glyphs, items: &[TextDraw]) {
    assert_eq!(pixels.len(), width * height, "picture has the wrong size");
    let quads = quads(glyphs, items);
    let mut start = 0;
    let mut sum: Vec<u32> = Vec::new();
    while start < quads.len() {
        let item = quads[start].item;
        let end = start + quads[start..].iter().take_while(|q| q.item == item).count();
        let mine = &quads[start..end];
        start = end;
        // The draw's rectangle on the picture, and its glyphs' coverage added up in it.
        let Some((x0, y0, x1, y1)) = mine
            .iter()
            .filter_map(|q| clip(q, width, height))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        else {
            continue;
        };
        let w = x1 - x0;
        sum.clear();
        sum.resize(w * (y1 - y0), 0);
        for q in mine {
            let Some((qx0, qy0, qx1, qy1)) = clip(q, width, height) else { continue };
            let atlas = &glyphs.atlases[q.atlas];
            for y in qy0..qy1 {
                let ay = q.atlas_y + (y as i64 - q.y as i64) as u32;
                for x in qx0..qx1 {
                    let ax = q.atlas_x + (x as i64 - q.x as i64) as u32;
                    sum[(y - y0) * w + x - x0] += atlas.at(ax, ay) as u32;
                }
            }
        }
        let d = &items[item];
        let (r, g, b) = (d.color >> 16 & 255, d.color >> 8 & 255, d.color & 255);
        for y in y0..y1 {
            for x in x0..x1 {
                let s = sum[(y - y0) * w + x - x0];
                if s == 0 {
                    continue; // blend with k = 0 gives the picture back exactly
                }
                let k = (s.min(255) * d.alpha as u32 + 127) / 255;
                let p = &mut pixels[y * width + x];
                let (pr, pg, pb) = (*p >> 16 & 255, *p >> 8 & 255, *p & 255);
                *p = blend(r, pr, k) << 16 | blend(g, pg, k) << 8 | blend(b, pb, k);
            }
        }
    }
}
