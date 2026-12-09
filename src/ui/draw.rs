//! What the UI draws: a [`Frame`] of pixel-aligned rectangles ([`Quad`]),
//! each one color with alpha, and text blocks, in element order, over the
//! finished picture (after post-processing). Text follows the engine's text
//! rule (`text::draw`); the rectangles' rule, the same on both renderers: per 8-bit
//! sRGB channel, `out = round((src * a + dst * (255 - a)) / 255)` with `a` in
//! 0..=255. The CPU does it here ([`paint`]) in whole numbers; the graphics
//! card's blender computes the same in floats (`gpu/ui.rs`), and since that
//! quotient is never exactly halfway between two levels, both round alike.

use super::shape::{paint_shapes, Atlas, Shape};
use super::text_adapter;
use crate::text::{Glyphs, Layout, TextDraw};
use std::sync::Arc;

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
        if a == 0 || x0 >= x1 || y0 >= y1 {
            continue;
        }
        // Every result of the rule for this quad, by the level under it: three lookups a pixel.
        let table =
            |s: u8, shift: u32| -> [u32; 256] { std::array::from_fn(|d| (blend(s, d as u8, a) as u32) << shift) };
        let (tr, tg, tb) = (table(r, 16), table(g, 8), table(b, 0));
        for row in y0..y1 {
            for p in &mut pixels[row * width + x0..row * width + x1] {
                *p = tr[(*p >> 16 & 0xff) as usize] | tg[(*p >> 8 & 0xff) as usize] | tb[(*p & 0xff) as usize];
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
    /// Shared with the UI's layout cache.
    pub layout: std::sync::Arc<Layout>,
    pub x: i32,
    pub y: i32,
    pub color: u32,
    pub alpha: u8,
    /// Every pixel its glyphs can cover, from (x, y) ([`text_adapter::ink`]).
    pub ink: text_adapter::Ink,
    /// Pixels outside this rectangle stay as they are (a `clip on` parent).
    pub clip: Option<[i32; 4]>,
}

impl Text {
    pub fn draw(&self) -> TextDraw<'_> {
        TextDraw { layout: &self.layout, x: self.x, y: self.y, color: self.color, alpha: self.alpha, clip: self.clip }
    }

    /// The pixels its glyphs can cover, inside its clip.
    fn bounds(&self) -> Option<[i32; 4]> {
        let [x0, y0, x1, y1] = self.ink?;
        let r = [self.x + x0, self.y + y0, self.x + x1, self.y + y1];
        match self.clip {
            Some(c) => super::emit::intersect(r, c),
            None => Some(r),
        }
    }

    /// Whether `q` overlaps any pixel its glyphs can cover.
    fn touches(&self, q: &Quad) -> bool {
        let Some([x0, y0, x1, y1]) = self.bounds() else { return false };
        q.x0 < x1 && x0 < q.x1 && q.y0 < y1 && y0 < q.y1
    }
}

/// A run of one kind of drawing; a frame is runs in order.
#[derive(Clone, Debug)]
pub enum Part {
    Panels(Vec<Quad>),
    Text(Vec<Text>),
    /// Rounded boxes, rings, shadows, gradients and images (`shape.rs`).
    Shapes(Vec<Shape>),
    /// Keeps the picture under this rectangle for the [`Part::Restore`] that ends the group.
    Save([i32; 4]),
    /// Mixes the last saved picture back in ([`super::shape::ShapeKind::Restore`]).
    Restore(Shape),
}

/// Everything the UI draws over one picture, in order: every element's
/// fill, then its text, then its children, screen by screen from the bottom
/// of the stack. So a later panel covers earlier text, and a parent's text
/// lies under its children. Runs of the same kind go in one [`Part`], and a
/// panel that touches no text since the last panels joins those (same
/// pixels, fewer passes).
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub parts: Vec<Part>,
    /// The UI's images, which image shapes read.
    pub atlas: Arc<Atlas>,
}

