//! Moving balls and boxes against shapes and triangles, and the nearest
//! point of a triangle: the rest of the world's questions (`ray.rs` has
//! the rays). Same [`Touch`] answers, the same "inside at 0" rule.
//!
//! A ball of radius r moving along a ray first touches a shape where the
//! ray first enters the shape grown by r. For a box or a triangle that
//! grown shape is its faces pushed out by r, a cylinder round each edge and
//! a ball round each corner, so the cast is the earliest of those plain
//! tests (faces, then edges, then corners, the first of equal ones winning).
//! A ball against a ball is a ray against one ball of both radii.
//!
//! A box (lined up with the world axes; turned casts are not offered)
//! moving against a box or a triangle is the separating-axis test over
//! time: along each axis that can part two convex shapes (each one's face
//! normals and the cross products of their edges) the two shadows overlap
//! during one span of time, and the shapes touch from the latest start to
//! the earliest end of those spans. A box against a ball is the ball moving
//! the other way against the box. With no motion the same test answers
//! whether a box overlaps a shape.

use super::ray::{ray_sphere, Touch};
use super::{distance, Obb, Shape};
use crate::math::Vec3;

const AXES: [Vec3; 3] = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];

/// The 8 corners of a turned box (`Aabb::corners` order: bit 0 x, bit 1 y, bit 2 z).
pub fn corners(o: &Obb) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let s = |bit: usize| if i & (1 << bit) != 0 { 1.0 } else { -1.0 };
        o.center + o.axes[0] * (o.half.x * s(0)) + o.axes[1] * (o.half.y * s(1)) + o.axes[2] * (o.half.z * s(2))
    })
}

/// The point of segment `a`-`b` nearest `p` (`a` when it is a point).
fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let e = b - a;
    let ee = e.dot(e);
    if ee == 0.0 {
        return a;
    }
    a + e * ((p - a).dot(e) / ee).clamp(0.0, 1.0)
}

