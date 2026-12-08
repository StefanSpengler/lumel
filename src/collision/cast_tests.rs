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
