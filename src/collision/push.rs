//! Getting a capsule out of what it overlaps (a platform rose into it, a
//! scene reloaded around it): the shortest move out of the deepest overlap,
//! then again, at most [`TRIES`] pushes. If it still overlaps something
//! after that, it is squeezed: there is no way out.

use super::{distance, separation, Capsule, Obb, Shape, CONTACT_EPS};
use crate::math::Vec3;

/// Pushes before giving up.
pub const TRIES: usize = 4;

/// The capsule is stuck between shapes: every way out of one leads into another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Squeezed;

/// The move that takes `capsule` out of every shape it overlaps, leaving
/// [`CONTACT_EPS`] of room (zero if it overlaps none), or [`Squeezed`].
pub fn push_out(capsule: &Capsule, shapes: &[Shape]) -> Result<Vec3, Squeezed> {
    let mut moved = Vec3::ZERO;
    for push in 0..=TRIES {
        let here = capsule.moved(moved);
        // The deepest overlap; equal depths go to the lowest index.
        let mut deepest: Option<(f32, &Shape)> = None;
        for shape in shapes {
            let gap = separation(&here, shape).gap;
            if gap < 0.0 && !matches!(deepest, Some((kept, _)) if gap >= kept) {
                deepest = Some((gap, shape));
            }
        }
        match deepest {
            None => return Ok(moved),
            Some(_) if push == TRIES => break,
            Some((_, shape)) => moved += way_out(&here, shape),
        }
    }
    Err(Squeezed)
}

/// The shortest move that takes `capsule` [`CONTACT_EPS`] clear of `shape`.
pub fn way_out(capsule: &Capsule, shape: &Shape) -> Vec3 {
    let s = separation(capsule, shape);
    if s.normal != Vec3::ZERO {
        // The segment is outside: straight away from the closest point. Moving
        // along the line between the closest points opens the gap by exactly as much.
        return s.normal * (CONTACT_EPS - s.gap);
    }
    // The segment itself is inside the shape.
    match shape {
        Shape::Box(o) | Shape::Rect(o) => out_of_box(capsule, o),
        Shape::Sphere { center, radius } => {
            // Out along the line from the centre to the segment, or sideways if the centre is on it.
            let on = distance::segment_point(capsule.a, capsule.b, *center);
            let mut dir = (on - *center).normalize();
            if dir == Vec3::ZERO {
                let along = (capsule.b - capsule.a).normalize();
                dir = if along == Vec3::ZERO { Vec3::UP } else { along.cross(Vec3::new(1.0, 0.0, 0.0)).normalize() };
                if dir == Vec3::ZERO {
                    dir = along.cross(Vec3::new(0.0, 0.0, 1.0)).normalize();
                }
            }
            let depth = *radius + capsule.radius - (on - *center).length();
            dir * (depth + CONTACT_EPS)
        }
    }
}

/// The shortest way out of a box for a segment inside it: tries the box's
/// faces and the directions across both the segment and a box edge, and
/// takes the shortest (the first of equals).
fn out_of_box(capsule: &Capsule, o: &Obb) -> Vec3 {
    let along = capsule.b - capsule.a;
    let mut axes: Vec<Vec3> = o.axes.to_vec();
    for axis in o.axes {
        let across = along.cross(axis).normalize();
        if across != Vec3::ZERO {
            axes.push(across);
        }
    }
    let mut best: Option<(f32, Vec3)> = None;
    for n in axes {
        let reach =
            o.half.x * o.axes[0].dot(n).abs() + o.half.y * o.axes[1].dot(n).abs() + o.half.z * o.axes[2].dot(n).abs();
        let c = o.center.dot(n);
        let (pa, pb) = (capsule.a.dot(n), capsule.b.dot(n));
        let (lo, hi) = (pa.min(pb) - capsule.radius, pa.max(pb) + capsule.radius);
        for (amount, dir) in [((c + reach) - lo, n), (hi - (c - reach), -n)] {
            let amount = amount + CONTACT_EPS;
            if !matches!(best, Some((kept, _)) if amount >= kept) {
                best = Some((amount, dir * amount));
            }
        }
    }
    best.map_or(Vec3::UP * CONTACT_EPS, |(_, out)| out)
}
