//! `levels/fonts/strokes.ttf`: a font made in code for pictures, examples
//! and tests (the engine ships no font; games load their own). Every glyph
//! is round-capped strokes: straight lines and quarter/eighth ellipse arcs
//! written as quadratic curves, so it exercises lines, curves, holes (o, 0),
//! composite glyphs (accented letters) and GPOS class kerning (AV, To, ...).
//! Written by this test with the TrueType writer the font tests use;
//! `UPDATE_PICTURES=1` writes it again. Its glyph 0 is empty, so a missing
//! character draws the engine's box.

#[path = "../src/font/tests/writer.rs"]
mod writer;

use lumel::font::Font;
use writer::{Glyph, Gpos, Part, Shape, Spec};

pub const PATH: &str = "levels/fonts/strokes.ttf";

/// Half the stroke width, in font units (em 1000).
const H: f64 = 40.0;

/// One stroke of a glyph, on its centre line.
#[derive(Clone, Copy)]
enum S {
    /// A line from (x0, y0) to (x1, y1).
    L(i32, i32, i32, i32),
    /// An ellipse arc: centre, radii, from octant to octant counter-clockwise
    /// (octant 0 = right, 2 = top, 4 = left, 6 = bottom; past 8 wraps).
    A(i32, i32, i32, i32, i32, i32),
    /// A whole ellipse ring: centre and radii.
    O(i32, i32, i32, i32),
    /// A dot.
    D(i32, i32),
}

type Contour = Vec<(i16, i16, bool)>;

fn p(x: f64, y: f64, on: bool) -> (i16, i16, bool) {
    ((x + 0.5).floor() as i16, (y + 0.5).floor() as i16, on)
}

/// The unit vectors at octant `k` (on-curve) and halfway to the next one,
/// stretched so a quadratic through them follows the circle (control point).
fn octant(k: i32) -> ((f64, f64), (f64, f64)) {
    let s = 0.5f64.sqrt();
    let (c, d) = (((1.0 + s) / 2.0).sqrt(), ((1.0 - s) / 2.0).sqrt());
    let (mut on, mut mid) = ((1.0, 0.0), (c, d));
    for _ in 0..k.rem_euclid(8) {
        on = ((on.0 - on.1) * s, (on.0 + on.1) * s);
        mid = ((mid.0 - mid.1) * s, (mid.0 + mid.1) * s);
    }
    // Snap the exact directions (0, +-1, +-s) so rounding never drifts.
    let snap = |v: f64| if v.abs() < 1e-9 { 0.0 } else { v };
    ((snap(on.0), snap(on.1)), (mid.0 / c, mid.1 / c))
}

/// Points of an elliptic arc from octant `a` to `b` (counter-clockwise, b > a).
fn arc(cx: f64, cy: f64, rx: f64, ry: f64, a: i32, b: i32) -> Contour {
    let mut out = Vec::new();
    for k in a..b {
        let (on, mid) = octant(k);
        out.push(p(cx + rx * on.0, cy + ry * on.1, true));
        out.push(p(cx + rx * mid.0, cy + ry * mid.1, false));
    }
    let (on, _) = octant(b);
    out.push(p(cx + rx * on.0, cy + ry * on.1, true));
    out
}

/// Signed area (positive = counter-clockwise, y up), from the points as a polygon.
fn area(c: &Contour) -> i64 {
    (0..c.len())
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % c.len()]);
            a.0 as i64 * b.1 as i64 - b.0 as i64 * a.1 as i64
        })
        .sum()
}

/// Turns `c` to wind clockwise (TrueType's outside), or counter-clockwise for a hole.
fn wound(mut c: Contour, hole: bool) -> Contour {
    if (area(&c) > 0) != hole {
        c.reverse();
    }
    c
}

fn circle(x: f64, y: f64, r: f64) -> Contour {
    let mut c = arc(x, y, r, r, 0, 8);
    c.pop(); // the last point is the first again
    wound(c, false)
}

