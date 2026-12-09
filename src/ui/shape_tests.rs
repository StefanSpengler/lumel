//! Tests of `shape.rs`: coverage at edges and corners, rings, shadows,
//! gradients, the tables and the fast inside path.

use super::*;

#[test]
fn a_line_covers_its_width_and_rounds_its_ends() {
    // From (2, 5.5) to (12, 5.5), 2 pixels wide: rows 4.5..6.5.
    let line = RoundBox { rect: [32, 88, 192, 88], radii: [16, 0, 0, 0] };
    assert_eq!(segment_cover(&line, 7, 5), 4096, "on it");
    assert_eq!(segment_cover(&line, 7, 8), 0, "beside it");
    assert_eq!(segment_cover(&line, 15, 5), 0, "past its end");
    assert_eq!(segment_cover(&line, 7, 4), 2048, "half a pixel at its edge");
    assert!(segment_cover(&line, 12, 5) > 0, "its round end");
    // A slanted one: the pixel on its middle is covered.
    let slant = RoundBox { rect: [0, 0, 320, 320], radii: [16, 0, 0, 0] };
    assert_eq!(segment_cover(&slant, 10, 10), 4096);
    assert_eq!(segment_cover(&slant, 10, 14), 0);
}

fn bx(rect: [f32; 4], r: f32) -> RoundBox {
    RoundBox::from_px(rect, [r; 4])
}

#[test]
fn a_square_box_covers_whole_pixels_inside_and_none_outside() {
    let b = bx([10.0, 10.0, 20.0, 20.0], 0.0);
    assert_eq!(cover(&b, 10, 10), 4096);
    assert_eq!(cover(&b, 19, 15), 4096);
    assert_eq!(cover(&b, 20, 15), 0);
    assert_eq!(cover(&b, 9, 15), 0);
    // An edge half way through a pixel covers half of it.
    let half = bx([10.5, 10.0, 20.0, 20.0], 0.0);
    assert_eq!(cover(&half, 10, 15), 2048);
}

#[test]
fn rounded_corners_cut_the_corner_pixels_smoothly() {
    let b = bx([0.0, 0.0, 40.0, 40.0], 10.0);
    assert_eq!(cover(&b, 0, 0), 0, "the very corner is outside the arc");
    assert_eq!(cover(&b, 20, 0), 4096, "the middle of an edge is whole");
    // Along the top row, coverage rises from 0 to whole through the arc.
    let along: Vec<i32> = (0..12).map(|i| cover(&b, i, 0)).collect();
    assert!(along.windows(2).all(|w| w[0] <= w[1]), "{along:?}");
    assert!(along.iter().any(|&c| c > 0 && c < 4096), "a partly covered pixel: {along:?}");
    // The four corners match by symmetry.
    for (x, y) in [(2, 3), (3, 2), (1, 5)] {
        let c = cover(&b, x, y);
        assert_eq!((cover(&b, 39 - x, y), cover(&b, x, 39 - y), cover(&b, 39 - x, 39 - y)), (c, c, c));
    }
}

#[test]
fn radii_are_cut_to_half_the_shorter_side() {
    let b = RoundBox::from_px([0.0, 0.0, 100.0, 20.0], [500.0; 4]);
    assert_eq!(b.radii, [10 * SUB; 4]);
}

