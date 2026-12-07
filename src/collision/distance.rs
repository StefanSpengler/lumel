//! The closest points between a segment and a shape, exactly (no iteration):
//! for a box, the squared distance along the segment is a sum of squares
//! that is one quadratic between the points where the segment crosses a
//! face's plane, so each piece's lowest point is worked out directly.

use super::{Obb, Shape};
use crate::math::Vec3;

/// The closest points of segment `a`-`b` and `shape`: (on the segment, on
/// the shape). The same point twice when they meet. Ties go to the point
/// nearest `a`.
pub fn closest(a: Vec3, b: Vec3, shape: &Shape) -> (Vec3, Vec3) {
    match shape {
        Shape::Box(o) | Shape::Rect(o) => segment_box(a, b, o),
        Shape::Sphere { center, radius } => {
            let on_segment = segment_point(a, b, *center);
            let away = on_segment - *center;
            let dist = away.length();
            if dist <= *radius {
                (on_segment, on_segment)
            } else {
                (on_segment, *center + away * (*radius / dist))
            }
        }
    }
}

/// The point of segment `a`-`b` nearest `p`.
pub fn segment_point(a: Vec3, b: Vec3, p: Vec3) -> Vec3 {
    let d = b - a;
    let len2 = d.dot(d);
    if len2 == 0.0 {
        return a;
    }
    a + d * ((p - a).dot(d) / len2).clamp(0.0, 1.0)
}

/// A point in the box's own frame (along its axes, from its centre).
fn local(o: &Obb, p: Vec3) -> [f32; 3] {
    let q = p - o.center;
    [q.dot(o.axes[0]), q.dot(o.axes[1]), q.dot(o.axes[2])]
}

fn segment_box(a: Vec3, b: Vec3, o: &Obb) -> (Vec3, Vec3) {
    let (la, lb) = (local(o, a), local(o, b));
    let d = [lb[0] - la[0], lb[1] - la[1], lb[2] - la[2]];
    let h = [o.half.x, o.half.y, o.half.z];
    let t = closest_t(la, d, h);
    let p = [la[0] + d[0] * t, la[1] + d[1] * t, la[2] + d[2] * t];
    let q = [p[0].clamp(-h[0], h[0]), p[1].clamp(-h[1], h[1]), p[2].clamp(-h[2], h[2])];
    let on_segment = a + (b - a) * t;
    let on_box = o.center + o.axes[0] * q[0] + o.axes[1] * q[1] + o.axes[2] * q[2];
    (on_segment, on_box)
}

/// Squared distance from `p` to the box `-h..h`.
fn outside2(p: [f32; 3], h: [f32; 3]) -> f32 {
    let mut sum = 0.0;
    for i in 0..3 {
        let excess = p[i] - p[i].clamp(-h[i], h[i]);
        sum += excess * excess;
    }
    sum
}

/// Where along the segment `la + d t` (t in 0..1) it is nearest the box `-h..h`.
fn closest_t(la: [f32; 3], d: [f32; 3], h: [f32; 3]) -> f32 {
    let at = |t: f32| outside2([la[0] + d[0] * t, la[1] + d[1] * t, la[2] + d[2] * t], h);
    // The places where the segment crosses a face's plane split it into pieces.
    let mut cuts = [0.0f32; 8];
    let mut n = 0;
    cuts[n] = 0.0;
    n += 1;
    for i in 0..3 {
        if d[i] != 0.0 {
            for bound in [-h[i], h[i]] {
                let t = (bound - la[i]) / d[i];
                if t > 0.0 && t < 1.0 {
                    cuts[n] = t;
                    n += 1;
                }
            }
        }
    }
    cuts[n] = 1.0;
    n += 1;
    let cuts = &mut cuts[..n];
    cuts.sort_by(f32::total_cmp);
    let (mut best_t, mut best) = (0.0, at(0.0));
    for w in cuts.windows(2) {
        let (t0, t1) = (w[0], w[1]);
        // On this piece each axis stays below, inside or above the box: one quadratic.
        let mid = (t0 + t1) * 0.5;
        let (mut qa, mut qb) = (0.0f32, 0.0f32);
        for i in 0..3 {
            let p = la[i] + d[i] * mid;
            let bound = if p < -h[i] {
                -h[i]
            } else if p > h[i] {
                h[i]
            } else {
                continue;
            };
            qa += d[i] * d[i];
            qb += 2.0 * d[i] * (la[i] - bound);
        }
        let lowest = if qa > 0.0 { (-qb / (2.0 * qa)).clamp(t0, t1) } else { t0 };
        for t in [lowest, t1] {
            let v = at(t);
            if v < best {
                (best_t, best) = (t, v);
            }
        }
    }
    best_t
}