fn contours(strokes: &[S]) -> Vec<Contour> {
    let mut out = Vec::new();
    for &s in strokes {
        match s {
            S::L(x0, y0, x1, y1) => {
                let (x0, y0, x1, y1) = (x0 as f64, y0 as f64, x1 as f64, y1 as f64);
                let len = ((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0)).sqrt();
                let (nx, ny) = (-(y1 - y0) / len * H, (x1 - x0) / len * H);
                let quad = vec![
                    p(x0 + nx, y0 + ny, true),
                    p(x1 + nx, y1 + ny, true),
                    p(x1 - nx, y1 - ny, true),
                    p(x0 - nx, y0 - ny, true),
                ];
                out.push(wound(quad, false));
                out.push(circle(x0, y0, H));
                out.push(circle(x1, y1, H));
            }
            S::A(cx, cy, rx, ry, a, b) => {
                let (cx, cy, rx, ry) = (cx as f64, cy as f64, rx as f64, ry as f64);
                let mut c = arc(cx, cy, rx + H, ry + H, a, b);
                let mut inner = arc(cx, cy, rx - H, ry - H, a, b);
                inner.reverse();
                c.extend(inner);
                out.push(wound(c, false));
                for k in [a, b] {
                    let (on, _) = octant(k);
                    out.push(circle(cx + rx * on.0, cy + ry * on.1, H));
                }
            }
            S::O(cx, cy, rx, ry) => {
                let (cx, cy, rx, ry) = (cx as f64, cy as f64, rx as f64, ry as f64);
                let mut outer = arc(cx, cy, rx + H, ry + H, 0, 8);
                let mut inner = arc(cx, cy, rx - H, ry - H, 0, 8);
                outer.pop();
                inner.pop();
                out.push(wound(outer, false));
                out.push(wound(inner, true));
            }
            S::D(x, y) => out.push(circle(x as f64, y as f64, H * 1.25)),
        }
    }
    out
}

use S::*;

