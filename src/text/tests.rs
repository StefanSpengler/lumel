//! Layout, atlas and drawing tests on a font written in code: blocks for
//! letters with known advances, so every position can be worked out by hand.

use super::*;
use crate::font::tests::writer::{self, Glyph, Gpos, Shape, Spec};

fn block(x0: i16, x1: i16, y0: i16, y1: i16) -> Shape {
    Shape::Simple(vec![vec![(x0, y0, true), (x0, y1, true), (x1, y1, true), (x1, y0, true)]])
}

/// em 1000, ascender 800, descender -200, gap 200 (lines 1200 apart).
/// A and V: 600 wide, kerned -100 as a pair; space 250; hyphen 300; x 500;
/// o: 600 advance, ink from 100 to 500.
fn font() -> Font {
    let glyphs = vec![
        Glyph { advance: 500, shape: Shape::Empty },
        Glyph { advance: 600, shape: block(0, 600, 0, 700) },
        Glyph { advance: 600, shape: block(0, 600, 0, 700) },
        Glyph { advance: 250, shape: Shape::Empty },
        Glyph { advance: 300, shape: block(0, 300, 300, 400) },
        Glyph { advance: 500, shape: block(0, 500, 0, 500) },
        Glyph { advance: 600, shape: block(100, 500, 0, 500) },
    ];
    let spec = Spec {
        line_gap: 200,
        glyphs,
        chars: vec![('A', 1), ('V', 2), (' ', 3), ('-', 4), ('x', 5), ('o', 6)],
        gpos: Some(Gpos::Pairs(vec![(1, 2, -100)])),
        ..Spec::default()
    };
    Font::parse(&writer::write(&spec)).unwrap()
}

fn xs(l: &Layout) -> Vec<i32> {
    l.glyphs.iter().map(|g| g.x).collect()
}

#[test]
fn kerning_moves_the_pair_together_and_starts_snap_to_pixels() {
    // 10 px em: 0.01 px a unit. A at 0, V at 6 - 1 = 5, x at 5 + 6 = 11.
    let l = layout(&font(), 10.0, "AVx", None, Align::Left);
    assert_eq!(xs(&l), [0, 5, 11]);
    assert_eq!(l.size(), (16, 12));
    assert_eq!(l.lines[0].baseline, 8);
    // 15 px: V's pen at 7.5 rounds up to 8, x's at 16.5 to 17. Widths round up.
    let l = layout(&font(), 15.0, "AVx", None, Align::Left);
    assert_eq!(xs(&l), [0, 8, 17]);
    assert_eq!(l.size(), (24, 18));
    // "VA" is not a kerned pair.
    assert_eq!(xs(&layout(&font(), 10.0, "VA", None, Align::Left)), [0, 6]);
}

#[test]
fn newlines_make_lines_a_line_height_apart() {
    let l = layout(&font(), 10.0, "A\nxx\r\n\nV", None, Align::Left);
    let baselines: Vec<i32> = l.lines.iter().map(|l| l.baseline).collect();
    assert_eq!(baselines, [8, 20, 32, 44]);
    assert_eq!(l.size(), (10, 48));
    assert_eq!(l.lines[2].glyphs.len(), 0, "an empty line still takes its place");
    assert_eq!(layout(&font(), 10.0, "", None, Align::Left).size(), (0, 12), "no text is one empty line");
}

#[test]
fn wrapping_breaks_at_spaces_and_after_hyphens() {
    // "xx xx xx" at 10 px: words 10 px, spaces 2.5 px. 25 px fits "xx xx".
    let l = layout(&font(), 10.0, "xx xx xx", Some(25.0), Align::Left);
    let lines: Vec<_> = l.lines.iter().map(|l| (l.glyphs.len(), l.width)).collect();
    assert_eq!(lines, [(6, 23), (2, 10)], "the space after a line hangs, uncounted");
    assert_eq!(l.glyphs[6].x, 0, "the next line starts at the left");
    // After a hyphen: "xx-xx" in 14 px breaks after "xx-" (13 px).
    let l = layout(&font(), 10.0, "xx-xx", Some(14.0), Align::Left);
    assert_eq!(l.lines.iter().map(|l| l.glyphs.len()).collect::<Vec<_>>(), [3, 2]);
    // A word wider than the line breaks between letters.
    let l = layout(&font(), 10.0, "xxxxx", Some(12.0), Align::Left);
    assert_eq!(l.lines.iter().map(|l| l.glyphs.len()).collect::<Vec<_>>(), [2, 2, 1]);
    // Narrower than one letter: still one letter a line, never stuck.
    let l = layout(&font(), 10.0, "xxx", Some(1.0), Align::Left);
    assert_eq!(l.lines.len(), 3);
    // Everything fits: one line, as without a width.
    assert_eq!(
        xs(&layout(&font(), 10.0, "xx xx", Some(100.0), Align::Left)),
        xs(&layout(&font(), 10.0, "xx xx", None, Align::Left))
    );
}

