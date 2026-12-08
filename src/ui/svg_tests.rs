//! Tests of the SVG subset: what reads, what is refused with its line, and
//! the areas the drawn shapes cover.

use super::super::read;

fn alpha(text: &str, w: u32, h: u32) -> Vec<u8> {
    super::draw(&read(text).expect("reads"), w, h).iter().map(|p| p[3]).collect()
}

fn area(a: &[u8]) -> f64 {
    a.iter().map(|&v| v as f64 / 255.0).sum()
}

#[test]
fn a_filled_square_covers_exactly_its_pixels() {
    let a = alpha(r#"<svg viewBox="0 0 10 10"><path d="M2 2 H8 V8 H2 Z"/></svg>"#, 10, 10);
    assert_eq!(a[2 * 10 + 2], 255);
    assert_eq!(a[7 * 10 + 7], 255);
    assert_eq!((a[0], a[8 * 10 + 8], a[10 + 5]), (0, 0, 0));
    assert_eq!(area(&a), 36.0);
}

#[test]
fn relative_commands_curves_and_arcs_cover_the_right_area() {
    // A circle of radius 8 from two arcs, drawn at 4x: area pi * 32^2.
    let circle = r##"<svg viewBox="0 0 20 20"><path d="M2 10 a8 8 0 1 0 16 0 a8 8 0 1 0 -16 0z" fill="#fff"/></svg>"##;
    let a = alpha(circle, 80, 80);
    let want = std::f64::consts::PI * 32.0 * 32.0;
    assert!((area(&a) - want).abs() < want * 0.002, "{} vs {want}", area(&a));
    // A quadratic hump: the area under y = 4x(1-x) scaled is 2/3 of its box.
    let hump = r#"<svg viewBox="0 0 10 10"><path d="M0 10 Q5 -10 10 10 Z"/></svg>"#;
    assert!((area(&alpha(hump, 100, 100)) - 100.0 * 100.0 * 2.0 / 3.0).abs() < 30.0);
    // Holes wound the other way stay empty (non-zero).
    let ring = r#"<svg viewBox="0 0 10 10"><path d="M0 0h10v10h-10z M3 3v4h4v-4z"/></svg>"#;
    assert_eq!(area(&alpha(ring, 10, 10)), 100.0 - 16.0);
}

#[test]
fn strokes_have_their_width_caps_and_joins() {
    let line = |cap: &str| {
        let svg = format!(
            r#"<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="{cap}"><path d="M5 10 L15 10"/></svg>"#
        );
        area(&alpha(&svg, 20, 20))
    };
    assert!((line("butt") - 20.0).abs() < 0.01, "10 long, 2 wide: {}", line("butt"));
    assert!((line("square") - 24.0).abs() < 0.01, "1 more at each end: {}", line("square"));
    let round = 20.0 + std::f64::consts::PI;
    assert!((line("round") - round).abs() < 0.05, "half circles at the ends: {}", line("round"));
    // A right-angle corner with a miter fills the corner square; a bevel cuts half of it.
    let corner = |join: &str| {
        let svg = format!(
            r##"<svg viewBox="0 0 20 20" fill="none" stroke="#000" stroke-width="2" stroke-linejoin="{join}"><path d="M4 10 L10 10 L10 16"/></svg>"##
        );
        area(&alpha(&svg, 20, 20))
    };
    assert!((corner("miter") - corner("bevel") - 0.5).abs() < 0.01, "{} {}", corner("miter"), corner("bevel"));
    // currentColor is white, so the tint colors it.
    let icon = read(r#"<svg viewBox="0 0 4 4"><path d="M0 0h4v4z" fill="currentColor"/></svg>"#).unwrap();
    assert_eq!(super::draw(&icon, 4, 4)[3], [255, 255, 255, 255], "top right, inside the triangle");
}

#[test]
fn anything_outside_the_subset_is_refused_with_its_line() {
    for (svg, line, says) in [
        ("<svg viewBox=\"0 0 1 1\">\n<circle r=\"1\"/>\n</svg>", 2, "<circle> is not in the subset"),
        ("<svg viewBox=\"0 0 1 1\">\n<path d=\"M0 0L1 1\" opacity=\"0.5\"/></svg>", 2, "opacity"),
        ("<svg viewBox=\"0 0 1 1\" fill-rule=\"evenodd\"><path d=\"M0 0L1 1\"/></svg>", 1, "only nonzero"),
        ("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0 R1 1\"/></svg>", 1, "'R'"),
        ("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0 L1\"/></svg>", 1, "needs 2 numbers"),
        ("<svg><path d=\"M0 0L1 1\"/></svg>", 1, "viewBox"),
        ("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0\" fill=\"red\"/></svg>", 1, "'red'"),
        ("<svg viewBox=\"0 0 1 1\">\n\n<g><path d=\"M0 0\"/></g></svg>", 3, "<g>"),
        // Never a panic or a picture of NaN: a non-ASCII color, infinite sizes and numbers.
        ("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0\" fill=\"#a\u{e9}\u{20ac}\"/></svg>", 1, "color"),
        ("<svg viewBox=\"0 0 1e999 1\"><path d=\"M0 0L1 1\"/></svg>", 1, "viewBox"),
        ("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0L1e999 1\"/></svg>", 1, "not a number"),
    ] {
        let (at, what) = read(svg).expect_err(svg);
        assert_eq!(at, line, "{svg}: {what}");
        assert!(what.contains(says), "{svg}: {what}");
    }
    // Comments, the xml line, and numbers packed like "1.5.5" or "1-2" read.
    let ok =
        "<?xml version=\"1.0\"?>\n<!-- an icon -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\" \
              width=\"24\"><path d=\"M0 0l1.5.5-1-2zm1 1c1 1 1 1 1 1s1 1 1 1q1 1 1 1t1 1H0V1\"/></svg>";
    assert!(read(ok).is_ok(), "{:?}", read(ok));
}