#[test]
fn the_tables_rise_from_0_to_1_and_the_curve_falls() {
    let t = tables();
    assert_eq!((t.phi[0], t.phi[1024], t.phi[2048]), (2, 32768, 65534));
    assert!(t.phi.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(t.gauss[0], 26145, "1/sqrt(2 pi)");
    assert!(t.gauss.windows(2).all(|w| w[0] >= w[1]));
    // Phi(1) = 0.841345.
    assert_eq!(t.phi[1024 + 256], (0.841_344_746 * 65536.0f64).round() as u32);
}

#[test]
fn a_blurred_box_is_half_at_its_edge_and_fades_out() {
    let t = tables();
    let b = bx([100.0, 100.0, 300.0, 300.0], 0.0);
    let sigma = 8 * SUB;
    let mid = blurred(t, &b, sigma, 200, 200);
    assert!(mid > 4000, "deep inside: {mid}");
    let edge = blurred(t, &b, sigma, 300, 200);
    assert!((1900..2200).contains(&edge), "at the edge about half: {edge}");
    assert!(blurred(t, &b, sigma, 340, 200) < 10, "5 sigma out: none");
    // A blur much bigger than a small box makes it faint.
    let small = bx([100.0, 100.0, 104.0, 104.0], 0.0);
    assert!(blurred(t, &small, 40 * SUB, 102, 102) < 200);
}

#[test]
fn a_gradient_runs_from_its_first_stop_to_its_last_along_the_angle() {
    let b = bx([0.0, 0.0, 100.0, 10.0], 0.0);
    // 90 degrees: left to right, red to blue.
    let stops = vec![(0, [255, 0, 0, 255]), (65536, [0, 0, 255, 255])];
    let dir = [4096, 0];
    let left = gradient(&b, dir, &stops, 0, 5);
    let right = gradient(&b, dir, &stops, 99, 5);
    let middle = gradient(&b, dir, &stops, 50, 5);
    assert!(left[0] > 250 && left[2] < 5, "{left:?}");
    assert!(right[2] > 250 && right[0] < 5, "{right:?}");
    assert!((125..131).contains(&middle[0]) && (125..131).contains(&middle[2]), "{middle:?}");
    // A clear stop fades the alpha without darkening the color.
    let fade = vec![(0, [255, 255, 255, 255]), (65536, [0, 0, 0, 0])];
    let c = gradient(&b, dir, &fade, 50, 5);
    assert_eq!((c[0], c[1], c[2]), (255, 255, 255), "{c:?}");
    assert!((120..136).contains(&c[3]));
}

#[test]
fn the_fast_inside_path_gives_the_same_pixels_as_working_each_one_out() {
    let a = bx([3.25, 4.0, 61.5, 40.75], 9.0);
    let b = RoundBox::from_px([5.0, 6.0, 59.5, 38.75], [7.0, 3.0, 0.0, 7.0]);
    let solid = |c| Paint::Solid(c);
    let shapes = [
        Shape::new(ShapeKind::Fill, [0, 0, 64, 44], a, solid([200, 100, 50, 230])),
        Shape::new(ShapeKind::Fill, [0, 0, 64, 44], a, solid([200, 100, 50, 255])),
        Shape { b, ..Shape::new(ShapeKind::Ring, [0, 0, 64, 44], a, solid([90, 200, 10, 255])) },
        Shape { b: a, sigma: 40, ..Shape::new(ShapeKind::Shadow, [0, 0, 64, 44], b, solid([0, 0, 0, 120])) },
        Shape { clip_shape: true, ..Shape::new(ShapeKind::Restore, [0, 0, 64, 44], a, solid([0; 4])) },
        Shape::new(ShapeKind::Restore, [0, 0, 64, 44], a, solid([0; 4])),
    ];
    // A picture to mix back: every pixel different.
    let saved: Vec<u32> = (0..64 * 44).map(|i| (i * 2654435761u32) & 0xffffff).collect();
    for s in &shapes {
        let mut fast = vec![0x102030; 64 * 44];
        paint_shapes(std::slice::from_ref(s), &Atlas::default(), &mut fast, 64, Some(([0, 0, 64, 44], &saved)));
        let mut slow = vec![0x102030; 64 * 44];
        let t = tables();
        for y in 0..44 {
            for x in 0..64 {
                let i = (y * 64 + x) as usize;
                let (mut c, a) = pixel(s, t, &Atlas::default(), x, y);
                if s.kind == ShapeKind::Restore {
                    c = [16, 8, 0].map(|sh| (saved[i] >> sh & 255) as i32);
                }
                let p = slow[i];
                let ch = |k: usize, sh: u32| crate::ui::blend(c[k] as u8, (p >> sh & 255) as u8, a as u8) as u32;
                slow[i] = ch(0, 16) << 16 | ch(1, 8) << 8 | ch(2, 0);
            }
        }
        assert!(fast == slow, "{:?}", s.kind);
    }
}

#[test]
fn a_ring_on_one_side_draws_only_that_side() {
    let a = bx([0.0, 0.0, 20.0, 20.0], 0.0);
    let inner = bx([2.0, 2.0, 18.0, 18.0], 0.0);
    let ring = Shape {
        b: inner,
        widths: [2 * SUB; 4],
        sides: 1,
        ..Shape::new(ShapeKind::Ring, [0, 0, 20, 20], a, Paint::Solid([255; 4]))
    };
    let t = tables();
    let at = |x, y| pixel(&ring, t, &Atlas::default(), x, y).1;
    assert_eq!((at(10, 0), at(10, 1)), (255, 255), "the top");
    assert_eq!((at(0, 10), at(19, 10), at(10, 19), at(10, 10)), (0, 0, 0, 0), "left, right, bottom, inside");
}