/// The point of triangle `a b c` nearest `p` (Ericson, Real-Time Collision
/// Detection 5.1.5). A triangle with no area (two corners the same, or all
/// on a line, as some .obj files have) is its edges: the nearest of those,
/// the first of equal ones (Ericson's formula would divide 0 by 0).
pub fn closest_on_triangle(p: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    if !has_area(&[a, b, c]) {
        let mut best = closest_on_segment(p, a, b);
        for q in [closest_on_segment(p, b, c), closest_on_segment(p, c, a)] {
            if (q - p).dot(q - p) < (best - p).dot(best - p) {
                best = q;
            }
        }
        return best;
    }
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// The point of `shape` nearest `p` (`p` itself when inside).
pub fn closest_on_shape(p: Vec3, shape: &Shape) -> Vec3 {
    distance::closest(p, p, shape).1
}

/// The earliest of `best` and `t` (the first of equal ones stays).
fn keep(best: &mut Option<Touch>, t: f32, normal: Vec3) {
    if best.map_or(true, |b| t < b.t) {
        *best = Some(Touch { t, normal, inside: false });
    }
}

/// When the ray `from + dir t` enters the cylinder of radius `r` round segment `a`-`b`, if it does between its ends.
fn ray_cylinder(from: Vec3, dir: Vec3, a: Vec3, b: Vec3, r: f32) -> Option<(f32, Vec3)> {
    let e = b - a;
    let ee = e.dot(e);
    if ee == 0.0 {
        return None; // a point: its ball answers
    }
    let m = from - a;
    let (md, nd) = (m.dot(e), dir.dot(e));
    let dp = dir - e * (nd / ee);
    let mp = m - e * (md / ee);
    let qa = dp.dot(dp);
    let qb = mp.dot(dp);
    let qc = mp.dot(mp) - r * r;
    if qa < 1e-12 || qc <= 0.0 || qb >= 0.0 {
        return None; // along it, already within its radius, or moving away
    }
    let disc = qb * qb - qa * qc;
    if disc < 0.0 {
        return None;
    }
    let t = qc / (-qb + disc.sqrt());
    let s = (md + t * nd) / ee;
    if !(0.0..=1.0).contains(&s) {
        return None;
    }
    // A cylinder of radius 0 (a ray along a line) is met head on.
    let n = (from + dir * t - (a + e * s)).normalize();
    Some((t, if n == Vec3::ZERO { -dir } else { n }))
}

/// Whether `q` (on the plane of the convex `polygon`, normal `n`) is inside it, edges included.
fn in_polygon(q: Vec3, polygon: &[Vec3], n: Vec3) -> bool {
    let (mut pos, mut neg) = (false, false);
    for i in 0..polygon.len() {
        let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
        let side = (b - a).cross(q - a).dot(n);
        let slack = 1e-6 * (b - a).length() * (1.0 + (q - a).length());
        pos |= side > slack;
        neg |= side < -slack;
    }
    !(pos && neg)
}

/// Whether a convex polygon has an area: not a line or a point. A face
/// thinner than a millionth of its length counts as none; its edges'
/// cylinders then cover it to within (thickness)² / 8r.
fn has_area(polygon: &[Vec3]) -> bool {
    let (a, b, c) = (polygon[0], polygon[1], polygon[2]);
    let longest = (b - a).length().max((c - b).length()).max((c - a).length());
    (b - a).cross(c - a).length() > 1e-6 * longest * longest
}

/// A ball of radius `r` cast from outside a convex shape given by its faces
/// (outward normal and polygon), edges and corners.
fn rounded(
    from: Vec3,
    dir: Vec3,
    max: f32,
    r: f32,
    faces: &[(Vec3, &[Vec3])],
    edges: &[(Vec3, Vec3)],
    corners: &[Vec3],
) -> Option<Touch> {
    let mut best: Option<Touch> = None;
    for &(n, polygon) in faces {
        let towards = dir.dot(n);
        if towards >= 0.0 || !has_area(polygon) {
            continue; // facing away, or a face of no area (a flat box's side): its edges answer
        }
        let t = (r - (from - polygon[0]).dot(n)) / towards;
        if t >= 0.0 && in_polygon(from + dir * t - n * r, polygon, n) {
            keep(&mut best, t, n);
        }
    }
    for &(a, b) in edges {
        if let Some((t, n)) = ray_cylinder(from, dir, a, b, r) {
            keep(&mut best, t, n);
        }
    }
    for &c in corners {
        if let Some(hit) = ray_sphere(from, dir, f32::INFINITY, c, r).filter(|h| !h.inside) {
            keep(&mut best, hit.t, hit.normal);
        }
    }
    best.filter(|b| b.t <= max)
}

/// A ball of radius `r` from `from` along unit `dir`, at most `max` metres, against a turned box.
pub fn ball_obb(from: Vec3, r: f32, dir: Vec3, max: f32, o: &Obb) -> Option<Touch> {
    let near = closest_on_shape(from, &Shape::Box(*o));
    if (near - from).dot(near - from) <= r * r {
        return Some(Touch::inside(dir));
    }
    let c = corners(o);
    let quad = |i: usize, j: usize, k: usize, l: usize| [c[i], c[j], c[k], c[l]];
    let sides = [
        (-o.axes[0], quad(0, 2, 6, 4)),
        (o.axes[0], quad(1, 3, 7, 5)),
        (-o.axes[1], quad(0, 1, 5, 4)),
        (o.axes[1], quad(2, 3, 7, 6)),
        (-o.axes[2], quad(0, 1, 3, 2)),
        (o.axes[2], quad(4, 5, 7, 6)),
    ];
    let faces: Vec<(Vec3, &[Vec3])> = sides.iter().map(|(n, q)| (*n, &q[..])).collect();
    let edges: Vec<(Vec3, Vec3)> = crate::math::Aabb::EDGES.iter().map(|&(i, j)| (c[i], c[j])).collect();
    rounded(from, dir, max, r, &faces, &edges, &c)
}

/// A ball against a triangle (either side).
pub fn ball_triangle(from: Vec3, r: f32, dir: Vec3, max: f32, tri: [Vec3; 3]) -> Option<Touch> {
    let near = closest_on_triangle(from, tri);
    if (near - from).dot(near - from) <= r * r {
        return Some(Touch::inside(dir));
    }
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize();
    let faces: [(Vec3, &[Vec3]); 2] = [(n, &tri), (-n, &tri)];
    let edges = [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])];
    rounded(from, dir, max, r, if n == Vec3::ZERO { &[] } else { &faces }, &edges, &tri)
}

