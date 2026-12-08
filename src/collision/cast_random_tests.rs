//! Moving balls and boxes (`cast.rs`) against a slow, plain answer, over
//! thousands of random cases from a fixed seed (the same cases every run):
//! lined-up, turned and flat boxes, balls, and small meshes (some faces of
//! no area). The plain answer steps along the way in 1 mm steps and asks
//! "do they overlap?" with its own overlap tests, written apart from
//! `cast.rs`: a reported touch must be touching (overlapping when 2 mm
//! bigger) and nothing may overlap by more than 2 mm earlier on the way; no
//! touch means nothing overlaps by more than 2 mm anywhere on it.

use super::cast::{ball_shape, ball_triangle, box_shape, box_triangle};
use super::ray::Touch;
use super::{Obb, Shape};
use crate::math::Vec3;

/// How far a touch may be off, in metres.
const TOL: f32 = 2e-3;
/// The plain answer's step along the way.
const STEP: f32 = 1e-3;

/// A small fixed-seed generator (xorshift32): the same numbers on every machine.
struct Dice(u32);

impl Dice {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
    fn point(&mut self, r: f32) -> Vec3 {
        Vec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
    fn unit(&mut self) -> Vec3 {
        loop {
            let p = self.point(1.0);
            let l = p.length();
            if l > 0.1 && l <= 1.0 {
                return p * (1.0 / l);
            }
        }
    }
}

/// What is hit: a shape, or a mesh's triangles.
#[derive(Debug)]
enum Target {
    Shape(Shape),
    Mesh(Vec<[Vec3; 3]>),
}

fn target(d: &mut Dice) -> Target {
    let center = d.point(3.0);
    let lined = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    match (d.next() * 5.0) as u32 {
        0 => Target::Shape(Shape::Box(Obb {
            center,
            axes: lined,
            half: Vec3::new(d.range(0.1, 2.0), d.range(0.1, 2.0), d.range(0.1, 2.0)),
        })),
        1 | 2 => {
            let x = d.unit();
            let y = x.cross(d.unit()).normalize();
            let z = x.cross(y);
            let mut half = Vec3::new(d.range(0.1, 2.0), d.range(0.1, 2.0), d.range(0.1, 2.0));
            if d.next() < 0.3 {
                half.y = 0.0; // flat
            }
            Target::Shape(Shape::Box(Obb { center, axes: [x, y, z], half }))
        }
        3 => Target::Shape(Shape::Sphere { center, radius: d.range(0.1, 2.0) }),
        _ => {
            let count = 1 + (d.next() * 4.0) as usize;
            let tris = (0..count)
                .map(|i| {
                    let a = center + d.point(1.5);
                    let b = center + d.point(1.5);
                    // Every third has a corner twice: a face of no area.
                    let c = if i % 3 == 2 { a } else { center + d.point(1.5) };
                    [a, b, c]
                })
                .collect();
            Target::Mesh(tris)
        }
    }
}

/// The point of segment `a`-`b` nearest `p`.
fn on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let e = b - a;
    let ee = e.dot(e);
    if ee == 0.0 {
        return a;
    }
    a + e * ((p - a).dot(e) / ee).clamp(0.0, 1.0)
}

/// The distance from `p` to triangle `t`: to its plane when it falls inside, else to its edges.
fn to_triangle(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let n = (b - a).cross(c - a);
    if n.length() > 1e-6 {
        let n = n.normalize();
        let q = p - n * (p - a).dot(n);
        let inside = [(a, b), (b, c), (c, a)].iter().all(|&(s, e)| (e - s).cross(q - s).dot(n) >= 0.0);
        if inside {
            return (p - q).length();
        }
    }
    [(a, b), (b, c), (c, a)].iter().map(|&(s, e)| (on_segment(p, s, e) - p).length()).fold(f32::INFINITY, f32::min)
}

