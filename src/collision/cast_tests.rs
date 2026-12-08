//! Moving balls and boxes (`cast.rs`) at their awkward cases: flat shapes
//! (a face of no area), degenerate triangles, and where a box touches a ball.

use super::cast::*;
use super::{Obb, Shape};
use crate::math::Vec3;

const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const LINED: [Vec3; 3] = [X, Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn flat(center: Vec3, half: Vec3) -> Obb {
    Obb { center, axes: LINED, half }
}

#[test]
fn a_ball_passing_a_flat_shape_in_its_plane_but_beside_it_misses() {
    // A flat floor 10 x 10: a ball rolling along its plane 50 m away never meets it.
    let floor = Shape::Rect(flat(Vec3::ZERO, v(5.0, 0.0, 5.0)));
    assert_eq!(ball_shape(v(-20.0, 0.0, 50.0), 0.5, X, 100.0, &floor), None);
    // The same ball across the floor's middle does meet its edge.
    let hit = ball_shape(v(-20.0, 0.0, 0.0), 0.5, X, 100.0, &floor).unwrap();
    assert_eq!((hit.t, hit.normal), (14.5, -X));
    // A wall 6 x 2 with no thickness: a ball in its plane 9 m above it misses.
    let wall = Shape::Box(flat(Vec3::ZERO, v(3.0, 1.0, 0.0)));
    assert_eq!(ball_shape(v(-20.0, 10.0, 0.0), 0.5, X, 100.0, &wall), None);
    // A flat box cast past a ball 50 m to the side, in its own plane.
    let ball = Shape::Sphere { center: v(0.0, 50.0, 0.0), radius: 1.0 };
    assert_eq!(box_shape(v(-20.0, 0.0, 0.0), v(1.0, 1.0, 0.0), X, 100.0, &ball), None);
}

fn finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// A touch with no NaN or infinity in it (and a unit normal).
fn sound(t: Option<super::ray::Touch>, what: &str) {
    if let Some(t) = t {
        assert!(t.t.is_finite() && t.t >= 0.0 && finite(t.normal), "{what}: {t:?}");
        assert!((t.normal.length() - 1.0).abs() < 1e-3, "{what}: {t:?}");
    }
}

#[test]
fn degenerate_triangles_and_zero_sized_shapes_never_give_nan() {
    let (a, b) = (v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0));
    let tris = [[a, a, b], [a, b, b], [b, a, a], [a, a, a], [a, b, v(1.0, 0.0, 0.0)], [a, v(1.0, 0.0, 0.0), b]];
    let shapes = [
        Shape::Box(flat(Vec3::ZERO, Vec3::ZERO)),
        Shape::Rect(flat(Vec3::ZERO, v(1.0, 0.0, 1.0))),
        Shape::Box(flat(Vec3::ZERO, v(1.0, 0.0, 0.0))),
        Shape::Sphere { center: Vec3::ZERO, radius: 0.0 },
    ];
    let points = [v(1.0, 0.0, 0.0), v(3.0, 1.0, 0.0), v(-1.0, -1.0, 2.0), v(1.0, 5.0, 0.0), v(0.5, 0.0, 0.0)];
    let dirs = [X, v(-1.0, 0.0, 0.0), v(0.0, -1.0, 0.0), v(1.0, -1.0, 0.5).normalize()];
    for tri in tris {
        for p in points {
            let near = closest_on_triangle(p, tri);
            // The nearest point of a line or a point is on its segments.
            let on = |s: Vec3, e: Vec3| {
                let d = e - s;
                let k = if d.dot(d) > 0.0 { ((p - s).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
                (s + d * k - p).length()
            };
            let best = on(tri[0], tri[1]).min(on(tri[1], tri[2])).min(on(tri[2], tri[0]));
            assert!(finite(near) && ((near - p).length() - best).abs() < 1e-5, "{tri:?} {p:?}: {near:?}");
            for d in dirs {
                let from = p - d * 4.0;
                sound(super::ray::ray_triangle(from, d, 10.0, tri), "ray");
                for r in [0.0, 0.5] {
                    sound(ball_triangle(from, r, d, 10.0, tri), "ball");
                    sound(box_triangle(from, Vec3::splat(r), d, 10.0, tri), "box");
                }
            }
        }
    }
    for shape in &shapes {
        for p in points {
            assert!(finite(closest_on_shape(p, shape)), "{shape:?} {p:?}");
            for d in dirs {
                let from = p - d * 4.0;
                sound(super::ray::ray_shape(from, d, 10.0, shape), "ray");
                for r in [0.0, 0.5] {
                    sound(ball_shape(from, r, d, 10.0, shape), "ball");
                    sound(box_shape(from, Vec3::splat(r), d, 10.0, shape), "box");
                    sound(box_shape(from, Vec3::splat(r), Vec3::ZERO, 0.0, shape), "still box");
                }
            }
        }
    }
}

#[test]
fn a_nearly_flat_shape_still_answers_like_a_thin_one() {
    // A plate 1 micrometre thick: hit from above on its face, missed beside it.
    let plate = Shape::Box(flat(Vec3::ZERO, v(5.0, 1e-6, 5.0)));
    let down = v(0.0, -1.0, 0.0);
    let hit = ball_shape(v(1.0, 10.0, 1.0), 0.5, down, 100.0, &plate).unwrap();
    assert!((hit.t - 9.5).abs() < 1e-4 && hit.normal == -down, "{hit:?}");
    assert_eq!(ball_shape(v(-20.0, 0.0, 50.0), 0.5, X, 100.0, &plate), None);
    let edge = ball_shape(v(-20.0, 0.0, 0.0), 0.5, X, 100.0, &plate).unwrap();
    assert!((edge.t - 14.5).abs() < 1e-4, "{edge:?}");
}