/// (character, advance, strokes). Caps 700 high, x-height 500, descenders to -200.
#[rustfmt::skip]
fn letters() -> Vec<(char, u16, Vec<S>)> {
    let bowl = O(290, 250, 190, 210);
    vec![
        (' ', 260, vec![]),
        ('A', 680, vec![L(100, 40, 340, 660), L(340, 660, 580, 40), L(180, 250, 500, 250)]),
        ('B', 640, vec![L(100, 40, 100, 660), L(100, 660, 360, 660), A(360, 505, 150, 155, 6, 10), L(100, 350, 380, 350), A(380, 195, 170, 155, 6, 10), L(100, 40, 380, 40)]),
        ('C', 640, vec![A(370, 350, 270, 310, 1, 7)]),
        ('D', 660, vec![L(100, 40, 100, 660), L(100, 660, 300, 660), L(100, 40, 300, 40), A(300, 350, 260, 310, 6, 10)]),
        ('E', 580, vec![L(100, 40, 100, 660), L(100, 660, 500, 660), L(100, 350, 440, 350), L(100, 40, 500, 40)]),
        ('F', 560, vec![L(100, 40, 100, 660), L(100, 660, 500, 660), L(100, 350, 440, 350)]),
        ('G', 720, vec![A(380, 350, 270, 310, 1, 8), L(650, 350, 420, 350)]),
        ('H', 680, vec![L(100, 40, 100, 660), L(580, 40, 580, 660), L(100, 350, 580, 350)]),
        ('I', 300, vec![L(150, 40, 150, 660)]),
        ('J', 520, vec![L(420, 660, 420, 240), A(250, 240, 170, 200, 4, 8)]),
        ('K', 620, vec![L(100, 40, 100, 660), L(100, 250, 520, 660), L(250, 390, 540, 40)]),
        ('L', 540, vec![L(100, 40, 100, 660), L(100, 40, 480, 40)]),
        ('M', 800, vec![L(100, 40, 100, 660), L(100, 660, 400, 200), L(400, 200, 700, 660), L(700, 660, 700, 40)]),
        ('N', 680, vec![L(100, 40, 100, 660), L(100, 660, 580, 40), L(580, 40, 580, 660)]),
        ('O', 720, vec![O(360, 350, 260, 310)]),
        ('P', 620, vec![L(100, 40, 100, 660), L(100, 660, 350, 660), A(350, 500, 170, 160, 6, 10), L(100, 340, 350, 340)]),
        ('Q', 720, vec![O(360, 350, 260, 310), L(430, 180, 600, 20)]),
        ('R', 640, vec![L(100, 40, 100, 660), L(100, 660, 350, 660), A(350, 500, 170, 160, 6, 10), L(100, 340, 350, 340), L(330, 340, 560, 40)]),
        ('S', 600, vec![A(300, 505, 190, 155, 1, 6), A(300, 195, 210, 155, 5, 10)]),
        ('T', 600, vec![L(80, 660, 520, 660), L(300, 40, 300, 660)]),
        ('U', 680, vec![L(100, 660, 100, 280), L(580, 660, 580, 280), A(340, 280, 240, 240, 4, 8)]),
        ('V', 660, vec![L(90, 660, 330, 40), L(330, 40, 570, 660)]),
        ('W', 900, vec![L(90, 660, 260, 40), L(260, 40, 450, 560), L(450, 560, 640, 40), L(640, 40, 810, 660)]),
        ('X', 640, vec![L(100, 40, 540, 660), L(100, 660, 540, 40)]),
        ('Y', 640, vec![L(90, 660, 320, 350), L(550, 660, 320, 350), L(320, 350, 320, 40)]),
        ('Z', 620, vec![L(100, 660, 520, 660), L(520, 660, 100, 40), L(100, 40, 520, 40)]),
        ('a', 580, vec![bowl, L(480, 460, 480, 40)]),
        ('b', 580, vec![L(100, 40, 100, 660), bowl]),
        ('c', 540, vec![A(300, 250, 200, 210, 1, 7)]),
        ('d', 580, vec![bowl, L(480, 40, 480, 660)]),
        ('e', 560, vec![A(290, 250, 200, 210, 0, 7), L(90, 250, 490, 250)]),
        ('f', 360, vec![L(150, 40, 150, 540), A(260, 540, 110, 120, 2, 4), L(60, 460, 300, 460)]),
        ('g', 580, vec![bowl, L(480, 460, 480, -60), A(290, -60, 190, 100, 4, 8)]),
        ('h', 580, vec![L(100, 40, 100, 660), A(290, 280, 190, 180, 0, 4), L(480, 280, 480, 40)]),
        ('i', 240, vec![L(120, 40, 120, 460), D(120, 610)]),
        ('j', 260, vec![L(160, 460, 160, -60), A(60, -60, 100, 100, 6, 8), D(160, 610)]),
        ('k', 520, vec![L(100, 40, 100, 660), L(100, 200, 440, 460), L(220, 290, 460, 40)]),
        ('l', 240, vec![L(120, 40, 120, 660)]),
        ('m', 800, vec![L(100, 40, 100, 460), A(250, 300, 150, 160, 0, 4), L(400, 300, 400, 40), A(550, 300, 150, 160, 0, 4), L(700, 300, 700, 40)]),
        ('n', 580, vec![L(100, 40, 100, 460), A(290, 280, 190, 180, 0, 4), L(480, 280, 480, 40)]),
        ('o', 580, vec![bowl]),
        ('p', 580, vec![L(100, 460, 100, -160), bowl]),
        ('q', 580, vec![bowl, L(480, 460, 480, -160)]),
        ('r', 400, vec![L(100, 40, 100, 460), A(260, 300, 160, 160, 2, 4), L(260, 460, 330, 460)]),
        ('s', 500, vec![A(250, 350, 160, 110, 1, 6), A(250, 150, 170, 110, 5, 10)]),
        ('t', 380, vec![L(160, 620, 160, 140), A(260, 140, 100, 100, 4, 6), L(260, 40, 320, 40), L(70, 460, 320, 460)]),
        ('u', 580, vec![L(100, 460, 100, 220), A(290, 220, 190, 180, 4, 8), L(480, 460, 480, 40)]),
        ('v', 540, vec![L(80, 460, 270, 40), L(270, 40, 460, 460)]),
        ('w', 780, vec![L(80, 460, 220, 40), L(220, 40, 390, 400), L(390, 400, 560, 40), L(560, 40, 700, 460)]),
        ('x', 520, vec![L(90, 40, 430, 460), L(90, 460, 430, 40)]),
        ('y', 540, vec![L(80, 460, 270, 40), L(460, 460, 180, -160)]),
        ('z', 500, vec![L(90, 460, 410, 460), L(410, 460, 90, 40), L(90, 40, 410, 40)]),
        ('0', 580, vec![O(290, 350, 190, 310)]),
        ('1', 580, vec![L(355, 40, 355, 660), L(355, 660, 225, 540)]),
        ('2', 580, vec![A(290, 500, 190, 160, 7, 11), L(424, 387, 100, 40), L(100, 40, 480, 40)]),
        ('3', 580, vec![A(280, 510, 180, 150, 6, 11), A(280, 200, 200, 160, 5, 10)]),
        ('4', 580, vec![L(400, 40, 400, 660), L(400, 660, 80, 200), L(80, 200, 500, 200)]),
        ('5', 580, vec![L(160, 660, 460, 660), L(160, 660, 166, 364), A(300, 230, 190, 190, 5, 11)]),
        ('6', 580, vec![O(290, 220, 190, 180), L(110, 240, 360, 660)]),
        ('7', 580, vec![L(100, 660, 480, 660), L(480, 660, 200, 40)]),
        ('8', 580, vec![O(290, 510, 160, 150), O(290, 200, 190, 160)]),
        ('9', 580, vec![O(290, 480, 190, 180), L(470, 460, 220, 40)]),
        ('.', 240, vec![D(120, 60)]),
        (',', 240, vec![D(120, 60), L(130, 40, 90, -100)]),
        (':', 240, vec![D(120, 60), D(120, 400)]),
        (';', 240, vec![D(120, 400), D(120, 60), L(130, 40, 90, -100)]),
        ('!', 260, vec![L(130, 240, 130, 660), D(130, 60)]),
        ('?', 520, vec![A(260, 500, 180, 160, 7, 12), L(387, 387, 260, 220), D(260, 60)]),
        ('-', 400, vec![L(90, 260, 310, 260)]),
        ('\'', 200, vec![L(100, 660, 100, 500)]),
        ('"', 320, vec![L(100, 660, 100, 500), L(220, 660, 220, 500)]),
        ('(', 340, vec![A(330, 300, 200, 400, 3, 5)]),
        (')', 340, vec![A(10, 300, 200, 400, 7, 9)]),
        ('/', 420, vec![L(90, 0, 330, 660)]),
        ('+', 520, vec![L(260, 150, 260, 450), L(110, 300, 410, 300)]),
        ('=', 520, vec![L(110, 380, 410, 380), L(110, 220, 410, 220)]),
        ('%', 700, vec![O(170, 520, 90, 110), O(530, 180, 90, 110), L(120, 40, 580, 660)]),
        ('#', 640, vec![L(230, 60, 250, 640), L(390, 60, 410, 640), L(110, 460, 530, 460), L(110, 240, 530, 240)]),
        ('*', 440, vec![L(220, 660, 220, 420), L(110, 600, 330, 480), L(110, 480, 330, 600)]),
    ]
}