/// The distance from `p` to a turned box (0 inside).
fn to_obb(p: Vec3, o: &Obb) -> f32 {
    let d = p - o.center;
    let h = [o.half.x, o.half.y, o.half.z];
    let out: f32 = (0..3).map(|i| (d.dot(o.axes[i]).abs() - h[i]).max(0.0).powi(2)).sum();
    out.sqrt()
}

/// Whether segment `a`-`b` meets the turned box (the slabs, in its frame).
fn segment_obb(a: Vec3, b: Vec3, o: &Obb) -> bool {
    let h = [o.half.x, o.half.y, o.half.z];
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for (axis, h) in o.axes.iter().zip(h) {
        let (p, d) = ((a - o.center).dot(*axis), (b - a).dot(*axis));
        if d.abs() < 1e-12 {
            if p.abs() > h {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((-h - p) / d, (h - p) / d);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
        if lo > hi {
            return false;
        }
    }
    true
}

/// Whether segment `a`-`b` crosses triangle `t` (Möller and Trumbore).
fn segment_triangle(a: Vec3, b: Vec3, [p, q, r]: [Vec3; 3]) -> bool {
    let (e1, e2, d) = (q - p, r - p, b - a);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-12 {
        return false;
    }
    let s = a - p;
    let u = s.dot(h) / det;
    let qv = s.cross(e1);
    let v = d.dot(qv) / det;
    let t = e2.dot(qv) / det;
    (0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&t)
}

fn lined(center: Vec3, half: Vec3) -> Obb {
    Obb { center, axes: [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)], half }
}

fn box_edges(o: &Obb) -> Vec<(Vec3, Vec3)> {
    let c = super::cast::corners(o);
    crate::math::Aabb::EDGES.iter().map(|&(i, j)| (c[i], c[j])).collect()
}

/// Whether a ball of radius `r` at `p` overlaps the target.
fn ball_overlaps(p: Vec3, r: f32, t: &Target) -> bool {
    match t {
        Target::Shape(Shape::Box(o) | Shape::Rect(o)) => to_obb(p, o) <= r,
        Target::Shape(Shape::Sphere { center, radius }) => (p - *center).length() <= r + radius,
        Target::Mesh(tris) => tris.iter().any(|&tri| to_triangle(p, tri) <= r),
    }
}

/// Whether a lined-up box (`center`, `half`) overlaps the target: an edge of
/// one meets the other (two convex solids that meet always have one).
fn box_overlaps(center: Vec3, half: Vec3, t: &Target) -> bool {
    let me = lined(center, half);
    match t {
        Target::Shape(Shape::Box(o) | Shape::Rect(o)) => {
            box_edges(o).iter().any(|&(a, b)| segment_obb(a, b, &me))
                || box_edges(&me).iter().any(|&(a, b)| segment_obb(a, b, o))
        }
        Target::Shape(Shape::Sphere { center: c, radius }) => to_obb(*c, &me) <= *radius,
        Target::Mesh(tris) => tris.iter().any(|&tri| {
            [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])].iter().any(|&(a, b)| segment_obb(a, b, &me))
                || box_edges(&me).iter().any(|&(a, b)| segment_triangle(a, b, tri))
        }),
    }
}

/// The fast answer: the first touch of the target.
fn fast(t: &Target, cast: &dyn Fn(&Shape) -> Option<Touch>, tri: &dyn Fn([Vec3; 3]) -> Option<Touch>) -> Option<Touch> {
    match t {
        Target::Shape(s) => cast(s),
        Target::Mesh(tris) => tris.iter().filter_map(|&x| tri(x)).fold(None, |best: Option<Touch>, h| {
            if best.map_or(true, |b| h.t < b.t) {
                Some(h)
            } else {
                best
            }
        }),
    }
}

/// A ball round the target: its centre and radius.
fn bound(t: &Target) -> (Vec3, f32) {
    match t {
        Target::Shape(Shape::Box(o) | Shape::Rect(o)) => (o.center, o.half.length()),
        Target::Shape(Shape::Sphere { center, radius }) => (*center, *radius),
        Target::Mesh(tris) => {
            let c = tris[0][0];
            (c, tris.iter().flatten().map(|p| (*p - c).length()).fold(0.0, f32::max))
        }
    }
}