#[test]
fn lines_align_in_the_wrap_width_or_the_widest_line() {
    let l = layout(&font(), 10.0, "xxx\nx", None, Align::Center);
    assert_eq!((l.lines[0].x, l.lines[1].x), (0, 5));
    let l = layout(&font(), 10.0, "xxx\nx", None, Align::Right);
    assert_eq!((l.lines[0].x, l.lines[1].x, l.glyphs[3].x), (0, 10, 10));
    let l = layout(&font(), 10.0, "x", Some(41.0), Align::Center);
    assert_eq!((l.box_width, l.lines[0].x, l.size().0), (41, 18, 5));
    assert_eq!(Align::from_name("centre"), Some(Align::Center));
    assert_eq!(Align::from_name("middle"), None);
}

#[test]
fn a_missing_character_is_a_box_with_a_hole() {
    let f = font();
    let l = layout(&f, 50.0, "A\u{263A}x", None, Align::Left);
    assert_eq!(l.glyphs[1].glyph, MISSING);
    // The box advances like glyph 0 (500 units = 25 px).
    assert_eq!(xs(&l), [0, 30, 55]);
    let mut glyphs = Glyphs::default();
    let a = glyphs.atlas(&f, 50.0);
    let e = glyphs.atlases[a].entry(MISSING);
    assert!(e.width > 10 && e.height > 20, "{e:?}");
    let at = |x: u32, y: u32| glyphs.atlases[a].at(e.x + x, e.y + y);
    assert_eq!(at(e.width / 2, e.height / 2), 0, "hollow");
    assert!(at(e.width / 2, 1) > 200, "solid edge");
    // Control characters draw nothing; a tab is a space.
    assert_eq!(xs(&layout(&f, 10.0, "x\u{7}x\tx", None, Align::Left)), [0, 5, 10, 13]);
}

#[test]
fn each_glyph_is_baked_once_per_font_and_size() {
    let f = font();
    let mut glyphs = Glyphs::default();
    let a = glyphs.atlas(&f, 20.0);
    let first = glyphs.atlases[a].entry(5);
    let version = glyphs.atlases[a].version;
    assert_eq!(glyphs.atlases[a].entry(5), first);
    assert_eq!(glyphs.atlases[a].version, version, "nothing baked again");
    assert_eq!(glyphs.atlas(&f.clone(), 20.0), a, "a clone is the same font");
    assert_ne!(glyphs.atlas(&f, 21.0), a, "another size is another atlas");
    // x: 10 x 10 px of full coverage, sitting on the baseline.
    assert_eq!((first.width, first.height, first.left, first.top), (10, 10, 0, -10));
    assert!((0..10).all(|y| (0..10).all(|x| glyphs.atlases[a].at(first.x + x, first.y + y) == 255)));
    // Many glyphs: the atlas grows and keeps the ones already baked.
    let big = glyphs.atlas(&f, 300.0);
    let one = glyphs.atlases[big].entry(1);
    for g in [2, 4, 5, MISSING] {
        glyphs.atlases[big].entry(g);
    }
    let atlas = &glyphs.atlases[big];
    assert_eq!(atlas.get(1), Some(one));
    assert_eq!(atlas.at(one.x + 5, one.y + 5), 255);
    assert!(atlas.width >= 2400 && atlas.height >= 210);
}

