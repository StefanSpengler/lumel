//! Damaged and hostile font files: each gives an error that says what is
//! wrong, and cut-short or randomly damaged files never make the reader panic.

use super::writer::{self, Glyph, Gpos, Part, Shape, Spec};
use super::*;

/// The test font with one table replaced.
fn with_table(tag: &[u8; 4], data: Vec<u8>) -> Vec<u8> {
    let mut tables = writer::tables(&spec());
    match tables.iter_mut().find(|t| &t.0 == tag) {
        Some(t) => t.1 = data,
        None => tables.push((*tag, data)),
    }
    writer::assemble(tables)
}

fn without_table(tag: &[u8; 4]) -> Vec<u8> {
    writer::assemble(writer::tables(&spec()).into_iter().filter(|t| &t.0 != tag).collect())
}

fn table(tag: &[u8; 4]) -> Vec<u8> {
    writer::tables(&spec()).into_iter().find(|t| &t.0 == tag).unwrap().1
}

fn patched(tag: &[u8; 4], at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut t = table(tag);
    t[at..at + bytes.len()].copy_from_slice(bytes);
    with_table(tag, t)
}

#[test]
fn broken_files_give_clear_errors() {
    let good = writer::write(&spec());
    let mut otf = good.clone();
    otf[..4].copy_from_slice(b"OTTO");
    let mut ttc = good.clone();
    ttc[..4].copy_from_slice(b"ttcf");
    let mut table_past_end = good.clone();
    table_past_end[12 + 8..12 + 12].copy_from_slice(&0x00ff_0000u32.to_be_bytes()); // first record's offset
    let looping = Spec {
        glyphs: vec![Glyph::default(), Glyph { advance: 1, shape: Shape::Composite(vec![Part::at(1, 0, 0)]) }],
        chars: vec![('A', 1)],
        ..Spec::default()
    };
    let missing_part = Spec {
        glyphs: vec![Glyph::default(), Glyph { advance: 1, shape: Shape::Composite(vec![Part::at(7, 0, 0)]) }],
        ..Spec::default()
    };
    let mut bad_points = spec();
    bad_points.glyphs[5] = Glyph {
        advance: 1,
        shape: Shape::Composite(vec![Part { glyph: 1, dx: 40, dy: 0, by_points: true, scale: None }]),
    };
    let mut no_unicode = table(b"cmap");
    no_unicode[4..6].copy_from_slice(&[0, 1]); // both maps: platform Macintosh
    no_unicode[12..14].copy_from_slice(&[0, 1]);
    let mut loca_back = table(b"loca");
    loca_back[2..4].copy_from_slice(&[0x7f, 0xff]);
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"GIF89a".to_vec(), "not a TrueType font"),
        (vec![0, 1], "too short"),
        (otf, "CFF outlines"),
        (ttc, "font collection"),
        (good[..40].to_vec(), "ends too early"),
        (table_past_end, "past the end of the file"),
        (without_table(b"glyf"), "no glyf table (no TrueType outlines)"),
        (without_table(b"cmap"), "no cmap table"),
        (without_table(b"hhea"), "no hhea table"),
        (patched(b"head", 12, &[0, 0, 0, 0]), "wrong magic number"),
        (patched(b"head", 18, &[0, 0]), "0 units per em"),
        (patched(b"head", 50, &[0, 7]), "unknown loca format 7"),
        (patched(b"maxp", 4, &[0, 0]), "no glyphs"),
        (patched(b"hhea", 34, &[0, 9]), "9 advances for 6 glyphs"),
        (with_table(b"loca", loca_back), "goes backwards"),
        (patched(b"loca", 12, &[0x7f, 0xff]), "past the end of the glyf table"),
        (writer::write(&looping), "nest more than 8 deep"),
        (writer::write(&missing_part), "glyph 7, but the font has 2"),
        (writer::write(&bad_points), "point 40 and 0, which don't exist"),
        (with_table(b"cmap", no_unicode), "no Unicode map"),
        (patched(b"GPOS", 0, &[0, 2]), "GPOS table has version 2"),
    ];
    for (bytes, wanted) in cases {
        let err = Font::parse(&bytes).unwrap_err();
        assert!(err.contains(wanted), "{wanted}: {err}");
    }
}

fn spec() -> Spec {
    Spec { gpos: Some(Gpos::Pairs(vec![(1, 2, -50)])), kern: vec![(1, 2, -9)], ..super::spec() }
}

#[test]
fn a_file_cut_short_anywhere_is_an_error_not_a_panic() {
    let classes = Gpos::Classes { left: vec![(1, 1)], right: vec![(2, 1)], values: vec![vec![0, 0], vec![0, -40]] };
    for spec in [spec(), Spec { gpos: Some(classes), extension: true, long_loca: true, ..super::spec() }] {
        let good = writer::write(&spec);
        assert!(Font::parse(&good).is_ok());
        for len in 0..good.len() {
            // Only the padding after the last table may go without harm.
            if let Ok(font) = Font::parse(&good[..len]) {
                assert!(len + 4 > good.len(), "cut to {len} of {} bytes still read", good.len());
                assert_eq!(font.glyph_count(), 6);
            }
        }
    }
}

/// xorshift64: the same "random" damage every run.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn randomly_damaged_files_never_panic() {
    let good = writer::write(&spec());
    let mut state = 0x9e37_79b9_7f4a_7c15;
    let mut errors = 0;
    for _ in 0..4000 {
        let mut bad = good.clone();
        for _ in 0..1 + next(&mut state) % 6 {
            let at = (next(&mut state) % bad.len() as u64) as usize;
            bad[at] = next(&mut state) as u8;
        }
        match Font::parse(&bad) {
            Ok(font) => {
                // Whatever was read must be usable without a panic too.
                for g in 0..font.glyph_count() as u16 {
                    let o = font.outline(g);
                    raster::rasterize(o, 50.0, font.units_per_em());
                    font.kerning(g, 2);
                }
                for c in "ABCD".chars() {
                    let _ = font.glyph(c);
                }
            }
            Err(e) => {
                assert!(!e.is_empty());
                errors += 1;
            }
        }
    }
    assert!(errors > 100, "only {errors} damaged files were refused: is the damage landing?");
}

#[test]
fn huge_counts_are_turned_away_before_memory_is_asked_for() {
    // A cmap format 12 claiming 4 billion groups, and a glyph claiming 65,535 points.
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&[0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12]);
    cmap.extend_from_slice(&[0, 12, 0, 0, 0, 0, 0, 28, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    let err = Font::parse(&with_table(b"cmap", cmap)).unwrap_err();
    assert!(err.contains("ends too early"), "{err}");
    let mut glyf = table(b"glyf");
    // Glyph 1 (the square) starts at 0: one contour ending at point 65534.
    glyf[10..12].copy_from_slice(&[0xff, 0xfe]);
    let err = Font::parse(&with_table(b"glyf", glyf)).unwrap_err();
    assert!(err.contains("glyph 1"), "{err}");
}