/// The whole font: glyph 0 empty, the letters, two marks, then accented
/// letters made of a letter and a mark (composite glyphs).
pub fn spec() -> Spec {
    let letters = letters();
    let mut glyphs = vec![Glyph { advance: 600, shape: Shape::Empty }];
    let mut chars = Vec::new();
    for (i, (c, advance, strokes)) in letters.iter().enumerate() {
        let shape = if strokes.is_empty() { Shape::Empty } else { Shape::Simple(contours(strokes)) };
        glyphs.push(Glyph { advance: *advance, shape });
        chars.push((*c, i as u16 + 1));
    }
    let plain = chars.clone();
    let id = |c: char| plain.iter().find(|p| p.0 == c).expect("a letter of the font").1;
    let dieresis = glyphs.len() as u16;
    glyphs.push(Glyph { advance: 0, shape: Shape::Simple(contours(&[D(0, 820), D(200, 820)])) });
    let acute = dieresis + 1;
    glyphs.push(Glyph { advance: 0, shape: Shape::Simple(contours(&[L(0, 560, 100, 680)])) });
    for (c, base, mark, dx, dy) in [
        ('\u{c4}', 'A', dieresis, 240, 0),
        ('\u{d6}', 'O', dieresis, 260, 0),
        ('\u{dc}', 'U', dieresis, 240, 0),
        ('\u{e4}', 'a', dieresis, 190, -220),
        ('\u{f6}', 'o', dieresis, 190, -220),
        ('\u{fc}', 'u', dieresis, 190, -220),
        ('\u{e9}', 'e', acute, 250, 0),
    ] {
        let b = id(base);
        let advance = glyphs[b as usize].advance;
        chars.push((c, glyphs.len() as u16));
        glyphs.push(Glyph { advance, shape: Shape::Composite(vec![Part::at(b, 0, 0), Part::at(mark, dx, dy)]) });
    }
    // Kerning by classes. Left: 1 A, 2 T F P, 3 V W Y, 4 L. Right: 1 A, 2 V W Y, 3 T,
    // 4 round lowercase, 5 period and comma.
    fn class(list: &'static str, n: u16) -> impl Iterator<Item = (char, u16)> {
        list.chars().map(move |c| (c, n))
    }
    let left: Vec<(u16, u16)> = class("A", 1)
        .chain(class("TFP", 2))
        .chain(class("VWY", 3))
        .chain(class("L", 4))
        .map(|(c, n)| (id(c), n))
        .collect();
    let right: Vec<(u16, u16)> = class("A", 1)
        .chain(class("VWY", 2))
        .chain(class("T", 3))
        .chain(class("aceogqdsu", 4))
        .chain(class(".,", 5))
        .map(|(c, n)| (id(c), n))
        .collect();
    #[rustfmt::skip]
    let values = vec![
        vec![0, 0, 0, 0, 0, 0],
        vec![0, 0, -80, -70, 0, 0],
        vec![0, -70, 0, 0, -80, -100],
        vec![0, -80, 0, 0, -60, -90],
        vec![0, 0, -90, -90, 0, 0],
    ];
    Spec {
        ascender: 900,
        descender: -250,
        line_gap: 50,
        glyphs,
        chars,
        cmap12: true,
        gpos: Some(Gpos::Classes { left, right, values }),
        ..Spec::default()
    }
}