/// What is wrong with `got` against the plain answer, if anything.
/// `overlaps(at, grow)`: whether the moving thing at `at`, grown by `grow`,
/// overlaps; `gap(at)`: at most how far apart they are there (steps skip
/// that far at once, as nothing can meet sooner).
fn judge(
    got: Option<Touch>,
    (from, dir, max): (Vec3, Vec3, f32),
    overlaps: &dyn Fn(Vec3, f32) -> bool,
    gap: &dyn Fn(Vec3) -> f32,
) -> Option<String> {
    let clear_until = |end: f32| {
        let mut s = 0.0;
        while s < end {
            let skip = gap(from + dir * s);
            if skip > STEP {
                s += skip;
                continue;
            }
            if overlaps(from + dir * s, -TOL) {
                return Some(s);
            }
            s += STEP;
        }
        None
    };
    match got {
        None => clear_until(max).map(|s| format!("no touch, but it overlaps at {s}")),
        Some(h) if h.inside => (!overlaps(from, TOL)).then(|| "inside, but not overlapping at the start".into()),
        Some(h) => {
            if !(h.t.is_finite() && (h.normal.length() - 1.0).abs() < 1e-3 && h.normal.dot(dir) <= 1e-3) {
                return Some(format!("a bad touch {h:?}"));
            }
            if h.t > max {
                return Some(format!("a touch past the longest distance {h:?}"));
            }
            if !overlaps(from + dir * h.t, TOL) {
                return Some(format!("touch at {}, but not touching there", h.t));
            }
            clear_until(h.t - TOL).map(|s| format!("touch at {}, but it overlaps earlier, at {s}", h.t))
        }
    }
}

#[test]
fn ball_and_box_casts_agree_with_stepping_along() {
    let mut d = Dice(0x9e37_79b9);
    let (mut wrong, mut hits, mut cases) = (Vec::new(), 0, 0);
    for case in 0..3000 {
        let t = target(&mut d);
        let (c, reach) = bound(&t);
        // Start up to 8 m out, heading roughly towards the target (some miss).
        let from = c + d.point(8.0);
        let dir = (c + d.point(reach + 0.5) - from).normalize();
        let max = d.range(2.0, 14.0);
        let size = d.range(0.0, 1.0);
        let ball = fast(&t, &|s| ball_shape(from, size, dir, max, s), &|x| ball_triangle(from, size, dir, max, x));
        let half = Vec3::new(size, d.range(0.0, 1.0), d.range(0.0, 1.0));
        let boxed = fast(&t, &|s| box_shape(from, half, dir, max, s), &|x| box_triangle(from, half, dir, max, x));
        let way = (from, dir, max);
        let apart = |p: Vec3, mine: f32| (p - c).length() - reach - mine - 2.0 * TOL;
        let ball_says = judge(ball, way, &|p, g| ball_overlaps(p, (size + g).max(0.0), &t), &|p| apart(p, size));
        let box_says = judge(boxed, way, &|p, g| box_overlaps(p, (half + Vec3::splat(g)).max(Vec3::ZERO), &t), &|p| {
            apart(p, half.length())
        });
        hits += ball.is_some() as usize + boxed.is_some() as usize;
        cases += 2;
        for (what, says) in [("ball", ball_says), ("box", box_says)] {
            if let Some(says) = says {
                wrong.push(format!(
                    "case {case} {what} from {from:?} dir {dir:?} max {max} size {size} half {half:?} vs {t:?}: {says}"
                ));
            }
        }
    }
    assert!(hits > cases / 4 && hits < cases * 3 / 4, "the cases should both hit and miss: {hits} of {cases}");
    assert!(
        wrong.is_empty(),
        "{} of {cases} wrong:\n{}",
        wrong.len(),
        wrong.iter().take(8).cloned().collect::<Vec<_>>().join("\n")
    );
}
