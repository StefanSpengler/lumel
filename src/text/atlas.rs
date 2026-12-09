//! Glyph atlases: each glyph of a (font, pixel size) rasterized once
//! (`font::raster`) into one coverage image, packed in rows (shelves). The
//! atlas grows (taller) as new glyphs come; [`Atlas::version`] changes with
//! every new glyph (to a number unique in the process), so the graphics card
//! knows when to upload it again.
//! Nothing is ever scaled: another size is another atlas.

use super::shape::MISSING;
use crate::font::{rasterize, Font, Outline};
use std::sync::atomic::{AtomicU64, Ordering};

/// Where one glyph sits in its atlas, and where its top-left pixel goes
/// relative to the pen on the baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
}

/// The baked glyphs of one font at one pixel size.
#[derive(Clone, Debug)]
pub struct Atlas {
    pub font: Font,
    pub px: f32,
    pub width: u32,
    pub height: u32,
    /// Coverage, `width` x `height`, rows from the top (0 empty, 255 full).
    pub pixels: Vec<u8>,
    /// Changes every time a glyph is added, to a number no other atlas in
    /// this process has had: two atlases share a version only when one is an
    /// unchanged clone of the other (same pixels), so the card can key its
    /// uploads by it.
    pub version: u64,
    /// (glyph, entry), sorted by glyph.
    entries: Vec<(u32, Entry)>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_height: u32,
    /// The last draw ([`Glyphs`]' count) that used it.
    used: u64,
    /// The last frame ([`Glyphs::next_frame`]'s count) that used it.
    frame: u64,
    /// A glyph didn't fit since it was last emptied.
    full: bool,
}

/// Space between glyphs in the atlas.
const GAP: u32 = 1;

/// The tallest an atlas gets: the biggest texture Direct3D 11 makes. Glyphs
/// are at most `font::raster::MAX_SIDE` (4096) wide, so the width always fits.
pub const MAX_HEIGHT: u32 = 16384;

/// The next atlas version, shared by every atlas (it never touches pixels).
static VERSIONS: AtomicU64 = AtomicU64::new(1);

fn next_version() -> u64 {
    VERSIONS.fetch_add(1, Ordering::Relaxed)
}

impl Atlas {
    pub fn new(font: &Font, px: f32) -> Atlas {
        // Wide enough for about eight glyphs a row, at least 256, at most 4096.
        let width = ((px * 8.0).ceil() as u32).next_power_of_two().clamp(256, 4096);
        Atlas {
            font: font.clone(),
            px,
            width,
            height: 0,
            pixels: Vec::new(),
            version: next_version(),
            entries: Vec::new(),
            shelf_x: 0,
            shelf_y: 0,
            shelf_height: 0,
            used: 0,
            frame: 0,
            full: false,
        }
    }

    /// Bytes its pixels hold.
    pub fn bytes(&self) -> usize {
        self.pixels.len()
    }

    /// Glyph `glyph` (or [`MISSING`]), baked the first time it is asked for.
    pub fn entry(&mut self, glyph: u32) -> Entry {
        match self.entries.binary_search_by_key(&glyph, |e| e.0) {
            Ok(i) => self.entries[i].1,
            Err(i) => {
                let e = self.bake(glyph);
                self.entries.insert(i, (glyph, e));
                e
            }
        }
    }

    /// An already baked glyph (None if it was never asked for).
    pub fn get(&self, glyph: u32) -> Option<Entry> {
        self.entries.binary_search_by_key(&glyph, |e| e.0).ok().map(|i| self.entries[i].1)
    }

    /// Coverage at (x, y) in the atlas.
    pub fn at(&self, x: u32, y: u32) -> u8 {
        self.pixels[(y * self.width + x) as usize]
    }

    fn bake(&mut self, glyph: u32) -> Entry {
        let (px, em) = (self.px, self.font.units_per_em());
        let bitmap = match glyph {
            MISSING => rasterize(&missing_box(&self.font, self.font.scale(px)), px, em),
            g => rasterize(self.font.outline(g as u16), px, em),
        };
        let (w, h) = (bitmap.width as u32, bitmap.height as u32);
        self.version = next_version();
        if w == 0 || h == 0 {
            return Entry { left: bitmap.left, top: bitmap.top, ..Entry::default() };
        }
        // Too wide for an atlas row (a huge size): widen the atlas, keeping what is there.
        if w + GAP > self.width {
            self.resize(w + GAP, self.height);
        }
        let new_shelf = self.shelf_x + w + GAP > self.width;
        let shelf_y = if new_shelf { self.shelf_y + self.shelf_height } else { self.shelf_y };
        let shelf_height = if new_shelf { h + GAP } else { self.shelf_height.max(h + GAP) };
        let needed = shelf_y + shelf_height;
        if needed > MAX_HEIGHT {
            // Full: this glyph draws nothing for now, on both renderers; the
            // draw then starts the atlas again with only its own glyphs (`text::quads`).
            self.full = true;
            return Entry { left: bitmap.left, top: bitmap.top, ..Entry::default() };
        }
        if new_shelf {
            (self.shelf_x, self.shelf_y) = (0, shelf_y);
        }
        self.shelf_height = shelf_height;
        if needed > self.height {
            self.resize(self.width, needed.next_power_of_two().clamp(64, MAX_HEIGHT));
        }
        let (x, y) = (self.shelf_x, self.shelf_y);
        for row in 0..h {
            let from = (row * w) as usize;
            let to = ((y + row) * self.width + x) as usize;
            self.pixels[to..to + w as usize].copy_from_slice(&bitmap.coverage[from..from + w as usize]);
        }
        self.shelf_x += w + GAP;
        Entry { x, y, width: w, height: h, left: bitmap.left, top: bitmap.top }
    }

