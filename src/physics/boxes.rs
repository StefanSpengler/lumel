//! Box against box (turned boxes and flat rectangles alike): the separating
//! axis test over the 15 axes (3 faces each, 9 edge pairs) finds the
//! shallowest way apart. Faces win over edges unless an edge is clearly
//! shallower (the tolerances from Dirk Gregorius's GDC 2015 talk), so a box
//! resting flat gets a face contact. For a face contact the touching face
//! of the other box is clipped to the reference face's sides
//! (Sutherland-Hodgman), which gives the corners of the overlap: four
//! points for a box lying on another, the most a stack needs to stand.
//! More than four are cut to the deepest, the farthest from it, and the
//! two that span the most area. Edge against edge is one point.

use super::collide::{Manifold, Point};
use super::quat::comp;
use crate::collision::Obb;
use crate::math::Vec3;

/// An edge must be this much shallower than the best face to be chosen.
const EDGE_RELATIVE: f32 = 0.90;
/// Box B's face must be this much shallower than A's to be the reference.
const FACE_RELATIVE: f32 = 0.98;
const ABSOLUTE: f32 = 0.5 * super::LINEAR_SLOP;

/// The contact of box `a` and box `b`, the normal from `a` to `b`.
pub fn boxes(a: &Obb, b: &Obb, margin: f32) -> Manifold {
    let d = b.center - a.center;
    let (ha, hb) = (a.half, b.half);
    // |a_i . b_j|, a little extra so nearly parallel edges never give a false gap.
    let abs: [[f32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| a.axes[i].dot(b.axes[j]).abs() + 1e-6));
    let cell = |i: usize, j: usize| abs[i][j];
    let mut face_a = (f32::MIN, 0);
    for i in 0..3 {
        let reach = comp(ha, i) + (0..3).map(|j| comp(hb, j) * cell(i, j)).sum::<f32>();
        let sep = d.dot(a.axes[i]).abs() - reach;
        if sep > margin {
            return Manifold::default();
        }
        if sep > face_a.0 {
            face_a = (sep, i);
        }
    }
    let mut face_b = (f32::MIN, 0);
    for j in 0..3 {
        let reach = comp(hb, j) + (0..3).map(|i| comp(ha, i) * cell(i, j)).sum::<f32>();
        let sep = d.dot(b.axes[j]).abs() - reach;
        if sep > margin {
            return Manifold::default();
        }
        if sep > face_b.0 {
            face_b = (sep, j);
        }
    }
    let mut edge = (f32::MIN, 0, 0, Vec3::ZERO);
    for i in 0..3 {
        for j in 0..3 {
            let axis = a.axes[i].cross(b.axes[j]);
            let len = axis.length();
            if len < 1e-5 {
                continue; // parallel edges: the face axes cover them
            }
            let n = axis * (1.0 / len);
            let reach = (0..3).map(|k| comp(ha, k) * a.axes[k].dot(n).abs() + comp(hb, k) * b.axes[k].dot(n).abs());
            let sep = d.dot(n).abs() - reach.sum::<f32>();
            if sep > margin {
                return Manifold::default();
            }
            if sep > edge.0 {
                edge = (sep, i, j, if d.dot(n) < 0.0 { -n } else { n });
            }
        }
    }
    if edge.0 > EDGE_RELATIVE * face_a.0.max(face_b.0) + ABSOLUTE {
        return edges(a, b, edge.1, edge.2, edge.3);
    }
    if face_b.0 > FACE_RELATIVE * face_a.0 + ABSOLUTE {
        let mut m = face(b, face_b.1, a, margin);
        m.normal = -m.normal;
        m.key |= 1 << 30;
        m
    } else {
        face(a, face_a.1, b, margin)
    }
}

/// Edge `i` of `a` against edge `j` of `b`, `n` the axis from `a` to `b`.
fn edges(a: &Obb, b: &Obb, i: usize, j: usize, n: Vec3) -> Manifold {
    // The edge of each box that lies furthest towards the other.
    let on_edge = |o: &Obb, axis: usize, towards: Vec3| {
        let mut p = o.center;
        for k in (0..3).filter(|&k| k != axis) {
            let side = if o.axes[k].dot(towards) >= 0.0 { 1.0 } else { -1.0 };
            p += o.axes[k] * (comp(o.half, k) * side);
        }
        p
    };
    let (pa, pb) = (on_edge(a, i, n), on_edge(b, j, -n));
    let (ua, ub) = (a.axes[i], b.axes[j]);
    let (la, lb) = (comp(a.half, i), comp(b.half, j));
    // Closest points of the two segments (unit directions, so a = c = 1).
    let r = pa - pb;
    let (bb, cc, ff) = (ua.dot(ub), ua.dot(r), ub.dot(r));
    let denom = 1.0 - bb * bb;
    let mut s = if denom > 1e-6 { ((bb * ff - cc) / denom).clamp(-la, la) } else { 0.0 };
    let t = (bb * s + ff).clamp(-lb, lb);
    s = (bb * t - cc).clamp(-la, la);
    let (qa, qb) = (pa + ua * s, pb + ub * t);
    let separation = (qb - qa).dot(n);
    let mut m = Manifold { normal: n, count: 1, key: (1 << 29) | (i * 3 + j) as u32, ..Manifold::default() };
    m.points[0] = Point { pos: (qa + qb) * 0.5, separation, id: 0 };
    m
}

