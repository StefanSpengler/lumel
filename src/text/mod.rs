//! Text: laying out UTF-8 text in a [`Font`] at a pixel size, and drawing it.
//!
//! [`layout`] turns text into placed glyphs: each line (split at newlines)
//! goes through `shape.rs` ("shape this run": characters -> glyphs with
//! kerning), then greedy wrapping at spaces and after hyphens when a width is
//! given (a word longer than the width breaks between letters), alignment,
//! and line spacing from the font (`hhea`: ascender - descender + line gap).
//! Every glyph starts on a whole pixel and every baseline is a whole pixel,
//! so a glyph always looks the same and the atlas never scales; a word moves
//! right by a pixel when rounding would take more than half of the space
//! before it (`place`). A character
//! the font lacks draws the font's glyph 0 if it has an outline, else a box.
//!
//! `atlas.rs` bakes each glyph once per (font, pixel size) into an atlas
//! ([`Glyphs`] keeps them); `draw.rs` blends text over a finished picture
//! with integer math that the graphics card repeats exactly (see [`draw()`]).
//!
//! The engine ships no font: a game loads its own `.ttf` (`Font::load(path)`,
//! `Font::parse(bytes)`), as many as it likes; `Font::id` (FNV-1a of the
//! bytes) keys caches. Pictures and tests use `scenes/fonts/strokes.ttf`,
//! made in code by `tests/font_file.rs`.
//!
//! - **Lay out**: `layout(&font, px, text, max_width, align)` -> [`Layout`]
//!   (`px` = em size in pixels). `Layout::size()` = (widest line, height) for
//!   sizing; `glyphs` are pen positions on whole pixels from the block's
//!   top-left, `lines` their baselines and widths. Unit-to-pixel maths is
//!   `units * px / units_per_em` in f64 (exact for whole sizes). A character
//!   the font lacks draws glyph 0 if it has an outline, else `MISSING` (a
//!   hollow box).
//! - **Draw**: [`Glyphs`] (keep one; every (font, px) atlas, each glyph baked
//!   once; call `next_frame` once a frame, as UI frames do, so sizes no longer
//!   drawn are let go) and a list of `TextDraw { layout, x, y, color: 0xRRGGBB, alpha }`,
//!   drawn in order over the finished picture (after post and boxes):
//!   `Renderer::draw_text(&mut glyphs, &items)` (CPU, after `render`) or
//!   `D3d12Renderer::draw_text(&mut glyphs, &items)?` (after `render` or
//!   `show_pixels`, before `present`/`pixels`). The rule (`draw.rs`): within
//!   one draw, glyph coverage adds up per pixel, capped at 255;
//!   `k = (sum * alpha + 127) / 255`; each 8-bit sRGB channel becomes
//!   `(c*k + d*(255-k) + 127) / 255`. The card does the same integer maths
//!   (`ps_text`; sums in an R32_FLOAT target with additive blending, which is
//!   exact for whole numbers), so text matches the CPU to the bit:
//!   `tests/text.rs` asserts 0 differing pixels on the card and on WARP.
//!   Frames without text never touch the text pass.
//! - **Real shaping later** replaces only `shape::shape` (1 char -> 1 glyph
//!   plus kerning today); wrapping, alignment and drawing read its output.
//!
//! Files: `mod.rs` (layout -> Layout: glyphs on whole pixels, lines, size();
//! greedy wrapping, alignment, line height from hhea), `shape.rs` ("shape
//! this run": 1 char -> 1 glyph, kerning; `MISSING`, the engine's box for a
//! character the font lacks), `atlas.rs` (Atlas: one per font + pixel size,
//! glyphs baked on first use, shelves, version; Glyphs: every atlas),
//! `draw.rs` (TextDraw, quads, draw: the blend rule), `tests.rs` (positions,
//! wrapping, alignment, the box, atlas, blending by hand).
//! `tests/text_speed.rs` (ignored) times font parsing, atlas baking at 18, 32
//! and 64 px, layout and the CPU draw of a paragraph (`LUMEL_SPEED_FONT=FILE`
//! for another font).
//!
//! ```no_run
//! use lumel::font::Font;
//! use lumel::text::{self, Align, Glyphs, TextDraw};
//! let font = Font::load("scenes/fonts/strokes.ttf").unwrap();
//! let block = text::layout(&font, 32.0, "Score: 3", None, Align::Left);
//! let (w, h) = block.size();
//! let mut glyphs = Glyphs::default();
//! let mut pixels = vec![0u32; 640 * 360];
//! text::draw(&mut pixels, 640, 360, &mut glyphs, &[TextDraw::new(&block, 16, 16, 0xffffff)]);
//! # let _ = (w, h);
//! ```