impl Frame {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The smallest rectangle holding every pixel the frame can change.
    pub fn bounds(&self) -> Option<[i32; 4]> {
        let join = |a: Option<[i32; 4]>, b: [i32; 4]| {
            Some(a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]))
        };
        let mut out = None;
        for part in &self.parts {
            match part {
                Part::Panels(qs) => qs.iter().for_each(|q| out = join(out, [q.x0, q.y0, q.x1, q.y1])),
                Part::Text(ts) => ts.iter().filter_map(Text::bounds).for_each(|b| out = join(out, b)),
                Part::Shapes(ss) => ss.iter().for_each(|s| out = join(out, s.area)),
                Part::Save(r) => out = join(out, *r),
                Part::Restore(s) => out = join(out, s.area),
            }
        }
        out
    }

    /// Adds `other`'s parts after these, joining runs of the same kind where they meet.
    pub(super) fn append(&mut self, other: Frame) {
        for part in other.parts {
            match (self.parts.last_mut(), part) {
                (Some(Part::Panels(a)), Part::Panels(b)) => a.extend(b),
                (Some(Part::Shapes(a)), Part::Shapes(b)) => a.extend(b),
                (Some(Part::Text(a)), Part::Text(b)) => a.extend(b),
                (_, part) => self.parts.push(part),
            }
        }
    }

    /// Adds a shape, to the shapes just before it if the last part is shapes.
    pub(super) fn shape(&mut self, s: Shape) {
        match self.parts.last_mut() {
            Some(Part::Shapes(ss)) => ss.push(s),
            _ => self.parts.push(Part::Shapes(vec![s])),
        }
    }

    /// Adds a panel. One that touches none of the text since the last panels
    /// joins those panels instead: drawing it before that text gives the
    /// same pixels, and the card then needs one text pass per screen, not one
    /// per element.
    pub(super) fn panel(&mut self, q: Quad) {
        if let [.., Part::Panels(qs), Part::Text(ts)] = self.parts.as_mut_slice() {
            if !ts.iter().any(|t| t.touches(&q)) {
                qs.push(q);
                return;
            }
        }
        match self.parts.last_mut() {
            Some(Part::Panels(qs)) => qs.push(q),
            _ => self.parts.push(Part::Panels(vec![q])),
        }
    }

    pub(super) fn text(&mut self, t: Text) {
        match self.parts.last_mut() {
            Some(Part::Text(ts)) => ts.push(t),
            _ => self.parts.push(Part::Text(vec![t])),
        }
    }

    /// Every panel, in order (tests and the text-free cases).
    pub fn panels(&self) -> impl Iterator<Item = &Quad> {
        self.parts.iter().flat_map(|p| match p {
            Part::Panels(qs) => qs.as_slice(),
            _ => &[],
        })
    }
}

/// `r` inside a `width` x `height` picture (maybe empty).
pub fn on_picture(r: [i32; 4], width: usize, height: usize) -> [i32; 4] {
    let (w, h) = (width as i32, height as i32);
    let [x0, y0] = [r[0].clamp(0, w), r[1].clamp(0, h)];
    [x0, y0, r[2].clamp(x0, w), r[3].clamp(y0, h)]
}