#[test]
fn a_full_atlas_stops_at_the_cards_limit_and_skips_the_glyph() {
    // At 5800 px: A and V 3480 x 4060, x 2900 x 2900, o 2320 x 2900, the box 4060 tall.
    // One a row; four rows fill 13,924 of 16,384 rows, so the box no longer fits.
    let f = font();
    let mut glyphs = Glyphs::default();
    let a = glyphs.atlas(&f, 5800.0);
    let atlas = &mut glyphs.atlases[a];
    for g in [1, 2, 5, 6] {
        assert!(atlas.entry(g).width > 2000, "glyph {g}");
    }
    assert_eq!(atlas.entry(MISSING).width, 0);
    assert_eq!(atlas.height, atlas::MAX_HEIGHT);
    // A glyph past the rasterizer's 4096 px draws nothing either.
    let huge = glyphs.atlas(&f, 9000.0);
    assert_eq!(glyphs.atlases[huge].entry(1).width, 0);
}

#[test]
fn atlas_memory_stays_bounded_however_many_sizes_come_and_go() {
    // Text at 500 different sizes (an animated size, say): the atlases kept
    // never pass the caps, and a size drawn every frame is never dropped.
    let f = font();
    let mut glyphs = Glyphs::default();
    let steady = layout(&f, 24.0, "AVxo", None, Align::Left);
    let mut most = (0, 0);
    for i in 0..500 {
        let px = 8.0 + i as f32 * 0.75;
        let moving = layout(&f, px, "AVxo-\u{263A}", None, Align::Left);
        let q = quads(&mut glyphs, &[TextDraw::new(&steady, 0, 0, 0xffffff), TextDraw::new(&moving, 0, 40, 0xffffff)]);
        assert!(q.len() >= 8, "both texts draw: {}", q.len());
        most = (most.0.max(glyphs.atlases.len()), most.1.max(glyphs.bytes()));
    }
    assert!(most.0 <= atlas::MOST_ATLASES + 1, "{} atlases at most", most.0);
    assert!(most.1 <= atlas::MOST_TOTAL_BYTES + (4096 << 14), "{} bytes at most", most.1);
    let a = glyphs.atlas(&f, 24.0);
    assert!(glyphs.atlases[a].get(1).is_some(), "the steady size kept its glyphs");
    // An atlas a draw fills up starts again with only that draw's glyphs.
    let huge = layout(&f, 5800.0, "AVxo\u{263A}", None, Align::Left);
    let q = quads(&mut glyphs, &[TextDraw::new(&huge, 0, 0, 0xffffff)]);
    assert_eq!(q.len(), 4, "four fit, the box doesn't (a_full_atlas_stops_at_the_cards_limit...)");
    let q = quads(&mut glyphs, &[TextDraw::new(&layout(&f, 5800.0, "\u{263A}", None, Align::Left), 0, 0, 0)]);
    assert_eq!(q.len(), 1, "a full atlas made room for the next draw's glyph");
}

fn picture(w: usize, h: usize, color: u32) -> Vec<u32> {
    vec![color; w * h]
}

#[test]
fn drawing_blends_coverage_times_color_over_the_picture() {
    let f = font();
    let mut glyphs = Glyphs::default();
    // "x" at 10 px is a 5 x 5 solid block standing on the baseline (8).
    let l = layout(&f, 10.0, "x", None, Align::Left);
    let mut px = picture(20, 20, 0x102030);
    draw(&mut px, 20, 20, &mut glyphs, &[TextDraw::new(&l, 3, 4, 0xff8000)]);
    // Baseline at 4 + 8 = 12, so rows 7..12, columns 3..8.
    let lit: Vec<usize> = (0..400).filter(|&i| px[i] != 0x102030).collect();
    assert_eq!(lit.len(), 25);
    assert_eq!(px[7 * 20 + 3], 0xff8000);
    assert_eq!(px[11 * 20 + 7], 0xff8000);
    assert_eq!(px[12 * 20 + 3], 0x102030);
    // Half opacity: (c * k + d * (255 - k) + 127) / 255 with k = (255 * 128 + 127) / 255 = 128.
    let mut px = picture(20, 20, 0x000000);
    let half = TextDraw { alpha: 128, ..TextDraw::new(&l, 3, 4, 0xffffff) };
    draw(&mut px, 20, 20, &mut glyphs, &[half]);
    assert_eq!(px[7 * 20 + 3], 0x808080);
    // Opacity 0 changes nothing.
    let mut px = picture(20, 20, 0x123456);
    draw(&mut px, 20, 20, &mut glyphs, &[TextDraw { alpha: 0, ..half }]);
    assert!(px.iter().all(|&p| p == 0x123456));
}