mod atlas;
mod draw;
pub mod shape;

pub use atlas::{Atlas, Entry, Glyphs, KEEP_FRAMES, MOST_ATLASES, MOST_TOTAL_BYTES};
pub(crate) use draw::clip;
pub use draw::{draw, quads, Quad, TextDraw};
pub use shape::MISSING;

use crate::font::Font;
use shape::Shaped;

/// Where each line sits across the block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

impl Align {
    pub fn from_name(name: &str) -> Option<Align> {
        match name {
            "left" => Some(Align::Left),
            "center" | "centre" => Some(Align::Center),
            "right" => Some(Align::Right),
            _ => None,
        }
    }
}

/// One glyph placed in a block: its pen position on its baseline, in whole
/// pixels from the block's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// A glyph of the font, or [`MISSING`] (the box).
    pub glyph: u32,
    pub x: i32,
    pub y: i32,
}

/// One line of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Pixels from the block's left edge to where the line starts (alignment).
    pub x: i32,
    /// The baseline, in pixels from the block's top.
    pub baseline: i32,
    /// From the first glyph's pen to the last glyph's advance, trailing spaces left out.
    pub width: u32,
    /// The line's glyphs in [`Layout::glyphs`].
    pub glyphs: std::ops::Range<usize>,
}

/// Laid-out text: what [`layout`] gives and [`draw()`] draws.
#[derive(Clone, Debug)]
pub struct Layout {
    pub font: Font,
    /// The em size in pixels (like a CSS font-size).
    pub px: f32,
    pub glyphs: Vec<Placed>,
    pub lines: Vec<Line>,
    /// The width lines are aligned in: the wrap width if given, else the widest line.
    pub box_width: u32,
    /// Lines times the line height, rounded to a whole pixel.
    pub height: u32,
}

impl Layout {
    /// (widest line, height) in pixels: what the text needs, for sizing panels.
    pub fn size(&self) -> (u32, u32) {
        (self.lines.iter().map(|l| l.width).max().unwrap_or(0), self.height)
    }

    /// The line height in pixels (not rounded).
    pub fn line_height(&self) -> f32 {
        self.font.line_height() as f32 * self.font.scale(self.px)
    }
}

/// How lines are spaced and cut, beyond the font and size: what
/// [`layout_styled`] takes. The default is the font's own spacing, nothing cut.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    /// Lines break to fit the width. Off, the width only aligns lines and,
    /// with `ellipsis`, cuts a line wider than it.
    pub wrap: bool,
    /// Pixels from one baseline to the next, the text centred in each line;
    /// `None`: the font's own (`hhea`).
    pub line_height: Option<f32>,
    /// Pixels added after every glyph (negative pulls them together).
    pub letter_spacing: f32,
    /// At most this many lines; the rest is dropped.
    pub max_lines: Option<u32>,
    /// A cut line ends in "…" (three dots if the font has no "…"), shortened
    /// until it fits the width: the last line kept by `max_lines`, or without
    /// `wrap` any line wider than the width.
    pub ellipsis: bool,
}

/// Lays out `text` in `font` with an em of `px` pixels. With `max_width`,
/// lines wrap to fit it; `align` places each line in `max_width` (or in the
/// widest line's width without one). `\n` (or `\r\n`) starts a new line.
pub fn layout(font: &Font, px: f32, text: &str, max_width: Option<f32>, align: Align) -> Layout {
    layout_styled(font, px, text, max_width, align, &Style { wrap: true, ..Style::default() })
}