/// Draws `frame` onto `pixels` (`0x00RRGGBB`, `width` x `height`): panels by
/// [`paint`], text by [`crate::text::draw()`], glyphs baked once into
/// `glyphs`, shapes by [`paint_shapes`], groups by saving and restoring.
pub fn draw_frame(frame: &Frame, pixels: &mut [u32], width: usize, height: usize, glyphs: &mut Glyphs) {
    glyphs.next_frame();
    let mut saved: Vec<([i32; 4], Vec<u32>)> = Vec::new();
    // Cut to the picture; an image's texel maps lose the same columns and rows.
    let on = |s: &Shape| {
        let area = on_picture(s.area, width, height);
        let paint = match &s.paint {
            super::shape::Paint::Image { at, columns, rows, tint } => {
                let keep = |v: &[i32], from: i32, n: i32| -> Vec<i32> {
                    v.iter().skip(from as usize).take(n.max(0) as usize).copied().collect()
                };
                super::shape::Paint::Image {
                    at: *at,
                    columns: keep(columns, area[0] - s.area[0], area[2] - area[0]),
                    rows: keep(rows, area[1] - s.area[1], area[3] - area[1]),
                    tint: *tint,
                }
            }
            other => other.clone(),
        };
        Shape { area, paint, ..s.clone() }
    };
    for part in &frame.parts {
        match part {
            Part::Panels(qs) => paint(qs, pixels, width, height),
            Part::Text(ts) => {
                let items: Vec<TextDraw> = ts.iter().map(Text::draw).collect();
                crate::text::draw(pixels, width, height, glyphs, &items);
            }
            Part::Shapes(ss) => {
                let ss: Vec<Shape> = ss.iter().map(on).collect();
                paint_shapes(&ss, &frame.atlas, pixels, width, None);
            }
            Part::Save(r) => {
                let r = on_picture(*r, width, height);
                let mut rows = Vec::with_capacity(((r[2] - r[0]).max(0) * (r[3] - r[1]).max(0)) as usize);
                for y in r[1]..r[3] {
                    let start = y as usize * width;
                    rows.extend_from_slice(&pixels[start + r[0] as usize..start + r[2] as usize]);
                }
                saved.push((r, rows));
            }
            Part::Restore(s) => {
                let (r, under) = saved.pop().expect("every restore follows its save");
                paint_shapes(&[on(s)], &frame.atlas, pixels, width, Some((r, &under)));
            }
        }
    }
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

    #[test]
    fn a_panel_joins_the_last_panels_only_when_it_misses_the_text_between() {
        let font = text_adapter::Font::load("f", "scenes/fonts/strokes.ttf".into());
        let blocks = text_adapter::Blocks::default();
        let text = |x, y| {
            let (layout, ink) = text_adapter::inked(&blocks, Some(&font), 20.0, "Hi");
            Text { layout, x, y, color: 0xffffff, alpha: 255, ink, clip: None }
        };
        let quad = |x0, y0, x1, y1| Quad { x0, y0, x1, y1, rgba: [200, 30, 30, 160] };
        let mut frame = Frame::default();
        frame.panel(quad(0, 0, 200, 100));
        frame.text(text(10, 10));
        frame.panel(quad(120, 60, 190, 95)); // far from the text: joins the first panels
        frame.text(text(130, 65));
        frame.panel(quad(125, 60, 160, 90)); // over the second text: a new run, drawn after it
        let kinds: Vec<(char, usize)> = frame
            .parts
            .iter()
            .map(|p| match p {
                Part::Panels(q) => ('p', q.len()),
                Part::Text(t) => ('t', t.len()),
                _ => ('?', 0),
            })
            .collect();
        assert_eq!(kinds, [('p', 2), ('t', 2), ('p', 1)]);
        // The same pixels as drawing every element in its own run, in order.
        let mut joined = vec![0x203040; 200 * 100];
        draw_frame(&frame, &mut joined, 200, 100, &mut Glyphs::default());
        let one_by_one = Frame {
            parts: vec![
                Part::Panels(vec![quad(0, 0, 200, 100)]),
                Part::Text(vec![text(10, 10)]),
                Part::Panels(vec![quad(120, 60, 190, 95)]),
                Part::Text(vec![text(130, 65)]),
                Part::Panels(vec![quad(125, 60, 160, 90)]),
            ],
            ..Frame::default()
        };
        let mut separate = vec![0x203040; 200 * 100];
        draw_frame(&one_by_one, &mut separate, 200, 100, &mut Glyphs::default());
        assert!(joined == separate, "joining changes no pixel");
    }

    #[test]
    fn a_panel_counts_as_touching_text_exactly_where_its_glyphs_can_draw() {
        let font = text_adapter::Font::load("f", "scenes/fonts/strokes.ttf".into());
        let gone = text_adapter::Font::load("g", "no/such.ttf".into());
        let blocks = text_adapter::Blocks::default();
        for (font, words) in [(&font, "Hi, Ågj 100%"), (&gone, "boxes")] {
            let (layout, ink) = text_adapter::inked(&blocks, Some(font), 40.0, words);
            let [x0, y0, x1, y1] = ink.expect("draws something");
            let t = Text { layout, x: 300, y: 200, color: 0, alpha: 255, ink, clip: None };
            // Every glyph quad drawn lies inside the ink, and the ink is no bigger than they are.
            let quads = crate::text::quads(&mut Glyphs::default(), &[t.draw()]);
            let hull = quads.iter().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |a, q| {
                [a[0].min(q.x), a[1].min(q.y), a[2].max(q.x + q.width as i32), a[3].max(q.y + q.height as i32)]
            });
            assert_eq!(hull, [300 + x0, 200 + y0, 300 + x1, 200 + y1], "{words}");
            // A panel one pixel past the ink misses it; one on its edge pixel touches it.
            let q = |x0, y0, x1, y1| Quad { x0, y0, x1, y1, rgba: [0; 4] };
            let (l, top, r, b) = (hull[0], hull[1], hull[2], hull[3]);
            assert!(!t.touches(&q(r, top, r + 50, b)) && t.touches(&q(r - 1, top, r + 50, b)));
            assert!(!t.touches(&q(l - 50, top, l, b)) && t.touches(&q(l - 50, top, l + 1, b)));
            assert!(!t.touches(&q(l, top - 50, r, top)) && t.touches(&q(l, top - 50, r, top + 1)));
            assert!(!t.touches(&q(l, b, r, b + 50)) && t.touches(&q(l, b - 1, r, b + 50)));
        }
    }
}
