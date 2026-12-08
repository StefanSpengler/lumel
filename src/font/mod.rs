//! Fonts: reading TrueType files and turning glyphs into pixel coverage.
//!
//! [`Font::parse`] reads a `.ttf` (TrueType outlines) once: the size and
//! line metrics (`head`, `hhea`), the glyph count (`maxp`), advances
//! (`hmtx`), the character map (`cmap.rs`), every glyph's outline
//! (`glyf.rs`, from `loca` and `glyf`) and kerning (`kern.rs`: GPOS pair
//! adjustment or the `kern` table). CFF outlines (`.otf`) and font
//! collections are refused with a clear error. A damaged or truncated file is
//! an error that names the table, never a panic (`read.rs` checks every read).
//! The engine ships no font: a game loads its own files, as many as it likes.
//! A [`Font`] is cheap to clone (the data is shared) and has an [`id`](Font::id)
//! from its bytes, for caches keyed by font.
//!
//! `raster.rs` draws one outline at an exact pixel size as coverage (no hinting).
//!
//! Files: `mod.rs` (Font: parse/load, shared and cheap to clone, id = FNV-1a
//! of the file; metrics, glyph, advance, kerning, outline), `read.rs`
//! (bounds-checked big-endian reads: every table read goes through it),
//! `cmap.rs` (formats 12 and 4 -> sorted runs), `glyf.rs` (Outline from
//! loca and glyf, composites at most 8 deep; segments: quadratics, implied
//! on-points), `kern.rs` (Kerning: GPOS pair adjustment, formats 1, 2 and
//! extension, under `kern`, else the kern table format 0), `raster.rs`
//! (rasterize: exact area coverage of quadratic outlines, cut at every pixel
//! edge, an integral per piece, a running sum per row; f64 + - * / sqrt floor
//! only), `tests.rs` + `tests/writer.rs` (a TrueType writer), `tests/broken.rs`
//! (errors, fuzz).

mod cmap;
pub mod glyf;
mod kern;
pub mod raster;
mod read;
#[cfg(test)]
pub(crate) mod tests;

pub use glyf::{Outline, Segment};
pub use raster::{rasterize, Bitmap};

use read::Table;
use std::sync::Arc;

/// A loaded TrueType font. Clones share the same data.
#[derive(Clone, Debug)]
pub struct Font(Arc<Data>);

#[derive(Debug)]
struct Data {
    id: u64,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    line_gap: i16,
    advances: Vec<u16>,
    outlines: Vec<Outline>,
    cmap: cmap::Cmap,
    kerning: kern::Kerning,
}

impl PartialEq for Font {
    fn eq(&self, other: &Font) -> bool {
        self.0.id == other.0.id
    }
}

impl Font {
    /// Reads a font file from disk.
    pub fn load(path: &str) -> Result<Font, String> {
        let bytes = crate::assets::read(path).map_err(|e| format!("can't read font {path}: {e}"))?;
        Font::parse(&bytes).map_err(|e| format!("{path}: {e}"))
    }