/// [`layout`] with a [`Style`]: `width` wraps lines only with `style.wrap`.
pub fn layout_styled(font: &Font, px: f32, text: &str, width: Option<f32>, align: Align, style: &Style) -> Layout {
    assert!(px.is_finite() && px > 0.0, "text needs a pixel size above 0, got {px}");
    let em = font.units_per_em() as f64;
    // Multiplied first, in f64, so whole units at whole sizes land exactly (as in `font::raster`).
    let to_px = |units: f64| units * px as f64 / em;
    let to_units = |pixels: f64| pixels * em / px as f64;
    let snap = |v: f64| (v + 0.5).floor() as i32;
    let space = to_units(style.letter_spacing as f64);
    let max = width.map(|w| to_units(w as f64));
    let mut lines: Vec<(Vec<Shaped>, bool)> = Vec::new();
    for paragraph in text.split('\n') {
        let shaped = shape::shape(font, paragraph.strip_suffix('\r').unwrap_or(paragraph));
        for line in wrap(&shaped, max.filter(|_| style.wrap), space) {
            let wide = !style.wrap && max.is_some_and(|m| line_units(line, space) > m);
            lines.push((line.to_vec(), wide));
        }
    }
    if let Some(n) = style.max_lines.map(|n| n.max(1) as usize).filter(|&n| lines.len() > n) {
        lines.truncate(n);
        lines[n - 1].1 = true;
    }
    if style.ellipsis {
        for (line, _) in lines.iter_mut().filter(|l| l.1) {
            ellipsize(font, line, max, space);
        }
    }
    let lines: Vec<(Vec<Shaped>, u32)> = lines
        .into_iter()
        .map(|(line, _)| {
            let width = to_px(line_units(&line, space)).ceil().clamp(0.0, u32::MAX as f64) as u32;
            (line, width)
        })
        .collect();
    let box_width = match width {
        Some(w) => w.ceil().max(0.0) as u32,
        None => lines.iter().map(|l| l.1).max().unwrap_or(0),
    };
    let line_height = font.line_height() as f64;
    let ascender = font.ascender() as f64;
    let baseline = |n: usize| match style.line_height {
        None => snap(to_px(ascender + n as f64 * line_height)),
        Some(h) => snap(to_px(ascender) + (h as f64 - to_px(line_height)) / 2.0 + n as f64 * h as f64),
    };
    let mut glyphs = Vec::new();
    let mut out_lines = Vec::with_capacity(lines.len());
    for (n, (line, width)) in lines.iter().enumerate() {
        let (xs, moved) = place(line, space, to_px);
        let width = *width + moved;
        let x = match align {
            Align::Left => 0,
            Align::Center => (box_width as i32 - width as i32).div_euclid(2),
            Align::Right => box_width as i32 - width as i32,
        };
        let baseline = baseline(n);
        let start = glyphs.len();
        for (g, gx) in line.iter().zip(xs) {
            glyphs.push(Placed { glyph: g.glyph, x: x + gx, y: baseline });
        }
        out_lines.push(Line { x, baseline, width, glyphs: start..glyphs.len() });
    }
    let height = match style.line_height {
        None => snap(to_px(lines.len() as f64 * line_height)),
        Some(h) => snap(lines.len() as f64 * h as f64),
    };
    Layout { font: font.clone(), px, glyphs, lines: out_lines, box_width, height: height.max(0) as u32 }
}