#[test]
fn glyphs_sharing_a_pixel_add_their_coverage_and_draws_stack_in_order() {
    let f = font();
    let mut glyphs = Glyphs::default();
    // "o" spans 100..500 units; at 5 px that is 0.5..2.5 px: columns 0 and 2
    // half covered (128), column 1 full. Two o's 2 px apart share column 2,
    // each half: as one draw the halves add up to full (255), not 128.
    let mut l = layout(&f, 5.0, "oo", None, Align::Left);
    l.glyphs[1].x = 2;
    let a = glyphs.atlas(&f, 5.0);
    let e = glyphs.atlases[a].entry(6);
    let row: Vec<u8> = (0..3).map(|x| glyphs.atlases[a].at(e.x + x, e.y + 1)).collect();
    assert_eq!((e.width, e.top, row), (3, -3, vec![128, 255, 128]));
    let mut px = picture(10, 10, 0);
    draw(&mut px, 10, 10, &mut glyphs, &[TextDraw::new(&l, 0, 0, 0xffffff)]);
    // Baseline at 4 (800 units); glyph row 1 is picture row 2.
    let y = 2 * 10;
    assert_eq!(&px[y..y + 6], &[0x808080, 0xffffff, 0xffffff, 0xffffff, 0x808080, 0]);
    // Two draws on the same spot: red, then blue over it, each blended in turn.
    // Column 0 (half): red k = 128 -> r = (255 * 128 + 127) / 255 = 128;
    // then blue k = 128 -> r = (128 * 127 + 127) / 255 = 64, b = 128.
    let mut px = picture(10, 10, 0);
    let (a, b) = (TextDraw::new(&l, 0, 0, 0xff0000), TextDraw::new(&l, 0, 0, 0x0000ff));
    draw(&mut px, 10, 10, &mut glyphs, &[a, b]);
    assert_eq!((px[y], px[y + 1]), (0x400080, 0x0000ff));
}

#[test]
fn letter_spacing_and_line_height_move_glyphs_and_lines_by_whole_pixels() {
    // 10 px em: x is 5 px; 2 px after each glyph.
    let f = font();
    let style = Style { letter_spacing: 2.0, ..Style::default() };
    let l = layout_styled(&f, 10.0, "xxx", None, Align::Left, &style);
    assert_eq!((xs(&l), l.size().0), (vec![0, 7, 14], 19), "the last glyph gets no space after it");
    // The font's lines are 12 px; at 20 the text sits in the middle of each: 8 + 4.
    let style = Style { line_height: Some(20.0), ..Style::default() };
    let l = layout_styled(&f, 10.0, "x\nx", None, Align::Left, &style);
    let baselines: Vec<i32> = l.lines.iter().map(|l| l.baseline).collect();
    assert_eq!((baselines, l.height), (vec![12, 32], 40));
    assert_eq!(layout_styled(&f, 10.0, "x\nx", None, Align::Left, &Style::default()).height, 24, "the font's own");
}

#[test]
fn max_lines_and_ellipsis_cut_what_does_not_fit() {
    // 30 px wraps "xx xx xx xx" into two lines; one line kept, ended in dots
    // (this font has no '.': three 5 px boxes) that still fit 30 px.
    let f = font();
    let style = Style { wrap: true, max_lines: Some(1), ellipsis: true, ..Style::default() };
    let l = layout_styled(&f, 10.0, "xx xx xx xx", Some(30.0), Align::Left, &style);
    let glyphs: Vec<u32> = l.glyphs.iter().map(|g| g.glyph).collect();
    assert_eq!((l.lines.len(), glyphs), (1, vec![5, 5, MISSING, MISSING, MISSING]));
    assert_eq!((l.size().0, l.height), (25, 12));
    // Without the ellipsis the line is only dropped.
    let style = Style { ellipsis: false, ..style };
    let l = layout_styled(&f, 10.0, "xx xx xx xx", Some(30.0), Align::Left, &style);
    assert_eq!((l.lines.len(), l.glyphs.len(), l.size().0), (1, 6, 23), "xx xx, its space hanging");
    // Not wrapping, a line wider than 30 px keeps as many letters as fit with the dots.
    let style = Style { ellipsis: true, ..Style::default() };
    let l = layout_styled(&f, 10.0, "xxxxxxxx", Some(30.0), Align::Left, &style);
    assert_eq!((l.glyphs.len(), l.size().0), (6, 30));
    let l = layout_styled(&f, 10.0, "xx", Some(30.0), Align::Right, &style);
    assert_eq!((xs(&l), l.size().0), (vec![20, 25], 10), "fits: untouched, aligned right in 30");
}