/// Face `axis` of `reference` (the side facing `incident`) against the most
/// opposed face of `incident`; the normal from `reference` to `incident`.
fn face(reference: &Obb, axis: usize, incident: &Obb, margin: f32) -> Manifold {
    let towards = incident.center - reference.center;
    let s = if towards.dot(reference.axes[axis]) >= 0.0 { 1.0 } else { -1.0 };
    let n = reference.axes[axis] * s;
    // The incident face: the one whose normal is most against n.
    let mut j = 0;
    for k in 1..3 {
        if incident.axes[k].dot(n).abs() > incident.axes[j].dot(n).abs() {
            j = k;
        }
    }
    let sigma = if incident.axes[j].dot(n) > 0.0 { -1.0 } else { 1.0 };
    let center = incident.center + incident.axes[j] * (sigma * comp(incident.half, j));
    let (u, v) = (incident.axes[(j + 1) % 3], incident.axes[(j + 2) % 3]);
    let (hu, hv) = (comp(incident.half, (j + 1) % 3), comp(incident.half, (j + 2) % 3));
    let mut poly = Poly::default();
    for (k, p) in
        [center + u * hu + v * hv, center - u * hu + v * hv, center - u * hu - v * hv, center + u * hu - v * hv]
            .into_iter()
            .enumerate()
    {
        poly.push(p, k as u32);
    }
    // Clip to the reference face's four sides.
    let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
    let sides = [
        (reference.axes[a1], comp(reference.half, a1)),
        (-reference.axes[a1], comp(reference.half, a1)),
        (reference.axes[a2], comp(reference.half, a2)),
        (-reference.axes[a2], comp(reference.half, a2)),
    ];
    for (k, &(side, limit)) in sides.iter().enumerate() {
        poly = clip(&poly, reference.center, side, limit, k as u32);
        if poly.len == 0 {
            return Manifold::default();
        }
    }
    let top = reference.center + n * comp(reference.half, axis);
    let mut found = [Point::default(); MAX_CORNERS];
    let mut count = 0;
    for &(p, id) in poly.corners() {
        let separation = (p - top).dot(n);
        if separation <= margin {
            found[count] = Point { pos: p - n * (separation * 0.5), separation, id };
            count += 1;
        }
    }
    let key = ((axis as u32 * 2 + u32::from(s > 0.0)) << 8) | (j as u32 * 2 + u32::from(sigma > 0.0));
    let mut m = Manifold { normal: n, key, ..Manifold::default() };
    four(&found[..count], n, &mut m);
    m
}

/// A face clipped by four sides has at most 4 + 4 corners (each cut of a
/// convex polygon adds at most one).
const MAX_CORNERS: usize = 8;

/// A convex polygon's corners with their ids, kept on the stack.
#[derive(Clone, Copy)]
struct Poly {
    corners: [(Vec3, u32); MAX_CORNERS],
    len: usize,
}

impl Default for Poly {
    fn default() -> Poly {
        Poly { corners: [(Vec3::ZERO, 0); MAX_CORNERS], len: 0 }
    }
}

impl Poly {
    fn push(&mut self, p: Vec3, id: u32) {
        self.corners[self.len] = (p, id);
        self.len += 1;
    }

    fn corners(&self) -> &[(Vec3, u32)] {
        &self.corners[..self.len]
    }
}

/// The part of polygon `poly` where (p - origin) . side <= limit; a new
/// corner gets an id made from the two it lies between and the side.
fn clip(poly: &Poly, origin: Vec3, side: Vec3, limit: f32, k: u32) -> Poly {
    let mut out = Poly::default();
    let corners = poly.corners();
    for (i, &(p, id)) in corners.iter().enumerate() {
        let (q, qid) = corners[(i + 1) % corners.len()];
        let (dp, dq) = ((p - origin).dot(side) - limit, (q - origin).dot(side) - limit);
        if dp <= 0.0 {
            out.push(p, id);
        }
        if (dp <= 0.0) != (dq <= 0.0) {
            let t = dp / (dp - dq);
            let (lo, hi) = (id.min(qid), id.max(qid));
            let new = 16 + k + 4 * (lo.wrapping_mul(31).wrapping_add(hi) % 0x0fff_ffff);
            out.push(p + (q - p) * t, new);
        }
    }
    out
}

