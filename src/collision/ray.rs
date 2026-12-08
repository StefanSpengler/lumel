//! Rays against shapes and triangles, for the world's questions
//! (`game::queries`). Every test takes a unit direction and a longest
//! distance and gives a [`Touch`]: how far along the ray, the surface's
//! normal there (facing the ray) and whether the ray started inside.
//!
//! Robust where rays usually slip through: the box test is the slab test in
//! the box's own frame with a ray parallel to a side handled before any
//! division (so no 0 x infinity, no NaN), sides taken in a fixed order (the
//! first of equal entries wins, so a corner gives the same face every run)
//! and the exit distance padded by 2 x gamma(3) (pbrt's bound on its
//! rounding), so a ray along an edge or through a corner never misses. The
//! ball test uses the stable forms (the near root as `c / q`, the
//! discriminant from the closest approach), so far or tiny balls don't lose
//! their digits. The triangle test is the watertight one (Woop, Benthin and
//! Wald 2013): a ray through a shared edge or vertex hits at least one of
//! the triangles, both sides count, and the three edge values are worked
//! out again in f64 when one is exactly 0.
//!
//! Starting inside (or on the surface) of a box or ball is a hit at
//! distance 0 with the normal against the ray (`inside`), never a silent miss.

use super::{Obb, Shape};
use crate::math::Vec3;

/// Where a ray (or a moving ball or box, `cast.rs`) first touches something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Metres along the direction (0 when it started inside).
    pub t: f32,
    /// The surface's normal there, facing the ray; `-dir` when inside.
    pub normal: Vec3,
    /// It started inside or touching.
    pub inside: bool,
}

impl Touch {
    pub fn inside(dir: Vec3) -> Touch {
        Touch { t: 0.0, normal: -dir, inside: true }
    }
}

/// pbrt's gamma(n): the most n roundings of f32 can be off, relatively.
fn gamma(n: f32) -> f32 {
    let e = f32::EPSILON * 0.5;
    n * e / (1.0 - n * e)
}

/// Below this a direction's part along an axis counts as parallel to it
/// (moving 1e-20 m per metre: nothing at any distance the world has).
const PARALLEL: f32 = 1e-20;

/// The ray `from + dir t` (unit `dir`, t from 0 to `max`) against `shape`.
pub fn ray_shape(from: Vec3, dir: Vec3, max: f32, shape: &Shape) -> Option<Touch> {
    match shape {
        Shape::Box(o) | Shape::Rect(o) => ray_obb(from, dir, max, o),
        Shape::Sphere { center, radius } => ray_sphere(from, dir, max, *center, *radius),
    }
}

