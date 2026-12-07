//! Moving a capsule in a straight line until it first touches a shape, by
//! exact formulas. The first touch is always between one part of the
//! capsule (an end ball or its side) and one part of the shape (a face, an
//! edge or a corner), so the sweep solves each pair in closed form (a line
//! against a plane, a ball or a cylinder, or two lines at a set distance)
//! and keeps the earliest. No iteration, so it costs the same every time.
//!
//! The capsule's radius is grown by [`CONTACT_EPS`] for the sweep, so it
//! stops that far from what it hits.

use super::push::way_out;
use super::{separation, Capsule, Shape, CONTACT_EPS};
use crate::math::Vec3;

/// Where a moving capsule first touches something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// How far along the move it can go, 0 to 1: it then stays [`CONTACT_EPS`] away.
    pub time: f32,
    /// The surface's direction there, pointing towards the capsule.
    pub normal: Vec3,
    /// Which shape, by its index in the list swept against (0 for [`sweep()`]).
    pub index: usize,
}

/// Moves `capsule` by `motion` until it comes within [`CONTACT_EPS`] of
/// `shape`. `None` if it never does or doesn't move. Already within
/// [`CONTACT_EPS`]: a hit at time 0 if the move goes further in, `None` if
/// it slides along or away. Already overlapping: a hit at time 0 whose
/// normal is the shortest way out.
pub fn sweep(capsule: &Capsule, motion: Vec3, shape: &Shape) -> Option<Hit> {
    if motion == Vec3::ZERO {
        return None;
    }
    let start = separation(capsule, shape);
    if start.gap < 0.0 {
        return Some(Hit { time: 0.0, normal: way_out(capsule, shape).normalize(), index: 0 });
    }
    if start.gap < CONTACT_EPS {
        let into = motion.dot(start.normal) < 0.0;
        return into.then_some(Hit { time: 0.0, normal: start.normal, index: 0 });
    }
    // The gap shrinks by at most the length of the move: too far to reach.
    if start.gap - motion.length() > CONTACT_EPS {
        return None;
    }
    let radius = capsule.radius + CONTACT_EPS;
    let time = match shape {
        Shape::Box(o) | Shape::Rect(o) => {
            let local = |p: Vec3| {
                let q = p - o.center;
                Vec3::new(q.dot(o.axes[0]), q.dot(o.axes[1]), q.dot(o.axes[2]))
            };
            let along = |d: Vec3| Vec3::new(d.dot(o.axes[0]), d.dot(o.axes[1]), d.dot(o.axes[2]));
            box_toi(local(capsule.a), local(capsule.b), along(motion), o.half, radius)
        }
        // The ball's centre, seen from the capsule, moves backwards into a capsule grown by its radius.
        Shape::Sphere { center, radius: ball } => capsule_toi(capsule.a, capsule.b, radius + ball, *center, -motion),
    }?;
    let normal = separation(&capsule.moved(motion * time), shape).normal;
    Some(Hit { time, normal, index: 0 })
}

/// [`sweep()`] against every shape: the first hit; equal times go to the lowest index.
pub fn sweep_all<'a>(capsule: &Capsule, motion: Vec3, shapes: impl IntoIterator<Item = &'a Shape>) -> Option<Hit> {
    let mut first: Option<Hit> = None;
    for (index, shape) in shapes.into_iter().enumerate() {
        if let Some(hit) = sweep(capsule, motion, shape) {
            if !matches!(first, Some(kept) if hit.time >= kept.time) {
                first = Some(Hit { index, ..hit });
            }
        }
    }
    first
}

/// The earliest of the times offered (each from 0 to 1).
struct Earliest(Option<f32>);

impl Earliest {
    fn offer(&mut self, t: Option<f32>) {
        if let Some(t) = t.filter(|t| (0.0..=1.0).contains(t)) {
            if !matches!(self.0, Some(kept) if t >= kept) {
                self.0 = Some(t);
            }
        }
    }
}

fn get(v: Vec3, k: usize) -> f32 {
    [v.x, v.y, v.z][k]
}

