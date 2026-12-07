//! "Shape this run": the step from characters to glyphs. Today one character
//! is one glyph and kerning is applied here; real shaping (ligatures,
//! scripts that join, right-to-left) can replace this one function later
//! without touching wrapping, alignment or drawing, which only see its output.

use crate::font::Font;

/// The glyph for a character the font can't draw: a box drawn by the engine.
pub const MISSING: u32 = u32::MAX;

/// One shaped glyph, in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaped {
    /// A glyph of the font, or [`MISSING`].
    pub glyph: u32,
    /// Its own advance.
    pub advance: i32,
    /// The kerning between it and the glyph after it (0 for the last).
    pub kern: i32,
    /// The character it came from (for line breaking).
    pub ch: char,
}

/// The glyphs for one line of text (no newlines). Control characters other
/// than tab draw nothing; a tab is a space.
pub fn shape(font: &Font, text: &str) -> Vec<Shaped> {
    let mut out: Vec<Shaped> = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let ch = if ch == '\t' { ' ' } else { ch };
        if ch.is_control() {
            continue;
        }
        let glyph = match font.glyph(ch) {
            Some(g) => g as u32,
            // The font's own "missing" glyph if it draws one, else the engine's box.
            None if !font.outline(0).points.is_empty() => 0,
            None => MISSING,
        };
        out.push(Shaped { glyph, advance: advance(font, glyph), kern: 0, ch });
    }
    for i in 1..out.len() {
        let (a, b) = (out[i - 1].glyph, out[i].glyph);
        if a != MISSING && b != MISSING {
            out[i - 1].kern = font.kerning(a as u16, b as u16) as i32;
        }
    }
    out
}

/// A glyph's advance; the missing box is as wide as the font's glyph 0, or 0.6 em.
pub fn advance(font: &Font, glyph: u32) -> i32 {
    match glyph {
        MISSING => match font.advance(0) {
            0 => font.units_per_em() as i32 * 3 / 5,
            a => a as i32,
        },
        g => font.advance(g as u16) as i32,
    }
}
