//! The one place UI text meets the engine's text: fonts are read with
//! [`crate::font::Font`] and text is laid out with [`crate::text::layout`] at
//! its final pixel size (the screen's scale times the text-size setting), so
//! it is rasterized at that size, never stretched. A font file that is
//! missing or not a font draws every character as the missing-character box
//! (a built-in font with no glyphs stands in for it), never a crash.

use crate::text::{self, Align, Layout};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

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
        let font = crate::assets::read(&path).ok().and_then(|bytes| crate::font::Font::parse(&bytes).ok());
        Font { name: name.to_string(), path, font }
    }

    /// Why the file can't be used, or `None` if it can.
    pub fn problem(path: &std::path::Path) -> Option<String> {
        match crate::assets::read(path) {
            Ok(bytes) if bytes.is_empty() => Some("is empty".into()),
            Ok(bytes) => crate::font::Font::parse(&bytes).err().map(|e| format!("is not a usable font: {e}")),
            Err(e) => Some(format!("can't be read ({e})")),
        }
    }
}

/// `text` laid out in `font` (boxes without one) at `px` pixels, one line per
/// `\n`, from `blocks` if it was laid out before.
pub fn block(blocks: &Blocks, font: Option<&Font>, px: f32, text: &str) -> Arc<Layout> {
    inked(blocks, font, px, text).0
}

/// [`block`], with its [`ink`].
pub fn inked(blocks: &Blocks, font: Option<&Font>, px: f32, text: &str) -> (Arc<Layout>, Ink) {
    styled(blocks, font, px, text, &Look::default())
}

/// How a block is laid out beyond font, size and text: the width its lines
/// wrap or are cut at, how they align in it, and their spacing. The default
/// is one line per `\n`, left, the font's own spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub width: Option<f32>,
    pub align: Align,
    pub style: text::Style,
}

impl Look {
    fn key(&self) -> LookKey {
        let s = &self.style;
        let bits = |v: Option<f32>| v.map(f32::to_bits);
        (
            bits(self.width),
            self.align as u8,
            s.wrap,
            bits(s.line_height),
            s.letter_spacing.to_bits(),
            s.max_lines,
            s.ellipsis,
        )
    }
}

type LookKey = (Option<u32>, u8, bool, Option<u32>, u32, Option<u32>, bool);

/// [`inked`] with a [`Look`].
pub fn styled(blocks: &Blocks, font: Option<&Font>, px: f32, text: &str, look: &Look) -> (Arc<Layout>, Ink) {
    let font = font.and_then(|f| f.font.as_ref()).unwrap_or_else(|| no_glyphs());
    let px = px.max(1.0);
    blocks.get((font.id(), px.to_bits(), text, look.key()), || {
        text::layout_styled(font, px, text, look.width, look.align, &look.style)
    })
}

/// Every pixel a block's glyphs can cover, from its top-left corner: (x0, y0,
/// x1, y1), or None if it draws nothing.
pub type Ink = Option<[i32; 4]>;