    /// Reads a TrueType font from its bytes.
    pub fn parse(bytes: &[u8]) -> Result<Font, String> {
        let file = Table::new("font", bytes);
        match file.u32(0).map_err(|_| "this is not a font file (too short)".to_string())? {
            0x0001_0000 | 0x7472_7565 => {}
            0x4f54_544f => {
                return Err("this font has CFF outlines (an .otf); only TrueType outlines are supported".into())
            }
            0x7474_6366 => return Err("this is a font collection (.ttc); load a single .ttf".into()),
            _ => return Err("this is not a TrueType font file".into()),
        }
        let tables = file.u16(4)? as usize;
        let find = |tag: &'static str| -> Result<Option<Table>, String> {
            for i in 0..tables {
                let rec = 12 + i * 16;
                if file.slice(rec, 4)? == tag.as_bytes() {
                    let (at, len) = (file.u32(rec + 8)? as usize, file.u32(rec + 12)? as usize);
                    let bytes = file
                        .slice(at, len)
                        .map_err(|_| format!("the {tag} table lies past the end of the file ({len} bytes at {at})"))?;
                    return Ok(Some(Table::new(tag, bytes)));
                }
            }
            Ok(None)
        };
        let need = |tag: &'static str| -> Result<Table, String> {
            find(tag)?.ok_or_else(|| match tag {
                "glyf" | "loca" => format!("the font has no {tag} table (no TrueType outlines)"),
                _ => format!("the font has no {tag} table"),
            })
        };
        let head = need("head")?;
        if head.u32(12)? != 0x5f0f_3cf5 {
            return Err("the head table is damaged (wrong magic number)".into());
        }
        let units_per_em = head.u16(18)?;
        if !(16..=16384).contains(&units_per_em) {
            return Err(format!("the head table says {units_per_em} units per em; fonts use 16 to 16384"));
        }
        let long_offsets = match head.i16(50)? {
            0 => false,
            1 => true,
            other => return Err(format!("the head table has an unknown loca format {other}")),
        };
        let glyph_count = need("maxp")?.u16(4)? as usize;
        if glyph_count == 0 {
            return Err("the font has no glyphs".into());
        }
        let hhea = need("hhea")?;
        let metrics = hhea.u16(34)? as usize;
        if metrics == 0 || metrics > glyph_count {
            return Err(format!("the hhea table lists {metrics} advances for {glyph_count} glyphs"));
        }
        let hmtx = need("hmtx")?;
        let mut advances = Vec::with_capacity(glyph_count);
        for g in 0..glyph_count {
            advances.push(hmtx.u16(g.min(metrics - 1) * 4)?);
        }
        let outlines = glyf::parse(need("loca")?, need("glyf")?, glyph_count, long_offsets)?;
        let cmap = cmap::Cmap::parse(need("cmap")?)?;
        let kerning = kern::Kerning::parse(find("GPOS")?, find("kern")?)?;
        Ok(Font(Arc::new(Data {
            id: fnv1a(bytes),
            units_per_em,
            ascender: hhea.i16(4)?,
            descender: hhea.i16(6)?,
            line_gap: hhea.i16(8)?,
            advances,
            outlines,
            cmap,
            kerning,
        })))
    }

    /// The same for the same file bytes, different for different ones
    /// (64-bit FNV-1a of the file).
    pub fn id(&self) -> u64 {
        self.0.id
    }

    pub fn units_per_em(&self) -> u16 {
        self.0.units_per_em
    }

    /// Pixels per font unit when the em is `px` pixels tall.
    pub fn scale(&self, px: f32) -> f32 {
        px / self.0.units_per_em as f32
    }

    /// Top of the tallest letters above the baseline, in font units (`hhea`).
    pub fn ascender(&self) -> i16 {
        self.0.ascender
    }

    /// Bottom of the lowest letters, below the baseline (negative), in font units.
    pub fn descender(&self) -> i16 {
        self.0.descender
    }

    /// Extra space between lines, in font units.
    pub fn line_gap(&self) -> i16 {
        self.0.line_gap
    }

    /// Baseline to baseline, in font units: ascender - descender + line gap.
    pub fn line_height(&self) -> i32 {
        self.0.ascender as i32 - self.0.descender as i32 + self.0.line_gap as i32
    }

    pub fn glyph_count(&self) -> usize {
        self.0.advances.len()
    }

    /// The glyph that draws `c`, or None when the font has none for it.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.0.cmap.glyph(c, self.glyph_count())
    }

    /// How far the pen moves after glyph `g`, in font units.
    pub fn advance(&self, g: u16) -> u16 {
        self.0.advances.get(g as usize).copied().unwrap_or(0)
    }

    /// The change to `left`'s advance when `right` follows it, in font units.
    pub fn kerning(&self, left: u16, right: u16) -> i16 {
        self.0.kerning.get(left, right)
    }

    /// Glyph `g`'s outline in font units (y up); empty for a space or an unknown glyph.
    pub fn outline(&self, g: u16) -> &Outline {
        static EMPTY: Outline = Outline { points: Vec::new(), ends: Vec::new() };
        self.0.outlines.get(g as usize).unwrap_or(&EMPTY)
    }
}

/// 64-bit FNV-1a.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}
