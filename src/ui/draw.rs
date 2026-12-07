//! What the UI draws: a [`Frame`] of pixel-aligned rectangles ([`Quad`]),
//! each one color with alpha, and text blocks, in element order, over the
//! finished picture (after post-processing). Text follows the engine's text
//! rule (`text::draw`); the rectangles' rule, the same on both renderers: per 8-bit
//! sRGB channel, `out = round((src * a + dst * (255 - a)) / 255)` with `a` in
//! 0..=255. The CPU does it here ([`paint`]) in whole numbers; the graphics
//! card's blender computes the same in floats (`gpu/ui.rs`), and since that
//! quotient is never exactly halfway between two levels, both round alike.

use super::layout::Laid;
use super::state::UiState;
use super::text_adapter;
use super::{Kind, Ui};
use crate::text::{Glyphs, Layout, TextDraw};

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

/// One block of UI text: laid out at its final size, its top-left corner,
/// color (`0x00RRGGBB`) and opacity.
#[derive(Clone, Debug)]
pub struct Text {
    pub layout: Layout,
    pub x: i32,
    pub y: i32,
    pub color: u32,
    pub alpha: u8,
}

impl Text {
    pub fn draw(&self) -> TextDraw<'_> {
        TextDraw { layout: &self.layout, x: self.x, y: self.y, color: self.color, alpha: self.alpha }
    }
}

/// A run of one kind of drawing; a frame is runs in order.
#[derive(Clone, Debug)]
pub enum Part {
    Panels(Vec<Quad>),
    Text(Vec<Text>),
}

/// Everything the UI draws over one picture, in order: every element's
/// fill, then its text, then its children, screen by screen from the bottom
/// of the stack. So a later panel covers earlier text, and a parent's text
/// lies under its children. Runs of the same kind go in one [`Part`].
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub parts: Vec<Part>,
}

impl Frame {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    fn panel(&mut self, q: Quad) {
        match self.parts.last_mut() {
            Some(Part::Panels(qs)) => qs.push(q),
            _ => self.parts.push(Part::Panels(vec![q])),
        }
    }

    fn text(&mut self, t: Text) {
        match self.parts.last_mut() {
            Some(Part::Text(ts)) => ts.push(t),
            _ => self.parts.push(Part::Text(vec![t])),
        }
    }

    /// Every panel, in order (tests and the text-free cases).
    pub fn panels(&self) -> impl Iterator<Item = &Quad> {
        self.parts.iter().flat_map(|p| match p {
            Part::Panels(qs) => qs.as_slice(),
            Part::Text(_) => &[],
        })
    }
}

/// Draws `frame` onto `pixels` (`0x00RRGGBB`, `width` x `height`): panels by
/// [`paint`], text by [`crate::text::draw()`], glyphs baked once into `glyphs`.
pub fn draw_frame(frame: &Frame, pixels: &mut [u32], width: usize, height: usize, glyphs: &mut Glyphs) {
    for part in &frame.parts {
        match part {
            Part::Panels(qs) => paint(qs, pixels, width, height),
            Part::Text(ts) => {
                let items: Vec<TextDraw> = ts.iter().map(Text::draw).collect();
                crate::text::draw(pixels, width, height, glyphs, &items);
            }
        }
    }
}

/// What every shown screen draws, from a layout of `ui` (see [`Frame`]).
pub fn frame(ui: &Ui, state: &UiState, laid: &[Laid]) -> Frame {
    let mut out = Frame::default();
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
                out.panel(Quad { x0, y0, x1, y1, rgba: c });
            }
            if let Some(text) = at.text.as_deref().filter(|t| !t.trim().is_empty()) {
                let default = match is_focused && node.focus_color.is_none() {
                    true => FOCUSED_TEXT,
                    false => TEXT,
                };
                let [r, g, b, a] = rgba8(node.text_color.unwrap_or(default));
                let font = node.font.map(|f| &ui.fonts[f]);
                let layout = text_adapter::block(font, at.text_px, text);
                let color = (r as u32) << 16 | (g as u32) << 8 | b as u32;
                out.text(Text { layout, x: at.text_at.0, y: at.text_at.1, color, alpha: a });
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
        assert_eq!((px[0], px[4 + 1], px[2 * 4 + 3]), (0xff0000, 0x0000ff, 0x0000ff));
        assert_eq!(px[2 * 4], 0x333333, "a fifth of white over black");
        assert_eq!(px[3], 0, "outside every quad");
    }
}
