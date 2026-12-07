//! Contacts between two shapes: a [`Manifold`] of up to four points, each
//! with its separation (negative inside) and an id that names the features
//! that made it, so the next step finds the same point again (warm
//! starting). Points are found up to a margin apart (speculative contacts:
//! the solver lets them close but never pass). Balls against balls and
//! boxes are exact closest points; boxes against boxes are in `boxes.rs`.

use crate::collision::{Obb, Shape};
use crate::math::Vec3;

/// One contact point: in the middle between the two surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub pos: Vec3,
    /// Along the normal, from the first shape's surface to the second's.
    pub separation: f32,
    pub id: u32,
}

/// Where two shapes touch: a normal from the first to the second and up to
/// four points. `key` names the pair of features (faces, edges) the points
/// came from; points are matched across steps only under the same key.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Manifold {
    pub normal: Vec3,
    pub points: [Point; 4],
    pub count: usize,
    pub key: u32,
}

impl Manifold {
    pub fn points(&self) -> &[Point] {
        &self.points[..self.count]
    }

    /// The same contact seen from the other shape.
    pub fn flipped(mut self) -> Manifold {
        self.normal = -self.normal;
        self.key ^= 1 << 31;
        self
    }

    fn one(normal: Vec3, pos: Vec3, separation: f32, key: u32) -> Manifold {
        let mut m = Manifold { normal, key, count: 1, ..Manifold::default() };
        m.points[0] = Point { pos, separation, id: 0 };
        m
    }
}

/// The contact of `a` and `b` (normal from `a` to `b`) with points no more
/// than `margin` apart; empty (`count` 0) if they are further apart.
pub fn collide(a: &Shape, b: &Shape, margin: f32) -> Manifold {
    match (a, b) {
        (Shape::Sphere { center: ca, radius: ra }, Shape::Sphere { center: cb, radius: rb }) => {
            spheres(*ca, *ra, *cb, *rb, margin)
        }
        (Shape::Sphere { center, radius }, Shape::Box(o) | Shape::Rect(o)) => sphere_box(*center, *radius, o, margin),
        (Shape::Box(o) | Shape::Rect(o), Shape::Sphere { center, radius }) => {
            sphere_box(*center, *radius, o, margin).flipped()
        }
        (Shape::Box(oa) | Shape::Rect(oa), Shape::Box(ob) | Shape::Rect(ob)) => super::boxes::boxes(oa, ob, margin),
    }
}

fn spheres(ca: Vec3, ra: f32, cb: Vec3, rb: f32, margin: f32) -> Manifold {
    let d = cb - ca;
    let dist = d.length();
    let separation = dist - ra - rb;
    if separation > margin {
        return Manifold::default();
    }
    let normal = if dist > 1e-6 { d * (1.0 / dist) } else { Vec3::UP };
    let (on_a, on_b) = (ca + normal * ra, cb - normal * rb);
    Manifold::one(normal, (on_a + on_b) * 0.5, separation, 0)
}

/// A ball against a box, the normal from the ball to the box.
fn sphere_box(c: Vec3, r: f32, o: &Obb, margin: f32) -> Manifold {
    let d = c - o.center;
    let local = [d.dot(o.axes[0]), d.dot(o.axes[1]), d.dot(o.axes[2])];
    let half = [o.half.x, o.half.y, o.half.z];
    let inside = (0..3).all(|k| local[k].abs() <= half[k]);
    let (normal, on_box, separation) = if inside {
        // The centre is inside: out through the nearest face.
        let k =
            (0..3).fold(0, |best, k| if half[k] - local[k].abs() < half[best] - local[best].abs() { k } else { best });
        let side = if local[k] >= 0.0 { 1.0 } else { -1.0 };
        let out = o.axes[k] * side;
        let depth = half[k] - local[k].abs();
        // From the ball into the box: the box's face normal reversed.
        (-out, c + out * depth, -depth - r)
    } else {
        let clamped: [f32; 3] = std::array::from_fn(|k| local[k].clamp(-half[k], half[k]));
        let q = o.center + o.axes[0] * clamped[0] + o.axes[1] * clamped[1] + o.axes[2] * clamped[2];
        let between = q - c;
        let dist = between.length();
        if dist - r > margin {
            return Manifold::default();
        }
        let n = if dist > 1e-6 { between * (1.0 / dist) } else { -o.axes[1] };
        (n, q, dist - r)
    };
    if separation > margin {
        return Manifold::default();
    }
    let on_ball = c + normal * r;
    Manifold::one(normal, (on_ball + on_box) * 0.5, separation, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(center: Vec3, half: f32) -> Shape {
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
        Shape::Box(Obb { center, axes, half: Vec3::splat(half) })
    }

    #[test]
    fn balls_touch_along_the_line_between_their_centres() {
        let a = Shape::Sphere { center: Vec3::ZERO, radius: 1.0 };
        let b = Shape::Sphere { center: Vec3::new(1.9, 0.0, 0.0), radius: 1.0 };
        let m = collide(&a, &b, 0.0);
        assert_eq!(m.count, 1);
        assert!((m.points[0].separation + 0.1).abs() < 1e-6 && m.normal == Vec3::new(1.0, 0.0, 0.0));
        assert!((m.points[0].pos.x - 0.95).abs() < 1e-6, "midway: {:?}", m.points[0]);
        let far = Shape::Sphere { center: Vec3::new(2.5, 0.0, 0.0), radius: 1.0 };
        assert_eq!(collide(&a, &far, 0.4).count, 0);
        assert_eq!(collide(&a, &far, 0.6).count, 1, "within the margin: a speculative point");
    }

    #[test]
    fn a_ball_on_a_box_and_a_ball_sunk_into_one() {
        let floor = cube(Vec3::new(0.0, -1.0, 0.0), 1.0);
        let ball = Shape::Sphere { center: Vec3::new(0.3, 0.45, 0.0), radius: 0.5 };
        let m = collide(&ball, &floor, 0.0);
        assert!((m.normal - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-6, "{m:?}");
        assert!((m.points[0].separation + 0.05).abs() < 1e-6);
        let m = collide(&floor, &ball, 0.0);
        assert_eq!(m.normal, Vec3::UP, "seen from the box: up");
        let sunk = Shape::Sphere { center: Vec3::new(0.0, -0.2, 0.0), radius: 0.5 };
        let m = collide(&floor, &sunk, 0.0);
        assert!(m.normal == Vec3::UP && (m.points[0].separation + 0.7).abs() < 1e-6, "{m:?}");
    }
}