/// A ball against any shape.
pub fn ball_shape(from: Vec3, r: f32, dir: Vec3, max: f32, shape: &Shape) -> Option<Touch> {
    match shape {
        Shape::Box(o) | Shape::Rect(o) => ball_obb(from, r, dir, max, o),
        Shape::Sphere { center, radius } => ray_sphere(from, dir, max, *center, radius + r),
    }
}

/// The separating-axis test over time: a world-lined box (`center`, `half`)
/// moving along `dir` (unit, or zero to test overlap) against the convex
/// shape with these corners, face normals and edge directions.
fn sat(
    center: Vec3,
    half: Vec3,
    dir: Vec3,
    max: f32,
    points: &[Vec3],
    normals: &[Vec3],
    edges: &[Vec3],
) -> Option<Touch> {
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut normal = -dir;
    let crosses = AXES.iter().flat_map(|a| edges.iter().map(move |e| a.cross(*e)));
    for axis in AXES.iter().copied().chain(normals.iter().copied()).chain(crosses) {
        if axis.dot(axis) < 1e-12 {
            continue; // parallel edges: another axis covers them
        }
        let l = axis.normalize();
        let reach = half.x * l.x.abs() + half.y * l.y.abs() + half.z * l.z.abs();
        let c = center.dot(l);
        let (lo, hi) = (c - reach, c + reach);
        let (mut plo, mut phi) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in points {
            let v = p.dot(l);
            (plo, phi) = (plo.min(v), phi.max(v));
        }
        let s = dir.dot(l);
        if s.abs() < 1e-12 {
            if hi < plo || phi < lo {
                return None;
            }
            continue;
        }
        let (t0, t1, n) =
            if s > 0.0 { ((plo - hi) / s, (phi - lo) / s, -l) } else { ((phi - lo) / s, (plo - hi) / s, l) };
        if t0 > enter {
            (enter, normal) = (t0, n);
        }
        exit = exit.min(t1);
        if enter > exit {
            return None;
        }
    }
    if exit < 0.0 {
        return None;
    }
    if enter <= 0.0 {
        return Some(Touch::inside(dir));
    }
    (enter <= max).then_some(Touch { t: enter, normal, inside: false })
}

/// A world-lined box (`center`, `half`) moving along unit `dir` against a
/// shape; with `dir` zero, whether they overlap (a hit at 0, `inside`).
pub fn box_shape(center: Vec3, half: Vec3, dir: Vec3, max: f32, shape: &Shape) -> Option<Touch> {
    match shape {
        Shape::Box(o) | Shape::Rect(o) => sat(center, half, dir, max, &corners(o), &o.axes, &o.axes),
        Shape::Sphere { center: c, radius } => {
            let me = Obb { center, axes: AXES, half };
            let hit = ball_obb(*c, *radius, -dir, max, &me)?;
            Some(if hit.inside { Touch::inside(dir) } else { Touch { normal: -hit.normal, ..hit } })
        }
    }
}

