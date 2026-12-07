//! The one place UI text meets the engine's text: fonts are read with
//! [`crate::font::Font`] and text is laid out with [`crate::text::layout`] at
//! its final pixel size (the screen's scale times the text-size setting), so
//! it is rasterized at that size, never stretched. A font file that is
//! missing or not a font draws every character as the missing-character box
//! (a built-in font with no glyphs stands in for it), never a crash.

use crate::text::{self, Align, Layout};

/// A font a UI file declares: its name, its file, and the font read from it
/// (`None` if it can't be: its text draws as boxes).
#[derive(Clone, Debug)]
pub struct Font {
    pub name: String,
    /// The file, as found from the UI file's folder.
    pub path: std::path::PathBuf,
    pub font: Option<crate::font::Font>,
}

impl PartialEq for Font {
    fn eq(&self, other: &Font) -> bool {
        self.name == other.name && self.path == other.path && self.font == other.font
    }
}

impl Font {
    /// Reads the font file at `path`.
    pub fn load(name: &str, path: std::path::PathBuf) -> Font {
        let font = std::fs::read(&path).ok().and_then(|bytes| crate::font::Font::parse(&bytes).ok());
        Font { name: name.to_string(), path, font }
    }

    /// Why the file can't be used, or `None` if it can.
    pub fn problem(path: &std::path::Path) -> Option<String> {
        match std::fs::read(path) {
            Ok(bytes) if bytes.is_empty() => Some("is empty".into()),
            Ok(bytes) => crate::font::Font::parse(&bytes).err().map(|e| format!("is not a usable font: {e}")),
            Err(e) => Some(format!("can't be read ({e})")),
        }
    }
}

/// `text` laid out in `font` (boxes without one) at `px` pixels, one line per `\n`.
pub fn block(font: Option<&Font>, px: f32, text: &str) -> Layout {
    let font = font.and_then(|f| f.font.as_ref()).unwrap_or_else(|| no_glyphs());
    text::layout(font, px.max(1.0), text, None, Align::Left)
}

/// Width and height of `text` at `px` pixels, in whole pixels.
pub fn measure(font: Option<&Font>, px: f32, text: &str) -> (i32, i32) {
    let (w, h) = block(font, px, text).size();
    (w as i32, h as i32)
}

/// A font with one empty glyph and no characters: every character of a text
/// in it is the missing-character box. Made here, once.
fn no_glyphs() -> &'static crate::font::Font {
    static FONT: std::sync::OnceLock<crate::font::Font> = std::sync::OnceLock::new();
    FONT.get_or_init(|| crate::font::Font::parse(&no_glyphs_file()).expect("the built-in empty font reads"))
}

/// The TrueType file of [`no_glyphs`]: 1000 units per em, ascender 800,
/// descender -200, one glyph (no outline, 600 wide), a format 4 character
/// map with only its closing segment.
fn no_glyphs_file() -> Vec<u8> {
    let be16 = |v: &[u16]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let be32 = |v: &[u32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let head = [
        be32(&[0x0001_0000, 0x0001_0000, 0, 0x5f0f_3cf5]),
        be16(&[0, 1000]),
        be32(&[0; 4]),
        be16(&[0, 0, 0, 0, 0, 8, 2, 0, 0]),
    ]
    .concat();
    let hhea =
        [be32(&[0x0001_0000]), be16(&[800, (-200i16) as u16, 0, 600, 0, 0, 600, 1, 0, 0, 0, 0, 0, 0, 0, 1])].concat();
    let maxp = [be32(&[0x0000_5000]), be16(&[1])].concat();
    let hmtx = be16(&[600, 0]);
    let cmap4 = be16(&[4, 24, 0, 2, 0, 0, 0, 0xffff, 0, 0xffff, 1, 0]);
    let cmap = [be16(&[0, 1, 3, 1]), be32(&[12]), cmap4].concat();
    let loca = be16(&[0, 0]);
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"glyf", Vec::new()),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    tables.sort_by_key(|t| *t.0);
    let n = tables.len() as u16;
    let mut out = [be32(&[0x0001_0000]), be16(&[n, 64, 2, n * 16 - 64])].concat();
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        out.extend(be32(&[0, at as u32, data.len() as u32]));
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        at = 12 + 16 * tables.len() + body.len();
    }
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strokes() -> Font {
        Font::load("f", "levels/fonts/strokes.ttf".into())
    }

    #[test]
    fn text_is_measured_by_the_font_at_its_pixel_size() {
        let f = strokes();
        assert!(f.font.is_some(), "the repo's font reads");
        let (w, h) = measure(Some(&f), 32.0, "Play");
        let (w2, h2) = measure(Some(&f), 64.0, "Play");
        assert!(w > 0 && h > 0 && (w2 - 2 * w).abs() <= 2 && (h2 - 2 * h).abs() <= 1, "{w}x{h} {w2}x{h2}");
        assert!(measure(Some(&f), 32.0, "").1 == h, "an empty line is still a line tall");
    }

    #[test]
    fn a_missing_font_draws_every_character_as_a_box() {
        let gone = Font::load("g", "no/such.ttf".into());
        assert!(gone.font.is_none() && Font::problem(&gone.path).is_some());
        let b = block(Some(&gone), 20.0, "Hi?");
        assert!(b.glyphs.len() == 3 && b.size().0 > 0, "three boxes");
        let mut glyphs = text::Glyphs::default();
        let mut px = vec![0u32; 80 * 40];
        text::draw(&mut px, 80, 40, &mut glyphs, &[text::TextDraw::new(&b, 2, 2, 0xffffff)]);
        assert!(px.iter().any(|&p| p != 0), "the boxes are drawn");
        assert!(block(None, 20.0, "x").glyphs.len() == 1, "no font named at all: a box too");
    }
}