/// First time, 0 to 1, that segment `a`-`b` moving by `v` comes within
/// `r` of the box `-h..h` (all in the box's own frame). The segment starts
/// farther than `r` away.
fn box_toi(a: Vec3, b: Vec3, v: Vec3, h: Vec3, r: f32) -> Option<f32> {
    let mut first = Earliest(None);
    let corner = |signs: [f32; 3]| Vec3::new(signs[0] * h.x, signs[1] * h.y, signs[2] * h.z);
    let signs = [-1.0f32, 1.0];
    // An end ball against a face, an edge or a corner.
    for p in [a, b] {
        for k in 0..3 {
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            for s in signs {
                // The face across axis k: the ball's centre reaches the plane r out from it.
                // Already within r of it (rounding at rest): at once, if moving in.
                let (pk, vk) = (s * get(p, k), s * get(v, k));
                let plane = get(h, k) + r;
                if pk > get(h, k) && vk < 0.0 {
                    let t = ((plane - pk) / vk).max(0.0);
                    let q = p + v * t;
                    if get(q, i).abs() <= get(h, i) && get(q, j).abs() <= get(h, j) {
                        first.offer(Some(t));
                    }
                }
            }
            // The four edges along axis k: a cylinder of radius r around each.
            for si in signs {
                for sj in signs {
                    let (ci, cj) = (si * get(h, i), sj * get(h, j));
                    let t = circle_toi(get(p, i) - ci, get(p, j) - cj, get(v, i), get(v, j), r);
                    if let Some(t) = t {
                        if (get(p, k) + get(v, k) * t).abs() <= get(h, k) {
                            first.offer(Some(t));
                        }
                    }
                }
            }
        }
        for sx in signs {
            for sy in signs {
                for sz in signs {
                    first.offer(ball_toi(p, v, corner([sx, sy, sz]), r));
                }
            }
        }
    }
    // A corner against the capsule's side: the corner, seen from the capsule, moves backwards.
    for sx in signs {
        for sy in signs {
            for sz in signs {
                first.offer(side_toi(a, b, r, corner([sx, sy, sz]), -v));
            }
        }
    }
    // The capsule's side against an edge: two lines whose distance falls to r.
    for k in 0..3 {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        for si in signs {
            for sj in signs {
                let mut e0 = [0.0f32; 3];
                e0[i] = si * get(h, i);
                e0[j] = sj * get(h, j);
                let mut e1 = e0;
                e0[k] = -get(h, k);
                e1[k] = get(h, k);
                let (e0, e1) = (Vec3::new(e0[0], e0[1], e0[2]), Vec3::new(e1[0], e1[1], e1[2]));
                first.offer(lines_toi(a, b, v, e0, e1, r));
            }
        }
    }
    first.0
}

/// First time a segment `a`-`b` moving by `v` comes within `r` of the point
/// `p`, as the point moving by `-v` into the capsule around the segment:
/// its side or its end balls.
fn capsule_toi(a: Vec3, b: Vec3, r: f32, p: Vec3, v: Vec3) -> Option<f32> {
    let mut first = Earliest(None);
    first.offer(side_toi(a, b, r, p, v));
    first.offer(ball_toi(p, v, a, r));
    first.offer(ball_toi(p, v, b, r));
    first.0
}

/// When a 2D point at (x, y) moving by (vx, vy) first reaches distance `r`
/// from the origin, if it starts outside.
fn circle_toi(x: f32, y: f32, vx: f32, vy: f32, r: f32) -> Option<f32> {
    entry(vx * vx + vy * vy, 2.0 * (x * vx + y * vy), x * x + y * y - r * r)
}

/// When point `p` moving by `v` first reaches distance `r` from `c`, if it starts farther.
fn ball_toi(p: Vec3, v: Vec3, c: Vec3, r: f32) -> Option<f32> {
    let m = p - c;
    entry(v.dot(v), 2.0 * m.dot(v), m.dot(m) - r * r)
}

/// When point `p` moving by `v` first reaches distance `r` from the side of
/// segment `a`-`b` (its closest point strictly between the ends; the ends
/// are the end balls' job).
fn side_toi(a: Vec3, b: Vec3, r: f32, p: Vec3, v: Vec3) -> Option<f32> {
    let axis = b - a;
    let len2 = axis.dot(axis);
    if len2 == 0.0 {
        return None;
    }
    let across = |w: Vec3| w - axis * (w.dot(axis) / len2);
    let (m, n) = (across(p - a), across(v));
    let t = entry(n.dot(n), 2.0 * m.dot(n), m.dot(m) - r * r)?;
    let s = (p + v * t - a).dot(axis) / len2;
    (s > 0.0 && s < 1.0).then_some(t)
}

/// The first root of `qa t² + qb t + qc = 0`, for a point that starts
/// outside (`qc > 0`) and moves in; `None` if it never gets there. One that
/// starts on or inside (`qc <= 0`, only by rounding: [`sweep()`] has ruled
/// out a real start inside) and moves in enters at once.
fn entry(qa: f32, qb: f32, qc: f32) -> Option<f32> {
    if qa <= 0.0 || qb >= 0.0 {
        return None;
    }
    if qc <= 0.0 {
        return Some(0.0);
    }
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return None;
    }
    // The smaller root, written so it doesn't lose digits (qb < 0 here).
    Some(2.0 * qc / (-qb + disc.sqrt()))
}

/// When segment `a`-`b` moving by `v` first comes within `r` of segment
/// `e0`-`e1` with both closest points strictly inside their segments (the
/// side against an edge). Parallel lines are left to the other cases.
fn lines_toi(a: Vec3, b: Vec3, v: Vec3, e0: Vec3, e1: Vec3, r: f32) -> Option<f32> {
    let (d1, d2) = (b - a, e1 - e0);
    let n = d1.cross(d2);
    let len = n.length();
    if len <= 1e-6 * d1.length() * d2.length() {
        return None;
    }
    let n = n * (1.0 / len);
    let (start, speed) = ((a - e0).dot(n), v.dot(n));
    // Only while they close in; already within r (rounding at rest) is at once.
    if speed == 0.0 || start * speed > 0.0 {
        return None;
    }
    let t = ((r.copysign(start) - start) / speed).max(0.0);
    // The closest points of the two lines at that time.
    let w = a + v * t - e0;
    let (aa, bb, cc, dd, ee) = (d1.dot(d1), d1.dot(d2), d2.dot(d2), d1.dot(w), d2.dot(w));
    let den = aa * cc - bb * bb;
    let (u, s) = ((bb * ee - cc * dd) / den, (aa * ee - bb * dd) / den);
    (u > 0.0 && u < 1.0 && s > 0.0 && s < 1.0).then_some(t)
}