/// The ray against a turned box (a half size of 0 makes it a flat rectangle).
pub fn ray_obb(from: Vec3, dir: Vec3, max: f32, o: &Obb) -> Option<Touch> {
    let rel = from - o.center;
    let half = [o.half.x, o.half.y, o.half.z];
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut face = (0, 1.0);
    for (i, &h) in half.iter().enumerate() {
        let (p, d) = (rel.dot(o.axes[i]), dir.dot(o.axes[i]));
        if d.abs() < PARALLEL {
            if p < -h || p > h {
                return None;
            }
            continue;
        }
        let (a, b) = ((-h - p) / d, (h - p) / d);
        let (near, far) = if a <= b { (a, b) } else { (b, a) };
        if near > enter {
            enter = near;
            face = (i, if d > 0.0 { -1.0 } else { 1.0 });
        }
        exit = exit.min(far * (1.0 + 2.0 * gamma(3.0)));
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
    (enter <= max).then(|| Touch { t: enter, normal: o.axes[face.0] * face.1, inside: false })
}

/// The ray against a ball.
pub fn ray_sphere(from: Vec3, dir: Vec3, max: f32, center: Vec3, radius: f32) -> Option<Touch> {
    let f = from - center;
    let c = f.dot(f) - radius * radius;
    if c <= 0.0 {
        return Some(Touch::inside(dir));
    }
    let b = -f.dot(dir);
    if b <= 0.0 {
        return None; // outside and moving away
    }
    let l = f + dir * b; // the closest approach, from the centre
    let disc = radius * radius - l.dot(l);
    if disc < 0.0 {
        return None;
    }
    let t = c / (b + disc.sqrt());
    if t > max {
        return None;
    }
    let normal = (f + dir * t).normalize();
    Some(Touch { t, normal: if normal == Vec3::ZERO { -dir } else { normal }, inside: false })
}

fn at(v: Vec3, i: usize) -> f32 {
    [v.x, v.y, v.z][i]
}

/// The ray against triangle `a b c` (either side): the watertight test.
/// A ray starting on it hits at 0; `inside` is never set (a triangle has no inside).
pub fn ray_triangle(from: Vec3, dir: Vec3, max: f32, [a, b, c]: [Vec3; 3]) -> Option<Touch> {
    let abs = [dir.x.abs(), dir.y.abs(), dir.z.abs()];
    let kz = if abs[0] >= abs[1] && abs[0] >= abs[2] {
        0
    } else if abs[1] >= abs[2] {
        1
    } else {
        2
    };
    let (mut kx, mut ky) = ((kz + 1) % 3, (kz + 2) % 3);
    if at(dir, kz) < 0.0 {
        std::mem::swap(&mut kx, &mut ky);
    }
    let sz = 1.0 / at(dir, kz);
    let (sx, sy) = (at(dir, kx) * sz, at(dir, ky) * sz);
    let (pa, pb, pc) = (a - from, b - from, c - from);
    let shear = |p: Vec3| (at(p, kx) - sx * at(p, kz), at(p, ky) - sy * at(p, kz));
    let ((ax, ay), (bx, by), (cx, cy)) = (shear(pa), shear(pb), shear(pc));
    let (mut u, mut v, mut w) = (cx * by - cy * bx, ax * cy - ay * cx, bx * ay - by * ax);
    if u == 0.0 || v == 0.0 || w == 0.0 {
        let d = |p: f32, q: f32, r: f32, s: f32| (p as f64 * q as f64 - r as f64 * s as f64) as f32;
        (u, v, w) = (d(cx, by, cy, bx), d(ax, cy, ay, cx), d(bx, ay, by, ax));
    }
    if (u < 0.0 || v < 0.0 || w < 0.0) && (u > 0.0 || v > 0.0 || w > 0.0) {
        return None;
    }
    let det = u + v + w;
    if det == 0.0 {
        return None;
    }
    let (az, bz, cz) = (sz * at(pa, kz), sz * at(pb, kz), sz * at(pc, kz));
    let t = (u * az + v * bz + w * cz) / det;
    if !(0.0..=max).contains(&t) {
        return None;
    }
    let n = (b - a).cross(c - a).normalize();
    let normal = if n.dot(dir) > 0.0 { -n } else { n };
    Some(Touch { t, normal, inside: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(center: Vec3, half: f32) -> Obb {
        Obb { center, axes: [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)], half: Vec3::splat(half) }
    }

    #[test]
    fn a_box_is_hit_on_the_near_face() {
        let hit = ray_obb(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 100.0, &cube(Vec3::ZERO, 1.0)).unwrap();
        assert_eq!((hit.t, hit.normal, hit.inside), (4.0, Vec3::new(-1.0, 0.0, 0.0), false));
        assert!(ray_obb(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 3.9, &cube(Vec3::ZERO, 1.0)).is_none());
        assert!(ray_obb(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 100.0, &cube(Vec3::ZERO, 1.0)).is_none());
    }

    #[test]
    fn starting_inside_or_on_the_surface_is_a_hit_at_zero() {
        let dir = Vec3::new(0.0, 0.0, 1.0);
        for from in [Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 1.0)] {
            let hit = ray_obb(from, dir, 10.0, &cube(Vec3::ZERO, 1.0)).unwrap();
            assert_eq!(hit, Touch { t: 0.0, normal: -dir, inside: true }, "{from:?}");
        }
        let ball = ray_sphere(Vec3::new(0.0, 0.5, 0.0), dir, 10.0, Vec3::ZERO, 1.0).unwrap();
        assert_eq!(ball, Touch::inside(dir));
    }

    #[test]
    fn rays_along_edges_and_through_corners_never_miss() {
        let b = cube(Vec3::ZERO, 1.0);
        // Exactly along the top front edge, parallel to x: no NaN, a hit.
        let edge = ray_obb(Vec3::new(-5.0, 1.0, 1.0), Vec3::new(1.0, 0.0, 0.0), 10.0, &b).unwrap();
        assert_eq!((edge.t, edge.normal), (4.0, Vec3::new(-1.0, 0.0, 0.0)));
        // Exactly through a corner on the diagonal: the first of the equal sides.
        let d = Vec3::new(1.0, 1.0, 1.0).normalize();
        let corner = ray_obb(Vec3::splat(-3.0), d, 10.0, &b).unwrap();
        assert!((corner.t - 2.0 * 3f32.sqrt()).abs() < 1e-5, "{corner:?}");
        assert_eq!(corner.normal, Vec3::new(-1.0, 0.0, 0.0));
        assert_eq!(ray_obb(Vec3::splat(-3.0), d, 10.0, &b), Some(corner));
        // Grazing past a corner by a hair along a face misses; on it, it hits.
        assert!(ray_obb(Vec3::new(-5.0, 1.0001, 0.0), Vec3::new(1.0, 0.0, 0.0), 10.0, &b).is_none());
        // Many rays through the edge at y = 1, z = 1 from every angle in the y-z plane.
        for k in 0..64 {
            let a = k as f32 * 0.1;
            let dir = Vec3::new(0.3, -a.cos(), -a.sin()).normalize();
            let from = Vec3::new(0.0, 1.0, 1.0) - dir * 7.0;
            let hit = ray_obb(from, dir, 20.0, &b);
            assert!(hit.is_some() || dir.y >= 0.0 || dir.z >= 0.0, "{k}: {dir:?}");
        }
    }

    #[test]
    fn a_ball_is_hit_far_away_and_tiny() {
        let hit = ray_sphere(Vec3::new(0.0, 0.0, -1000.0), Vec3::new(0.0, 0.0, 1.0), 2000.0, Vec3::ZERO, 0.001);
        let hit = hit.unwrap();
        assert!((hit.t - 999.999).abs() < 1e-3, "{hit:?}");
        assert_eq!(hit.normal, Vec3::new(0.0, 0.0, -1.0));
        assert!(ray_sphere(Vec3::new(0.0, 2.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 20.0, Vec3::ZERO, 1.0).is_none());
        assert!(ray_sphere(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0), 20.0, Vec3::ZERO, 1.0).is_none());
    }

    #[test]
    fn a_ray_through_a_shared_edge_or_vertex_hits_a_triangle() {
        // A square of two triangles sharing the diagonal, and a fan around a vertex.
        let (a, b, c, d) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::UP);
        let tris = [[a, b, c], [a, c, d]];
        let dir = Vec3::new(0.0, 0.0, 1.0);
        for i in 0..=100 {
            let s = i as f32 / 100.0;
            let from = Vec3::new(s, s, -1.0);
            let hits = tris.iter().filter(|t| ray_triangle(from, dir, 5.0, **t).is_some()).count();
            assert!(hits >= 1, "the diagonal at {s} slipped through");
        }
        let hit = ray_triangle(Vec3::new(0.0, 0.0, -1.0), dir, 5.0, tris[0]).unwrap();
        assert_eq!((hit.t, hit.normal), (1.0, Vec3::new(0.0, 0.0, -1.0)));
        // From behind: the other side, its normal facing the ray.
        let back = ray_triangle(Vec3::new(0.5, 0.2, 1.0), -dir, 5.0, tris[0]).unwrap();
        assert_eq!(back.normal, dir);
        assert!(ray_triangle(Vec3::new(2.0, 0.2, -1.0), dir, 5.0, tris[0]).is_none());
        assert!(ray_triangle(Vec3::new(0.5, 0.2, -1.0), dir, 0.5, tris[0]).is_none());
    }
}