/// Each glyph's pen on a whole pixel from the line's start, and how many
/// pixels the last word was moved right. A glyph goes to its exact pen,
/// rounded; but rounding the letters on both sides of a space can take a
/// whole pixel from it, which at UI sizes is most of a 2 to 3 px space and
/// runs the words together ("asone"). So a word whose first letter would sit
/// more than half the spaces' width short of exact (counted from the
/// letter before the spaces, where it was drawn) moves right, as a whole,
/// just enough; the next word starts again from its exact pen.
fn place(line: &[Shaped], space: f64, to_px: impl Fn(f64) -> f64) -> (Vec<i32>, u32) {
    let mut xs = Vec::with_capacity(line.len());
    let (mut pen, mut moved) = (0.0, 0);
    let mut before: Option<(i32, f64)> = None; // the last letter: where it is drawn, its exact pen
    let mut gap: Option<f64> = None; // the spaces since it, in font units
    for g in line {
        let mut x = (to_px(pen) + 0.5).floor() as i32;
        if g.ch == ' ' {
            *gap.get_or_insert(0.0) += (g.advance + g.kern) as f64 + space;
        } else {
            if let (Some((at, from)), Some(spaces)) = (before, gap.take()) {
                let least = at + (to_px(pen - from) - to_px(spaces) / 2.0).ceil() as i32;
                moved = (least - x).max(0);
            }
            x += moved;
            before = Some((x, pen));
        }
        xs.push(x);
        pen += (g.advance + g.kern) as f64 + space;
    }
    (xs, moved as u32)
}

/// Ends `line` in "…" (or "..."), dropping glyphs from its end (and the
/// spaces before the dots) until it fits `max` font units, if given.
fn ellipsize(font: &Font, line: &mut Vec<Shaped>, max: Option<f64>, space: f64) {
    let dots = shape::shape(font, if font.glyph('\u{2026}').is_some() { "\u{2026}" } else { "..." });
    let dots_width = line_units(&dots, space);
    loop {
        while line.last().is_some_and(|g| g.ch == ' ') {
            line.pop();
        }
        let width = line.iter().map(|g| (g.advance + g.kern) as f64 + space).sum::<f64>();
        let last_kern = line.last().map_or(0.0, |g| g.kern as f64);
        if line.is_empty() || max.map_or(true, |m| width - last_kern + dots_width <= m) {
            break;
        }
        line.pop();
    }
    if let Some(last) = line.last_mut() {
        last.kern = 0;
    }
    line.extend(dots);
}

/// From the first glyph's pen to the end of the last glyph that isn't a
/// space, in font units (the last glyph's own advance, without kerning),
/// with `space` after every glyph before it.
fn line_units(line: &[Shaped], space: f64) -> f64 {
    let Some(last) = line.iter().rposition(|g| g.ch != ' ') else { return 0.0 };
    line[..last].iter().map(|g| (g.advance + g.kern) as f64 + space).sum::<f64>() + line[last].advance as f64
}

/// Greedy wrapping: as many glyphs per line as fit in `max` font units,
/// breaking after a space (the spaces hang past the end) or a hyphen; a word
/// too long for a line breaks between letters. No width: one line.
fn wrap(shaped: &[Shaped], max: Option<f64>, space: f64) -> Vec<&[Shaped]> {
    let Some(max) = max else { return vec![shaped] };
    let mut lines = Vec::new();
    let mut start = 0;
    while start < shaped.len() {
        let mut end = start; // one past the last glyph that fits
        let mut brk = None; // the last place a line may end
        let mut pen = 0.0;
        let mut i = start;
        while i < shaped.len() {
            let g = shaped[i];
            let fits = g.ch == ' ' || pen + g.advance as f64 <= max;
            if !fits {
                break;
            }
            pen += (g.advance + g.kern) as f64 + space;
            i += 1;
            if g.ch != ' ' {
                end = i;
            }
            if g.ch == '-' || (g.ch == ' ' && shaped.get(i).is_some_and(|n| n.ch != ' ')) {
                brk = Some(i);
            }
        }
        let cut = if i == shaped.len() {
            shaped.len()
        } else {
            match brk {
                Some(b) => b,
                None => end.max(start + 1), // a word longer than the line: at least one glyph
            }
        };
        lines.push(&shaped[start..cut]);
        start = cut;
    }
    if lines.is_empty() {
        lines.push(&shaped[..0]);
    }
    lines
}

#[cfg(test)]
mod tests;