/// A world-lined box against a triangle, as [`box_shape`].
pub fn box_triangle(center: Vec3, half: Vec3, dir: Vec3, max: f32, tri: [Vec3; 3]) -> Option<Touch> {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
    sat(center, half, dir, max, &tri, &[n], &[tri[1] - tri[0], tri[2] - tri[1], tri[0] - tri[2]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(center: Vec3, half: f32) -> Obb {
        Obb { center, axes: AXES, half: Vec3::splat(half) }
    }

    #[test]
    fn a_ball_touches_a_face_an_edge_and_a_corner() {
        let b = cube(Vec3::ZERO, 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let face = ball_obb(Vec3::new(-5.0, 0.0, 0.0), 0.5, x, 10.0, &b).unwrap();
        assert_eq!((face.t, face.normal), (3.5, -x));
        // Coming down 0.3 m past the edge at y = 1, z = 1: touches the edge's cylinder at y = 1.4.
        let down = Vec3::new(0.0, -1.0, 0.0);
        let edge = ball_obb(Vec3::new(0.0, 5.0, 1.3), 0.5, down, 10.0, &b).unwrap();
        assert!((edge.t - 3.6).abs() < 1e-5, "{edge:?}");
        assert!((edge.normal - Vec3::new(0.0, 0.8, 0.6)).length() < 1e-5, "{edge:?}");
        assert!(ball_obb(Vec3::new(0.0, 5.0, 1.6), 0.5, down, 10.0, &b).is_none());
        // Along x past the corner at x = -1: its ball, not the edge, is touched first.
        let corner = ball_obb(Vec3::new(-5.0, 1.3, 1.3), 0.5, x, 10.0, &b).unwrap();
        assert!((corner.t - (4.0 - (0.25f32 - 0.18).sqrt())).abs() < 1e-4, "{corner:?}");
        let d = Vec3::new(1.0, 1.0, 1.0).normalize();
        let corner = ball_obb(Vec3::splat(-4.0), 0.5, d, 10.0, &b).unwrap();
        assert!((corner.t - (3.0 * 3f32.sqrt() - 0.5)).abs() < 1e-4, "{corner:?}");
        assert!(ball_obb(Vec3::new(-0.5, 0.0, 0.0), 0.6, x, 10.0, &b).unwrap().inside);
    }

    #[test]
    fn a_ball_touches_a_triangle_from_either_side() {
        let tri = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::UP];
        let z = Vec3::new(0.0, 0.0, 1.0);
        let hit = ball_triangle(Vec3::new(0.2, 0.2, -3.0), 0.5, z, 10.0, tri).unwrap();
        assert_eq!((hit.t, hit.normal), (2.5, -z));
        let back = ball_triangle(Vec3::new(0.2, 0.2, 3.0), 0.5, -z, 10.0, tri).unwrap();
        assert_eq!((back.t, back.normal), (2.5, z));
        let vertex = ball_triangle(Vec3::new(-0.3, -0.3, -3.0), 0.5, z, 10.0, tri).unwrap();
        assert!(vertex.t > 2.5 && vertex.t < 3.0, "{vertex:?}");
    }

    #[test]
    fn a_box_sweeps_against_boxes_triangles_and_balls() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let hit = box_shape(Vec3::new(-5.0, 0.0, 0.0), Vec3::splat(0.5), x, 10.0, &Shape::Box(cube(Vec3::ZERO, 1.0)));
        assert_eq!(hit.map(|h| (h.t, h.normal)), Some((3.5, -x)));
        // A box turned 45 degrees: its edge reaches sqrt(2) out.
        let (c, s) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let turned = Obb {
            center: Vec3::ZERO,
            axes: [Vec3::new(c, 0.0, -s), Vec3::UP, Vec3::new(s, 0.0, c)],
            half: Vec3::splat(1.0),
        };
        let hit = box_shape(Vec3::new(-5.0, 0.0, 0.0), Vec3::splat(0.5), x, 10.0, &Shape::Box(turned)).unwrap();
        assert!((hit.t - (4.5 - 2f32.sqrt())).abs() < 1e-5, "{hit:?}");
        let ball = Shape::Sphere { center: Vec3::ZERO, radius: 1.0 };
        let hit = box_shape(Vec3::new(-5.0, 0.0, 0.0), Vec3::splat(0.5), x, 10.0, &ball).unwrap();
        assert_eq!((hit.t, hit.normal), (3.5, -x));
        let tri = [Vec3::new(0.0, -1.0, -1.0), Vec3::new(0.0, 1.0, -1.0), Vec3::new(0.0, 0.0, 1.0)];
        let hit = box_triangle(Vec3::new(-5.0, 0.0, 0.0), Vec3::splat(0.5), x, 10.0, tri).unwrap();
        assert_eq!((hit.t, hit.normal), (4.5, -x));
        // Still: overlap or not.
        assert!(box_triangle(Vec3::new(0.4, 0.0, 0.0), Vec3::splat(0.5), Vec3::ZERO, 0.0, tri).unwrap().inside);
        assert!(box_triangle(Vec3::new(0.6, 0.0, 0.0), Vec3::splat(0.5), Vec3::ZERO, 0.0, tri).is_none());
    }

    #[test]
    fn the_nearest_point_of_a_triangle() {
        let tri = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::UP];
        assert!((closest_on_triangle(Vec3::new(0.2, 0.2, 5.0), tri) - Vec3::new(0.2, 0.2, 0.0)).length() < 1e-6);
        assert_eq!(closest_on_triangle(Vec3::new(-1.0, -1.0, 0.0), tri), Vec3::ZERO);
        assert_eq!(closest_on_triangle(Vec3::new(1.0, 1.0, 0.0), tri), Vec3::new(0.5, 0.5, 0.0));
    }
}