    fn resize(&mut self, width: u32, height: u32) {
        let mut pixels = vec![0u8; width as usize * height as usize];
        for row in 0..self.height.min(height) {
            let from = (row * self.width) as usize;
            let to = (row * width) as usize;
            let n = self.width.min(width) as usize;
            pixels[to..to + n].copy_from_slice(&self.pixels[from..from + n]);
        }
        (self.width, self.height, self.pixels) = (width, height, pixels);
    }
}

/// The box drawn for a missing character: a rectangle outline as wide as
/// most of its advance and as tall as 70% of the em, its stroke 6% of the
/// em but at least one pixel.
fn missing_box(font: &Font, scale: f32) -> Outline {
    let em = font.units_per_em() as f32;
    let advance = super::shape::advance(font, MISSING) as f32;
    let (x0, x1, y0, y1) = (advance * 0.1, advance * 0.9, 0.0, em * 0.7);
    let t = (em * 0.06).max(1.0 / scale);
    let rect = |a: f32, b: f32, c: f32, d: f32, clockwise: bool| {
        let mut p = vec![(a, c, true), (a, d, true), (b, d, true), (b, c, true)];
        if !clockwise {
            p.reverse();
        }
        p
    };
    let mut points = rect(x0, x1, y0, y1, true);
    points.extend(rect(x0 + t, x1 - t, y0 + t, y1 - t, false));
    Outline { points, ends: vec![4, 8] }
}

/// Every atlas in use, one per (font, pixel size). Keep one for as long as
/// the fonts are in use: each glyph is baked once, the first time it is drawn.
///
/// Memory stays bounded however many texts, sizes and fonts come and go:
/// at the start of each draw (`text::quads`, before any atlas index is
/// handed out) the atlases least recently drawn are dropped while there are
/// more than [`MOST_ATLASES`] or they hold more than [`MOST_TOTAL_BYTES`]
/// (one the draw needs again is simply baked again); an atlas that reaches
/// [`MAX_HEIGHT`] starts again empty with only the glyphs of the draw that
/// filled it. One atlas holds at most 4096 x 16384 bytes. The caps count
/// draws, not frames (a UI draws each text part on its own): a frame that
/// shows more than [`MOST_ATLASES`] font sizes bakes some again every frame,
/// slower but the same pixels. Where frames are counted
/// ([`Glyphs::next_frame`], as every UI frame does), an atlas no draw used
/// for [`KEEP_FRAMES`] frames is dropped too: a window resized every frame
/// keeps only the sizes it still draws.
#[derive(Clone, Debug, Default)]
pub struct Glyphs {
    pub atlases: Vec<Atlas>,
    /// Draws started so far.
    draws: u64,
    /// Frames started so far.
    frames: u64,
}

/// Frames an atlas is kept without being drawn (a quarter second at 60
/// frames a second); text shown again after that is baked again.
pub const KEEP_FRAMES: u64 = 15;

/// Most atlases kept between draws (a game's fonts times its text sizes
/// rarely pass a dozen; an animated size makes a new one each frame).
pub const MOST_ATLASES: usize = 32;
/// Most bytes all atlases hold between draws (unless one alone holds more).
pub const MOST_TOTAL_BYTES: usize = 32 << 20;

impl Glyphs {
    /// The index of the atlas for `font` at `px` in [`Glyphs::atlases`], made if new.
    pub fn atlas(&mut self, font: &Font, px: f32) -> usize {
        let found = self.atlases.iter().position(|a| a.font.id() == font.id() && a.px.to_bits() == px.to_bits());
        let i = found.unwrap_or_else(|| {
            self.atlases.push(Atlas::new(font, px));
            self.atlases.len() - 1
        });
        self.atlases[i].used = self.draws;
        self.atlases[i].frame = self.frames;
        i
    }

    /// Starts a frame, before its first draw: drops the atlases no draw used
    /// in the last [`KEEP_FRAMES`] frames.
    pub fn next_frame(&mut self) {
        self.frames += 1;
        let frames = self.frames;
        self.atlases.retain(|a| a.frame + KEEP_FRAMES >= frames);
    }

    /// Bytes all atlases hold.
    pub fn bytes(&self) -> usize {
        self.atlases.iter().map(Atlas::bytes).sum()
    }

    /// Starts a draw: drops the least recently drawn atlases past the caps.
    pub(super) fn start_draw(&mut self) {
        self.draws += 1;
        while self.atlases.len() > MOST_ATLASES || (self.atlases.len() > 1 && self.bytes() > MOST_TOTAL_BYTES) {
            let oldest = (0..self.atlases.len()).min_by_key(|&i| self.atlases[i].used).expect("not empty");
            self.atlases.remove(oldest);
        }
    }

    /// Empties every atlas this draw filled up; whether there was one.
    pub(super) fn empty_full(&mut self) -> bool {
        let mut any = false;
        for a in self.atlases.iter_mut().filter(|a| a.full && a.used == self.draws) {
            *a = Atlas { used: self.draws, frame: self.frames, ..Atlas::new(&a.font, a.px) };
            any = true;
        }
        any
    }
}
