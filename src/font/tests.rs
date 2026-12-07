//! Font reading tests on fonts written in code (`tests/writer.rs`): every
//! table and both kinds of glyph read back as written. `tests/broken.rs`:
//! damaged files.

mod broken;
pub mod writer;

use super::*;
use writer::{Glyph, Gpos, Part, Shape, Spec};

fn square(x: i16, y: i16, size: i16) -> Vec<(i16, i16, bool)> {
    vec![(x, y, true), (x, y + size, true), (x + size, y + size, true), (x + size, y, true)]
}

/// .notdef, a square "A", a curved "B", "C" = A moved and scaled, space, "D" = A by points.
pub fn spec() -> Spec {
    let curve = vec![(0, 0, true), (0, 700, true), (300, 700, true), (600, 350, false), (300, 0, true)];
    Spec {
        glyphs: vec![
            Glyph { advance: 500, shape: Shape::Empty },
            Glyph { advance: 600, shape: Shape::Simple(vec![square(50, 0, 500)]) },
            Glyph { advance: 650, shape: Shape::Simple(vec![curve, square(100, 300, 100)]) },
            Glyph {
                advance: 700,
                shape: Shape::Composite(vec![
                    Part::at(1, 10, -20),
                    Part { glyph: 1, dx: 300, dy: 0, by_points: false, scale: Some(8192) },
                ]),
            },
            Glyph { advance: 250, shape: Shape::Empty },
            Glyph {
                advance: 600,
                shape: Shape::Composite(vec![
                    Part::at(1, 0, 0),
                    // Point 2 of what is there (the corner 550,500) meets point 0 of the part.
                    Part { glyph: 1, dx: 2, dy: 0, by_points: true, scale: None },
                ]),
            },
        ],
        chars: vec![('A', 1), ('B', 2), ('C', 3), (' ', 4), ('D', 5), ('\u{1F600}', 2)],
        cmap12: true,
        ..Spec::default()
    }
}

#[test]
fn metrics_and_advances_read_back() {
    let font = Font::parse(&writer::write(&spec())).unwrap();
    assert_eq!((font.units_per_em(), font.ascender(), font.descender(), font.line_gap()), (1000, 800, -200, 0));
    assert_eq!(font.line_height(), 1000);
    assert_eq!(font.glyph_count(), 6);
    assert_eq!((0..6).map(|g| font.advance(g)).collect::<Vec<_>>(), [500, 600, 650, 700, 250, 600]);
    assert_eq!(font.scale(32.0), 0.032);
    assert_eq!(font.advance(99), 0, "an unknown glyph has no advance");
    assert_eq!(font.outline(99), &Outline::default());
}

#[test]
fn both_character_maps_find_every_glyph() {
    for (cmap4, cmap12) in [(true, false), (false, true), (true, true)] {
        let font = Font::parse(&writer::write(&Spec { cmap4, cmap12, ..spec() })).unwrap();
        let found: Vec<_> = "ABC D".chars().map(|c| font.glyph(c)).collect();
        assert_eq!(found, [Some(1), Some(2), Some(3), Some(4), Some(5)], "{cmap4} {cmap12}");
        assert_eq!(font.glyph('Z'), None);
        // Past the first 65,536 characters only format 12 reaches.
        assert_eq!(font.glyph('\u{1F600}'), cmap12.then_some(2), "{cmap4} {cmap12}");
    }
}

#[test]
fn a_shared_tail_of_advances_repeats_the_last() {
    let font = Font::parse(&writer::write(&Spec { metrics: Some(2), ..spec() })).unwrap();
    assert_eq!((0..6).map(|g| font.advance(g)).collect::<Vec<_>>(), [500, 600, 600, 600, 600, 600]);
}

#[test]
fn simple_glyphs_read_back_point_for_point() {
    for long_loca in [false, true] {
        let font = Font::parse(&writer::write(&Spec { long_loca, ..spec() })).unwrap();
        let a = font.outline(1);
        assert_eq!(a.ends, [4]);
        assert_eq!(a.points, [(50.0, 0.0, true), (50.0, 500.0, true), (550.0, 500.0, true), (550.0, 0.0, true)]);
        let b = font.outline(2);
        assert_eq!(b.ends, [5, 9]);
        assert_eq!(b.points[3], (600.0, 350.0, false), "off-curve points stay off-curve");
        assert!(font.outline(0).points.is_empty() && font.outline(4).points.is_empty());
        assert_eq!(b.bounds(), Some((0.0, 0.0, 600.0, 700.0)));
    }
}