/// The [`Ink`] of `layout`: the union of its glyphs' outline boxes (the
/// missing box's too, as `text::atlas` draws it), widened to whole pixels as
/// the rasterizer does: exactly the union of the glyph quads drawn for it.
pub fn ink(layout: &Layout) -> Ink {
    let (font, em) = (&layout.font, layout.font.units_per_em() as f64);
    let to_px = |units: f32| units as f64 * layout.px as f64 / em;
    layout
        .glyphs
        .iter()
        .filter_map(|g| {
            let (x0, y0, x1, y1) = match g.glyph {
                text::MISSING => {
                    let advance = text::shape::advance(font, g.glyph) as f32;
                    (advance * 0.1, 0.0, advance * 0.9, em as f32 * 0.7)
                }
                n => font.outline(n as u16).bounds()?,
            };
            let left = g.x + to_px(x0).floor() as i32;
            let top = g.y + (-to_px(y1)).floor() as i32;
            let right = g.x + to_px(x1).ceil() as i32;
            let bottom = g.y + (-to_px(y0)).ceil() as i32;
            Some([left, top, right, bottom])
        })
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// Width and height of `text` at `px` pixels, in whole pixels.
pub fn measure(blocks: &Blocks, font: Option<&Font>, px: f32, text: &str) -> (i32, i32) {
    let (w, h) = block(blocks, font, px, text).size();
    (w as i32, h as i32)
}

/// The texts laid out for one (font id, pixel size bits, look), by text: a
/// text is looked up as a `&str`, so a hit makes no `String`.
type Texts = HashMap<(u64, u32, LookKey), Group>;

#[derive(Default)]
struct Group {
    /// The last layout pass that looked in it.
    pass: u64,
    texts: HashMap<Box<str>, (Arc<Layout>, Ink)>,
}

/// Two generations of layouts: a miss in `now` that `before` has moves
/// over; when `now` holds [`Blocks::MOST`] it becomes `before` (the older
/// one is dropped). Texts still shown each frame survive, ones gone stale
/// (an old `{time}`) are dropped, and it never holds more than twice MOST.
/// A (font, size, look) no layout pass looked up for
/// [`crate::text::KEEP_FRAMES`] passes goes whole (a window being resized
/// makes a new size every frame). A frame runs `ui::layout` a few times
/// (input, hit tests, drawing), so that is a few frames: text hidden longer
/// is laid out again when shown, the same layout.
#[derive(Default)]
struct Generations {
    now: Texts,
    now_count: usize,
    before: Texts,
    passes: u64,
}

/// Laid-out text by font (its id: the file's bytes), pixel size (its bits),
/// text and [`Look`] (wrap width, alignment, spacing). A layout depends on nothing
/// else, so a hit is exactly what laying out again would give. A new font
/// file is a new id; a new text size is a new `px`. Holds at most twice
/// [`Blocks::MOST`] (see `Generations`), so changing values like `{time}`
/// don't pile up while texts in use stay. Each [`super::Ui`] has its own,
/// empty after a reload.
#[derive(Default)]
pub struct Blocks {
    map: Mutex<Generations>,
    made: AtomicU64,
}

impl Blocks {
    pub const MOST: usize = 1024;

    fn get(&self, key: (u64, u32, &str, LookKey), make: impl FnOnce() -> Layout) -> (Arc<Layout>, Ink) {
        let mut cache = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let (outer, pass) = ((key.0, key.1, key.3), cache.passes);
        if let Some(group) = cache.now.get_mut(&outer) {
            group.pass = pass;
            if let Some(found) = group.texts.get(key.2) {
                return found.clone();
            }
        }
        let kept = cache.before.get_mut(&outer).and_then(|g| g.texts.remove(key.2));
        let value = kept.unwrap_or_else(|| {
            self.made.fetch_add(1, Ordering::Relaxed);
            let layout = make();
            let ink = ink(&layout);
            (Arc::new(layout), ink)
        });
        if cache.now_count >= Self::MOST {
            cache.before = std::mem::take(&mut cache.now);
            cache.now_count = 0;
        }
        cache.now_count += 1;
        let group = cache.now.entry(outer).or_default();
        group.pass = pass;
        group.texts.insert(key.2.into(), value.clone());
        value
    }

    /// Starts a layout pass (`ui::layout`): drops the (font, size, look)
    /// groups no pass looked up in the last [`crate::text::KEEP_FRAMES`].
    pub fn next_pass(&self) {
        let mut cache = self.map.lock().unwrap_or_else(|e| e.into_inner());
        cache.passes += 1;
        let passes = cache.passes;
        let keep = |g: &Group| g.pass + crate::text::KEEP_FRAMES >= passes;
        let mut gone = 0;
        cache.now.retain(|_, g| {
            if !keep(g) {
                gone += g.texts.len();
            }
            keep(g)
        });
        cache.now_count -= gone;
        cache.before.retain(|_, g| keep(g));
    }

    /// How many layouts were made (not found) so far.
    pub fn made(&self) -> u64 {
        self.made.load(Ordering::Relaxed)
    }

    /// How many layouts it holds now.
    pub fn held(&self) -> usize {
        let g = self.map.lock().unwrap_or_else(|e| e.into_inner());
        [&g.now, &g.before].iter().flat_map(|t| t.values()).map(|g| g.texts.len()).sum()
    }
}

impl Clone for Blocks {
    /// A copy starts empty (layouts are made again on demand).
    fn clone(&self) -> Blocks {
        Blocks::default()
    }
}

impl std::fmt::Debug for Blocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Blocks({} made, {} held)", self.made(), self.held())
    }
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
        Font::load("f", "scenes/fonts/strokes.ttf".into())
    }

    #[test]
    fn text_is_measured_by_the_font_at_its_pixel_size() {
        let (f, b) = (strokes(), Blocks::default());
        assert!(f.font.is_some(), "the repo's font reads");
        let (w, h) = measure(&b, Some(&f), 32.0, "Play");
        let (w2, h2) = measure(&b, Some(&f), 64.0, "Play");
        assert!(w > 0 && h > 0 && (w2 - 2 * w).abs() <= 2 && (h2 - 2 * h).abs() <= 1, "{w}x{h} {w2}x{h2}");
        assert!(measure(&b, Some(&f), 32.0, "").1 == h, "an empty line is still a line tall");
    }

    #[test]
    fn a_block_is_laid_out_once_and_found_after_that() {
        let (f, b) = (strokes(), Blocks::default());
        let first = block(&b, Some(&f), 32.0, "Score: 1");
        for _ in 0..10 {
            assert!(Arc::ptr_eq(&block(&b, Some(&f), 32.0, "Score: 1"), &first));
        }
        assert_eq!(b.made(), 1);
        let fresh = text::layout(f.font.as_ref().unwrap(), 32.0, "Score: 1", None, Align::Left);
        assert_eq!(
            (first.glyphs.clone(), first.size()),
            (fresh.glyphs.clone(), fresh.size()),
            "the same as laying out"
        );
        block(&b, Some(&f), 48.0, "Score: 1");
        block(&b, Some(&f), 32.0, "Score: 2");
        block(&b, None, 32.0, "Score: 1");
        assert_eq!(b.made(), 4, "another size, text or font is another layout");
        let count = Blocks::held;
        for i in 0..Blocks::MOST * 5 + 5 {
            block(&b, Some(&f), 10.0, &i.to_string());
            // A text shown every frame among ever-new ones is never laid out again.
            block(&b, Some(&f), 32.0, "Score: 1");
        }
        assert!(count(&b) <= 2 * Blocks::MOST, "it never grows past twice MOST: {}", count(&b));
        assert_eq!(b.made(), 4 + Blocks::MOST as u64 * 5 + 5, "the text in use stayed");
        // Layout passes at a new size each: only the sizes still looked up stay.
        let made = b.made();
        for pass in 0..100 {
            b.next_pass();
            block(&b, Some(&f), 32.0, "Score: 1");
            block(&b, Some(&f), 40.0 + pass as f32, "Menu");
        }
        assert_eq!(b.made(), made + 100, "the size in use is never laid out again");
        let keep = crate::text::KEEP_FRAMES as usize + 1;
        assert_eq!(count(&b), 1 + keep, "the steady text and the last sizes' texts: {}", count(&b));
    }

    #[test]
    fn a_missing_font_draws_every_character_as_a_box() {
        let gone = Font::load("g", "no/such.ttf".into());
        assert!(gone.font.is_none() && Font::problem(&gone.path).is_some());
        let blocks = Blocks::default();
        let block = |font, text| block(&blocks, font, 20.0, text);
        let b = block(Some(&gone), "Hi?");
        assert!(b.glyphs.len() == 3 && b.size().0 > 0, "three boxes");
        let mut glyphs = text::Glyphs::default();
        let mut px = vec![0u32; 80 * 40];
        text::draw(&mut px, 80, 40, &mut glyphs, &[text::TextDraw::new(&b, 2, 2, 0xffffff)]);
        assert!(px.iter().any(|&p| p != 0), "the boxes are drawn");
        assert!(block(None, "x").glyphs.len() == 1, "no font named at all: a box too");
    }
}
