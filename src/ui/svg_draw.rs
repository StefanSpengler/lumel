//! Drawing a read SVG icon at a pixel size: curves and arcs cut into lines
//! (no piece strays more than a tenth of a pixel), strokes turned into
//! polygons, each fill and stroke covered by exact area, painted in order.

use super::{Cap, Icon, Join, Segment, Style, P};
use crate::font::raster::fill_polygons;

/// How far a line may stray from the curve it stands for, in pixels (a
/// fiftieth: round icon parts then lose under 0.1% of their area).
const TOLERANCE: f64 = 0.02;
/// SVG's default miter limit: past it a miter join is cut flat.
const MITER_LIMIT: f64 = 4.0;

fn steps(deviation: f64) -> usize {
    ((deviation / TOLERANCE).sqrt().ceil() as usize).clamp(1, 256)
}

fn lerp(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn len(p: P) -> f64 {
    (p.0 * p.0 + p.1 * p.1).sqrt()
}

/// The points of an arc from `a` to `b` (SVG's endpoint form), mapped by `map`, `a` left out.
#[allow(clippy::too_many_arguments)]
fn arc(a: P, (rx, ry): P, rotation: f64, large: bool, sweep: bool, b: P, scale: f64, map: impl Fn(P) -> P) -> Vec<P> {
    if rx == 0.0 || ry == 0.0 || a == b {
        return vec![map(b)];
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    let (rx, ry) = if lambda > 1.0 { (rx * lambda.sqrt(), ry * lambda.sqrt()) } else { (rx, ry) };
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let k = if den > 0.0 { (num / den).sqrt() } else { 0.0 } * if large == sweep { -1.0 } else { 1.0 };
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (cos * cx1 - sin * cy1 + (a.0 + b.0) / 2.0, sin * cx1 + cos * cy1 + (a.1 + b.1) / 2.0);
    let angle = |u: P, v: P| (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1);
    let start = angle((1.0, 0.0), ((x1 - cx1) / rx, (y1 - cy1) / ry));
    let mut delta = angle(((x1 - cx1) / rx, (y1 - cy1) / ry), ((-x1 - cx1) / rx, (-y1 - cy1) / ry));
    if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    }
    let r = rx.max(ry) * scale;
    let per = 2.0 * (1.0 - (TOLERANCE / r).min(1.0)).acos();
    let n = ((delta.abs() / per.max(1e-3)).ceil() as usize).clamp(1, 512);
    (1..=n)
        .map(|i| {
            let t = start + delta * i as f64 / n as f64;
            let (ps, pc) = t.sin_cos();
            let (ex, ey) = (rx * pc, ry * ps);
            if i == n {
                map(b)
            } else {
                map((cos * ex - sin * ey + cx, sin * ex + cos * ey + cy))
            }
        })
        .collect()
}

/// The path's subpaths as lines in pixels: (points, closed).
fn flatten(segments: &[Segment], scale: f64, map: &impl Fn(P) -> P) -> Vec<(Vec<P>, bool)> {
    let mut out: Vec<(Vec<P>, bool)> = Vec::new();
    let (mut at, mut start, mut reopen) = ((0.0, 0.0), (0.0, 0.0), false);
    for s in segments {
        let here = map(at);
        match *s {
            Segment::Move(p) => {
                out.push((vec![map(p)], false));
                (at, start, reopen) = (p, p, false);
                continue;
            }
            Segment::Close => {
                if let Some(last) = out.last_mut() {
                    last.1 = true;
                }
                (at, reopen) = (start, true);
                continue;
            }
            _ => {}
        }
        // Drawing on after Z starts a new subpath where the last one began.
        if reopen {
            out.push((vec![map(start)], false));
            reopen = false;
        }
        let points: Vec<P> = match *s {
            Segment::Line(p) => vec![map(p)],
            Segment::Quad(c, p) => {
                let (c, e) = (map(c), map(p));
                let n = steps(len((here.0 - 2.0 * c.0 + e.0, here.1 - 2.0 * c.1 + e.1)) / 4.0);
                (1..=n).map(|i| i as f64 / n as f64).map(|t| lerp(lerp(here, c, t), lerp(c, e, t), t)).collect()
            }
            Segment::Cubic(c1, c2, p) => {
                let (c1, c2, e) = (map(c1), map(c2), map(p));
                let d1 = len((here.0 - 2.0 * c1.0 + c2.0, here.1 - 2.0 * c1.1 + c2.1));
                let d2 = len((c1.0 - 2.0 * c2.0 + e.0, c1.1 - 2.0 * c2.1 + e.1));
                let n = steps(0.75 * d1.max(d2));
                (1..=n)
                    .map(|i| i as f64 / n as f64)
                    .map(|t| {
                        let (a, b, c) = (lerp(here, c1, t), lerp(c1, c2, t), lerp(c2, e, t));
                        lerp(lerp(a, b, t), lerp(b, c, t), t)
                    })
                    .collect()
            }
            Segment::Arc(r, rot, large, sweep, p) => arc(at, r, rot, large, sweep, p, scale, map),
            Segment::Move(_) | Segment::Close => unreachable!("handled above"),
        };
        at = match *s {
            Segment::Line(p) | Segment::Quad(_, p) | Segment::Cubic(_, _, p) | Segment::Arc(.., p) => p,
            _ => at,
        };
        if let Some(last) = out.last_mut() {
            last.0.extend(points);
        }
    }
    let same = |a: &P, b: &P| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    for (pts, closed) in &mut out {
        pts.dedup_by(|a, b| same(a, b));
        if *closed && pts.len() > 1 && same(&pts[0], &pts[pts.len() - 1]) {
            pts.pop();
        }
    }
    out
}

/// The polygon wound so its area is positive (all pieces of a stroke one way).
fn wound(mut p: Vec<P>) -> Vec<P> {
    let area: f64 = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    if area < 0.0 {
        p.reverse();
    }
    p
}

fn circle(c: P, r: f64) -> Vec<P> {
    let per = 2.0 * (1.0 - (TOLERANCE / r).min(1.0)).acos();
    let n = ((std::f64::consts::TAU / per.max(1e-3)).ceil() as usize).clamp(8, 256);
    // Corners a little outside the circle, so the polygon's area is the circle's.
    let step = std::f64::consts::TAU / n as f64;
    let r = r * (step / step.sin()).sqrt();
    (0..n)
        .map(|i| {
            let (s, c2) = (step * i as f64).sin_cos();
            (c.0 + r * c2, c.1 + r * s)
        })
        .collect()
}

/// A stroke of half width `h` along each subpath, as polygons.
fn stroke(paths: &[(Vec<P>, bool)], h: f64, style: &Style) -> Vec<Vec<P>> {
    let mut out = Vec::new();
    let off = |p: P, n: P, k: f64| (p.0 + n.0 * k, p.1 + n.1 * k);
    for (pts, closed) in paths {
        let n = pts.len();
        if n == 1 {
            match style.cap {
                Cap::Round => out.push(circle(pts[0], h)),
                Cap::Square => {
                    let p = pts[0];
                    out.push(vec![(p.0 - h, p.1 - h), (p.0 + h, p.1 - h), (p.0 + h, p.1 + h), (p.0 - h, p.1 + h)]);
                }
                Cap::Butt => {}
            }
            continue;
        }
        let segs = if *closed { n } else { n - 1 };
        let dir = |i: usize| {
            let (a, b) = (pts[i % n], pts[(i + 1) % n]);
            let l = len((b.0 - a.0, b.1 - a.1)).max(1e-12);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        for i in 0..segs {
            let (a, b, d) = (pts[i % n], pts[(i + 1) % n], dir(i));
            let nrm = (-d.1, d.0);
            out.push(vec![off(a, nrm, h), off(b, nrm, h), off(b, nrm, -h), off(a, nrm, -h)]);
        }
        let joins: Vec<usize> = if *closed { (0..n).collect() } else { (1..n - 1).collect() };
        for v in joins {
            let (d1, d2) = (dir((v + n - 1) % n), dir(v));
            let p = pts[v];
            match style.join {
                Join::Round => out.push(circle(p, h)),
                join => {
                    let (n1, n2) = ((-d1.1, d1.0), (-d2.1, d2.0));
                    let cross = d1.0 * d2.1 - d1.1 * d2.0;
                    let side = if cross > 0.0 { -1.0 } else { 1.0 };
                    let (o1, o2) = (off(p, n1, h * side), off(p, n2, h * side));
                    let half = (1.0 + d1.0 * d2.0 + d1.1 * d2.1).max(0.0) / 2.0; // cos^2 of half the turn
                    let ratio = if half > 0.0 { 1.0 / half.sqrt() } else { f64::INFINITY };
                    if join == Join::Miter && ratio <= MITER_LIMIT {
                        let m = (n1.0 + n2.0, n1.1 + n2.1);
                        let l = len(m).max(1e-12);
                        out.push(vec![p, o1, off(p, (m.0 / l, m.1 / l), h * side * ratio), o2]);
                    } else {
                        out.push(vec![p, o1, o2]);
                    }
                }
            }
        }
        if !*closed {
            for (end, d) in [
                (pts[0], {
                    let d = dir(0);
                    (-d.0, -d.1)
                }),
                (pts[n - 1], dir(n - 2)),
            ] {
                match style.cap {
                    Cap::Round => out.push(circle(end, h)),
                    Cap::Square => {
                        let nrm = (-d.1, d.0);
                        let tip = off(end, d, h);
                        out.push(vec![off(end, nrm, h), off(tip, nrm, h), off(tip, nrm, -h), off(end, nrm, -h)]);
                    }
                    Cap::Butt => {}
                }
            }
        }
    }
    out.into_iter().map(wound).collect()
}

/// The icon drawn on a `width` x `height` picture, its view box scaled
/// evenly and centred: straight RGBA, rows from the top.
pub fn draw(icon: &Icon, width: u32, height: u32) -> Vec<[u8; 4]> {
    let (w, h) = (width as usize, height as usize);
    let [vx, vy, vw, vh] = icon.view;
    let s = (width as f64 / vw).min(height as f64 / vh);
    let (ox, oy) = ((width as f64 - vw * s) / 2.0 - vx * s, (height as f64 - vh * s) / 2.0 - vy * s);
    let map = |p: P| (p.0 * s + ox, p.1 * s + oy);
    let mut acc = vec![[0.0f64; 4]; w * h];
    let mut paint = |coverage: Vec<u8>, c: [u8; 3]| {
        for (px, k) in acc.iter_mut().zip(coverage) {
            let k = k as f64 / 255.0;
            for (ch, &v) in c.iter().enumerate() {
                px[ch] = v as f64 * k + px[ch] * (1.0 - k);
            }
            px[3] = k + px[3] * (1.0 - k);
        }
    };
    for (style, segments) in &icon.paths {
        let lines = flatten(segments, s, &map);
        if let Some(c) = style.fill {
            let polys: Vec<Vec<P>> = lines.iter().filter(|l| l.0.len() > 2).map(|l| l.0.clone()).collect();
            paint(fill_polygons(&polys, w, h), c);
        }
        if let (Some(c), true) = (style.stroke, style.width > 0.0) {
            paint(fill_polygons(&stroke(&lines, style.width * s / 2.0, style), w, h), c);
        }
    }
    acc.iter()
        .map(|p| {
            let a = p[3];
            let un = |v: f64| if a > 0.0 { (v / a).round().clamp(0.0, 255.0) as u8 } else { 0 };
            [un(p[0]), un(p[1]), un(p[2]), (a * 255.0).round() as u8]
        })
        .collect()
}

#[cfg(test)]
#[path = "svg_tests.rs"]
mod tests;