#[test]
fn composite_glyphs_move_scale_and_line_up_their_parts() {
    let font = Font::parse(&writer::write(&spec())).unwrap();
    let c = font.outline(3);
    assert_eq!(c.ends, [4, 8]);
    assert_eq!(c.points[0], (60.0, -20.0, true), "moved by 10, -20");
    // Half size (8192/16384), then moved by 300: (50, 0) -> (325, 0), (550, 500) -> (575, 250).
    assert_eq!(c.points[4], (325.0, 0.0, true));
    assert_eq!(c.points[6], (575.0, 250.0, true));
    let d = font.outline(5);
    assert_eq!(d.points[4], d.points[2], "the part's point 0 sits on point 2");
    assert_eq!(d.points[4], (550.0, 500.0, true));
}

#[test]
fn segments_close_every_contour_and_follow_the_curves() {
    let font = Font::parse(&writer::write(&spec())).unwrap();
    let segs = font.outline(2).segments();
    // Curve contour: 2 lines, 1 curve, the closing line; square: 4 lines.
    assert_eq!(segs.len(), 8);
    assert_eq!(segs[2], [(300.0, 700.0), (600.0, 350.0), (300.0, 0.0)]);
    assert_eq!(segs[3][2], (0.0, 0.0), "closed back to the start");
    // Two off-curve points in a row get an on-curve point halfway between them.
    let o = Outline {
        points: vec![(0.0, 0.0, true), (0.0, 10.0, false), (10.0, 10.0, false), (10.0, 0.0, true)],
        ends: vec![4],
    };
    let s = o.segments();
    assert_eq!(s[0], [(0.0, 0.0), (0.0, 10.0), (5.0, 10.0)]);
    assert_eq!(s[1], [(5.0, 10.0), (10.0, 10.0), (10.0, 0.0)]);
    // A contour of off-curve points only starts between its last and first.
    let all_off = Outline { points: vec![(0.0, 0.0, false), (10.0, 0.0, false), (10.0, 10.0, false)], ends: vec![3] };
    let s = all_off.segments();
    assert_eq!(s.len(), 3);
    assert_eq!(s[0][0], s[2][2]);
}

#[test]
fn kerning_from_the_kern_table() {
    let font = Font::parse(&writer::write(&Spec { kern: vec![(1, 2, -80), (2, 1, 40)], ..spec() })).unwrap();
    assert_eq!((font.kerning(1, 2), font.kerning(2, 1), font.kerning(1, 1)), (-80, 40, 0));
}

#[test]
fn kerning_from_gpos_pairs_and_classes() {
    let pairs = Gpos::Pairs(vec![(1, 2, -70), (1, 3, -30), (2, 1, 15)]);
    // Left classes: A=1, B=2; right classes: A=1, C=2 (B is class 0).
    let classes = Gpos::Classes {
        left: vec![(1, 1), (2, 2)],
        right: vec![(1, 1), (3, 2)],
        values: vec![vec![0, 0, 0], vec![5, -60, -25], vec![-10, 20, 0]],
    };
    for extension in [false, true] {
        let font = Font::parse(&writer::write(&Spec { gpos: Some(pairs.clone()), extension, ..spec() })).unwrap();
        assert_eq!((font.kerning(1, 2), font.kerning(1, 3), font.kerning(2, 1)), (-70, -30, 15));
        assert_eq!(font.kerning(3, 1), 0, "a first glyph not covered");
        let font = Font::parse(&writer::write(&Spec { gpos: Some(classes.clone()), extension, ..spec() })).unwrap();
        // (A, B): left class 1, right class 0 -> 5; (A, A): -60; (A, C): -25; (B, A): 20.
        let got = [font.kerning(1, 2), font.kerning(1, 1), font.kerning(1, 3), font.kerning(2, 1)];
        assert_eq!(got, [5, -60, -25, 20], "extension {extension}");
        assert_eq!(font.kerning(3, 1), 0);
    }
    // GPOS wins over the old kern table when a font has both.
    let both = Spec { gpos: Some(pairs), kern: vec![(1, 2, -999)], ..spec() };
    assert_eq!(Font::parse(&writer::write(&both)).unwrap().kerning(1, 2), -70);
}

#[test]
fn the_same_bytes_give_the_same_id() {
    let bytes = writer::write(&spec());
    let (a, b) = (Font::parse(&bytes).unwrap(), Font::parse(&bytes).unwrap());
    assert_eq!(a.id(), b.id());
    assert_eq!(a, b);
    let other = Font::parse(&writer::write(&Spec { ascender: 900, ..spec() })).unwrap();
    assert_ne!(a.id(), other.id());
    assert_eq!(a.clone().id(), a.id(), "clones share the font");
}

#[test]
fn loading_a_missing_file_names_it() {
    let err = Font::load("no/such/font.ttf").unwrap_err();
    assert!(err.contains("no/such/font.ttf"), "{err}");
}
