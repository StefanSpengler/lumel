//! The one place UI text is measured and drawn. For now it uses the 3x5
//! pixel font of `canvas::font`, scaled to whole pixels, and only checks that
//! a declared font file can be read; swapping in real fonts changes this file
//! alone. The rule: a font of `px` pixels draws each font pixel as a square
//! `cell = max(1, round(px / 7))` wide; a character is 3 cells wide plus 1
//! between characters, a line is 7 cells tall with the letters 1 cell down.
//! A character the font lacks, or any text whose font file is missing or
//! unreadable, draws as a box outline (never a crash).

use super::draw::Quad;
use crate::canvas::font;

/// A font a UI file declares: its name, its file and the file's bytes
/// (`None` if it can't be read: its text draws as boxes).
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub name: String,
    /// The file, as found from the UI file's folder.
    pub path: std::path::PathBuf,
    pub bytes: Option<Vec<u8>>,
}

impl Font {
    /// Reads the font file at `path`.
    pub fn load(name: &str, path: std::path::PathBuf) -> Font {
        let bytes = std::fs::read(&path).ok().filter(|b| !b.is_empty());
        Font { name: name.to_string(), path, bytes }
    }

    /// Why the file can't be used, or `None` if it can.
    pub fn problem(path: &std::path::Path) -> Option<String> {
        match std::fs::read(path) {
            Ok(bytes) if bytes.is_empty() => Some("is empty".into()),
            Ok(_) => None,
            Err(e) => Some(format!("can't be read ({e})")),
        }
    }
}

/// Pixels per font pixel at `px`.
pub fn cell(px: f32) -> i32 {
    ((px / 7.0).round() as i32).max(1)
}

/// Width and height of `text` at `px` pixels, in pixels.
pub fn measure(_font: Option<&Font>, px: f32, text: &str) -> (i32, i32) {
    let c = cell(px);
    let n = text.chars().count() as i32;
    ((n * 4 - 1).max(0) * c, 7 * c)
}

/// Adds the quads of `text` at `px` pixels with its top-left corner at `at`.
pub fn draw(font: Option<&Font>, px: f32, text: &str, at: (i32, i32), color: [u8; 4], out: &mut Vec<Quad>) {
    let c = cell(px);
    let usable = font.is_some_and(|f| f.bytes.is_some());
    let top = at.1 + c;
    for (i, ch) in text.chars().enumerate() {
        let left = at.0 + i as i32 * 4 * c;
        if usable && font::has(ch) {
            for (row, bits) in font::glyph(ch).iter().enumerate() {
                for col in 0..font::WIDTH as i32 {
                    if bits & (1 << (font::WIDTH as i32 - 1 - col)) != 0 {
                        let (x, y) = (left + col * c, top + row as i32 * c);
                        out.push(Quad { x0: x, y0: y, x1: x + c, y1: y + c, rgba: color });
                    }
                }
            }
        } else if ch != ' ' {
            // A missing character: the outline of its 3x5 box.
            let (x0, y0, x1, y1) = (left, top, left + 3 * c, top + 5 * c);
            out.push(Quad { x0, y0, x1, y1: y0 + c, rgba: color });
            out.push(Quad { x0, y0: y1 - c, x1, y1, rgba: color });
            out.push(Quad { x0, y0: y0 + c, x1: x0 + c, y1: y1 - c, rgba: color });
            out.push(Quad { x0: x1 - c, y0: y0 + c, x1, y1: y1 - c, rgba: color });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        Font { name: "f".into(), path: "f.ttf".into(), bytes: Some(vec![1]) }
    }

    #[test]
    fn text_is_measured_in_whole_cells() {
        assert_eq!((cell(32.0), cell(1.0), cell(52.5)), (5, 1, 8));
        assert_eq!(measure(Some(&font()), 32.0, "Play"), ((4 * 4 - 1) * 5, 35));
        assert_eq!(measure(None, 32.0, ""), (0, 35), "an empty line is still a line tall");
    }

    #[test]
    fn letters_draw_their_pixels_and_missing_ones_a_box() {
        let mut out = Vec::new();
        draw(Some(&font()), 7.0, "I", (10, 20), [1, 2, 3, 255], &mut out);
        assert_eq!(out.len(), 3 + 1 + 1 + 1 + 3, "the pixels of an I");
        assert_eq!(out[0], Quad { x0: 10, y0: 21, x1: 11, y1: 22, rgba: [1, 2, 3, 255] }, "one cell down");
        let mut boxes = Vec::new();
        draw(None, 7.0, "I ?", (0, 0), [9, 9, 9, 255], &mut boxes);
        assert_eq!(boxes.len(), 8, "no font: every character but the space is a box");
        assert!(boxes.iter().all(|q| q.x0 >= 0 && q.x1 <= 11 && q.y0 >= 1 && q.y1 <= 6));
    }
}