#[test]
fn text_off_the_picture_is_cut_not_a_crash() {
    let f = font();
    let mut glyphs = Glyphs::default();
    let l = layout(&f, 40.0, "AVx-x\nxx", None, Align::Left);
    let mut px = picture(16, 16, 0);
    for (x, y) in [(-30, -30), (10, 10), (-1000, 5), (5, 1000), (i32::MIN / 2, i32::MAX / 2)] {
        draw(&mut px, 16, 16, &mut glyphs, &[TextDraw::new(&l, x, y, 0xffffff)]);
    }
    assert!(px.iter().any(|&p| p != 0));
}

/// Every space between two words on a line keeps at least half its width:
/// snapping each glyph to a whole pixel may move the word after it by up to
/// half a space, never more. Swept over the real fonts, sizes from 6 to 40 px
/// in quarter pixels (what UI scales give, 13 px at 1100x650 is 7.8) and wrap
/// widths, checked on the layout and on the quads both renderers draw.
#[test]
fn a_space_between_words_never_loses_more_than_half_its_width() {
    let text = "Faded as one. Text wraps at the width of its column. A line height of 20 keeps the rows even, \
                and past three lines the rest is cut with an ellipsis, so the panel never grows: if fi of 7 f 1.";
    let fonts = ["SourceSans3-Regular.ttf", "SourceSans3-Semibold.ttf", "JetBrainsMono-Regular.ttf"];
    let mut glyphs = Glyphs::default();
    let mut worst: Option<(f64, String)> = None;
    for name in fonts {
        let font = Font::load(&format!("{}/scenes/fonts/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let shaped = shape::shape(&font, text);
        for step in 0..=136 {
            let px = 6.0 + step as f32 * 0.25;
            let to_px = |units: f64| units * px as f64 / font.units_per_em() as f64;
            for width in std::iter::once(None).chain((60..=420).step_by(36).map(|w| Some(w as f32))) {
                let l = layout(&font, px, text, width, Align::Left);
                assert_eq!(l.glyphs.len(), shaped.len(), "{name} {px} {width:?}: no glyph (or space) is dropped");
                for line in &l.lines {
                    let mut last: Option<usize> = None; // the last letter on this line so far
                    for i in line.glyphs.clone() {
                        if shaped[i].ch == ' ' {
                            continue;
                        }
                        if let Some(a) = last.filter(|&a| a + 1 < i) {
                            let units: f64 = shaped[a..i].iter().map(|g| (g.advance + g.kern) as f64).sum();
                            let spaces: f64 = shaped[a + 1..i].iter().map(|g| (g.advance + g.kern) as f64).sum();
                            let lost = to_px(units) - (l.glyphs[i].x - l.glyphs[a].x) as f64;
                            let share = lost / to_px(spaces);
                            if worst.as_ref().map_or(true, |w| share > w.0) {
                                let words: String = shaped[a..=i].iter().map(|g| g.ch).collect();
                                worst = Some((share, format!("{name} at {px} px, width {width:?}: {words:?}")));
                            }
                        }
                        last = Some(i);
                    }
                }
                // The card and the CPU draw these quads: each inked glyph sits at its pen plus its own left.
                let atlas = glyphs.atlas(&font, px);
                let inked: Vec<i32> = l
                    .glyphs
                    .iter()
                    .filter_map(|g| {
                        Some(glyphs.atlases[atlas].entry(g.glyph)).filter(|e| e.width > 0).map(|e| g.x + e.left)
                    })
                    .collect();
                let drawn: Vec<i32> =
                    quads(&mut glyphs, &[TextDraw::new(&l, 0, 0, 0xffffff)]).iter().map(|q| q.x).collect();
                assert_eq!(drawn, inked, "{name} {px} {width:?}");
            }
        }
    }
    let (share, at) = worst.unwrap();
    assert!(share <= 0.5, "a space lost {:.0}% of its width: {at}", share * 100.0);
}