/// Puts at most four of `points` into `m`: the deepest, the farthest from
/// it, then the two that make the biggest triangles on each side (all of
/// them if four or fewer).
fn four(points: &[Point], n: Vec3, m: &mut Manifold) {
    if points.len() <= 4 {
        for &p in points {
            m.points[m.count] = p;
            m.count += 1;
        }
        return;
    }
    let pick = |score: &dyn Fn(&Point) -> f32| {
        let mut best = 0;
        for i in 1..points.len() {
            if score(&points[i]) > score(&points[best]) {
                best = i;
            }
        }
        best
    };
    let a = pick(&|p| -p.separation);
    let pa = points[a].pos;
    let b = pick(&|p| (p.pos - pa).dot(p.pos - pa));
    let pb = points[b].pos;
    let area = |p: &Point| (pb - pa).cross(p.pos - pa).dot(n);
    let c = pick(&|p| area(p));
    let d = pick(&|p| -area(p));
    let mut chosen = [a, b, c, d];
    chosen.sort_unstable();
    for (i, &k) in chosen.iter().enumerate() {
        if i == 0 || k != chosen[i - 1] {
            m.points[m.count] = points[k];
            m.count += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::quat::Quat;

    fn obb(center: Vec3, half: Vec3, turn: Quat) -> Obb {
        Obb { center, axes: turn.axes(), half }
    }

    #[test]
    fn a_box_resting_on_another_touches_at_its_four_bottom_corners() {
        let floor = obb(Vec3::new(0.0, -0.5, 0.0), Vec3::new(5.0, 0.5, 5.0), Quat::IDENTITY);
        let cube = obb(Vec3::new(0.2, 0.49, 0.0), Vec3::splat(0.5), Quat::from_euler(Vec3::new(0.0, 0.5, 0.0)));
        let m = boxes(&floor, &cube, 0.0);
        assert_eq!(m.count, 4, "{m:?}");
        assert!((m.normal - Vec3::UP).length() < 1e-6);
        for p in m.points() {
            assert!((p.separation + 0.01).abs() < 1e-5 && (p.pos.y + 0.005).abs() < 1e-5, "{p:?}");
        }
        // Seen from the cube: the same points, the normal down.
        let m2 = boxes(&cube, &floor, 0.0);
        assert!((m2.normal + Vec3::UP).length() < 1e-6 && m2.count == 4, "{m2:?}");
    }

    #[test]
    fn overlapping_faces_are_clipped_to_the_overlap() {
        // A wide plank across a narrow box: the overlap is the box's top.
        let low = obb(Vec3::ZERO, Vec3::new(0.25, 0.5, 0.25), Quat::IDENTITY);
        let plank = obb(Vec3::new(0.0, 0.99, 0.0), Vec3::new(2.0, 0.5, 0.25), Quat::IDENTITY);
        let m = boxes(&low, &plank, 0.0);
        assert_eq!(m.count, 4, "{m:?}");
        for p in m.points() {
            assert!(p.pos.x.abs() <= 0.25 + 1e-5 && p.pos.z.abs() <= 0.25 + 1e-5, "{p:?}");
        }
    }

    #[test]
    fn crossed_edges_touch_at_one_point_and_apart_is_nothing() {
        // Two long bars crossed at right angles, each turned 45 degrees about its length.
        let quarter = std::f32::consts::FRAC_PI_4;
        let a = obb(Vec3::ZERO, Vec3::new(2.0, 0.5, 0.5), Quat::from_euler(Vec3::new(quarter, 0.0, 0.0)));
        let b = obb(Vec3::new(0.0, 1.4, 0.0), Vec3::new(0.5, 0.5, 2.0), Quat::from_euler(Vec3::new(0.0, 0.0, quarter)));
        let m = boxes(&a, &b, 0.0);
        assert_eq!(m.count, 1, "{m:?}");
        assert!((m.normal - Vec3::UP).length() < 1e-4 && m.key & (1 << 29) != 0, "{m:?}");
        let gap = 1.4 - 2.0 * 0.5 * 2f32.sqrt();
        assert!((m.points[0].separation - gap).abs() < 1e-4, "{m:?}");
        let far = obb(Vec3::new(0.0, 3.0, 0.0), Vec3::splat(0.5), Quat::IDENTITY);
        assert_eq!(boxes(&a, &far, 0.1).count, 0);
    }

    #[test]
    fn the_same_boxes_give_the_same_ids_and_more_than_four_are_cut_to_four() {
        let floor = obb(Vec3::ZERO, Vec3::new(0.5, 0.5, 0.5), Quat::IDENTITY);
        // Turned 45 degrees about Y on top: the overlap is an octagon.
        let top = obb(Vec3::new(0.0, 0.99, 0.0), Vec3::splat(0.5), Quat::from_euler(Vec3::new(0.0, 0.785, 0.0)));
        let m = boxes(&floor, &top, 0.0);
        assert_eq!(m.count, 4);
        assert_eq!(m, boxes(&floor, &top, 0.0));
    }
}
