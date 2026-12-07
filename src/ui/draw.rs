//! What the UI draws: a list of pixel-aligned rectangles ([`Quad`]), each
//! one color with alpha, in order, over the finished picture (after
//! post-processing). The blend rule, the same on both renderers: per 8-bit
//! sRGB channel, `out = round((src * a + dst * (255 - a)) / 255)` with `a` in
//! 0..=255. The CPU does it here ([`paint`]) in whole numbers; the graphics
//! card's blender computes the same in floats (`gpu/ui.rs`), and since that
//! quotient is never exactly halfway between two levels, both round alike.

use super::layout::Laid;
use super::state::UiState;
use super::text_adapter;
use super::{Kind, Ui};

/// One filled rectangle in pixels: columns `x0..x1`, rows `y0..y1`, and its
/// color as 8-bit sRGB with alpha (255 = opaque).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quad {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub rgba: [u8; 4],
}

/// A 0..1 color from a file as 8-bit (sRGB as written, like the picture).
pub fn rgba8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// One channel of the blend rule.
pub fn blend(src: u8, dst: u8, a: u8) -> u8 {
    let (s, d, a) = (src as u32, dst as u32, a as u32);
    ((s * a + d * (255 - a) + 127) / 255) as u8
}

/// Blends `quads` in order onto `pixels` (`0x00RRGGBB`, `width` x `height`);
/// the parts outside are skipped.
pub fn paint(quads: &[Quad], pixels: &mut [u32], width: usize, height: usize) {
    assert_eq!(pixels.len(), width * height, "picture has the wrong size");
    for q in quads {
        let (x0, x1) = (q.x0.clamp(0, width as i32) as usize, q.x1.clamp(0, width as i32) as usize);
        let (y0, y1) = (q.y0.clamp(0, height as i32) as usize, q.y1.clamp(0, height as i32) as usize);
        let [r, g, b, a] = q.rgba;
        if a == 0 || x0 >= x1 {
            continue;
        }
        for row in y0..y1 {
            for p in &mut pixels[row * width + x0..row * width + x1] {
                let (dr, dg, db) = ((*p >> 16) as u8, (*p >> 8) as u8, *p as u8);
                *p = (blend(r, dr, a) as u32) << 16 | (blend(g, dg, a) as u32) << 8 | blend(b, db, a) as u32;
            }
        }
    }
}

/// Default colors: a dark see-through button, a bright one when focused, white text.
pub const BUTTON: [f32; 4] = [0.08, 0.09, 0.12, 0.82];
pub const FOCUSED: [f32; 4] = [0.95, 0.72, 0.2, 1.0];
pub const TEXT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// Text on a focused button with the default focus color: dark, to read on it.
pub const FOCUSED_TEXT: [f32; 4] = [0.06, 0.06, 0.08, 1.0];
pub const IMAGE: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

/// The quads of every shown screen, bottom of the stack first, each in file
/// order (a parent before its children), from a layout of `ui`.
pub fn quads(ui: &Ui, state: &UiState, laid: &[Laid]) -> Vec<Quad> {
    let mut out = Vec::new();
    let focused = state.focused(ui);
    for &screen in &state.stack {
        for (i, node) in ui.nodes.iter().enumerate().filter(|(_, n)| n.screen == screen) {
            let at = &laid[i];
            let [x0, y0, x1, y1] = at.rect;
            let is_focused = focused == Some(i);
            let fill = match (node.kind, is_focused) {
                (Kind::Button, true) => Some(node.focus_color.unwrap_or(FOCUSED)),
                (Kind::Button, false) => Some(node.color.unwrap_or(BUTTON)),
                (Kind::Image, _) => Some(node.color.unwrap_or(IMAGE)),
                _ => node.color,
            };
            if let Some(c) = fill.map(rgba8).filter(|c| c[3] > 0) {
                out.push(Quad { x0, y0, x1, y1, rgba: c });
            }
            if let Some(text) = &at.text {
                let default = match is_focused && node.focus_color.is_none() {
                    true => FOCUSED_TEXT,
                    false => TEXT,
                };
                let color = rgba8(node.text_color.unwrap_or(default));
                let font = node.font.map(|f| &ui.fonts[f]);
                text_adapter::draw(font, at.text_px, text, at.text_at, color, &mut out);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blend_rule_rounds_to_the_nearest_level_and_keeps_the_ends() {
        assert_eq!(blend(200, 50, 255), 200, "opaque");
        assert_eq!(blend(200, 50, 0), 50, "clear");
        // (255 * 128 + 0 * 127) / 255 = 128 exactly; (100 * 77 + 200 * 178) / 255 = 169.80 -> 170.
        assert_eq!((blend(255, 0, 128), blend(100, 200, 77)), (128, 170));
        for (s, d, a) in [(0u8, 255u8, 1u8), (13, 250, 99), (255, 255, 7), (90, 91, 200)] {
            let exact = (s as f64 * a as f64 + d as f64 * (255.0 - a as f64)) / 255.0;
            assert_eq!(blend(s, d, a), exact.round() as u8, "{s} {d} {a}");
        }
    }

    #[test]
    fn painting_clips_to_the_picture_and_goes_in_order() {
        let mut px = vec![0x000000; 4 * 3];
        let quads = [
            Quad { x0: -5, y0: -5, x1: 2, y1: 2, rgba: [255, 0, 0, 255] },
            Quad { x0: 1, y0: 1, x1: 9, y1: 9, rgba: [0, 0, 255, 255] },
            Quad { x0: 0, y0: 2, x1: 1, y1: 3, rgba: [255, 255, 255, 51] },
        ];
        paint(&quads, &mut px, 4, 3);
        assert_eq!((px[0], px[1 * 4 + 1], px[2 * 4 + 3]), (0xff0000, 0x0000ff, 0x0000ff));
        assert_eq!(px[2 * 4], 0x333333, "a fifth of white over black");
        assert_eq!(px[3], 0, "outside every quad");
    }
}