#[test]
fn the_font_file_is_the_generated_one() {
    let bytes = writer::write(&spec());
    if std::env::var_os("UPDATE_PICTURES").is_some() {
        std::fs::create_dir_all("levels/fonts").unwrap();
        std::fs::write(PATH, &bytes).unwrap();
    }
    let on_disk = std::fs::read(PATH).unwrap_or_default();
    assert!(on_disk == bytes, "{PATH} differs from the generator; run with UPDATE_PICTURES=1 to write it");
    let font = Font::load(PATH).unwrap();
    assert_eq!(font.line_height(), 1200);
    for c in "AZaz09.,?\u{c4}\u{e9}".chars() {
        assert!(font.glyph(c).is_some(), "{c}");
    }
    assert_eq!(font.glyph('\u{263A}'), None, "a character it lacks");
    let [a, v, t, o] = ['A', 'V', 'T', 'o'].map(|c| font.glyph(c).unwrap());
    assert_eq!((font.kerning(a, v), font.kerning(v, a), font.kerning(t, o), font.kerning(o, t)), (-80, -80, -80, 0));
    // The accented letter is its letter plus a mark above it.
    let (ae, base) = (font.outline(font.glyph('\u{c4}').unwrap()), font.outline(a));
    assert!(ae.points.len() > base.points.len());
    assert!(ae.bounds().unwrap().3 > 800.0 && base.bounds().unwrap().3 <= 700.0);
}
