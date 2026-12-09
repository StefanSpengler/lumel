//! Camera paths: a scene's `path NAME` blocks of `point X Y Z [ROLL]` lines
//! (above the objects), and [`Path`], the curve a camera rides through them.
//! The curve is a centripetal Catmull-Rom spline through every point (alpha
//! 0.5: no cusps and no loops inside a span, Yuksel, Schaefer and Keyser
//! 2011), its ends carried on straight past the first and last points. A
//! table of its length, built once per path, turns metres along it into a
//! place on it, so a camera at `path-at 10` is 10 m from the start however
//! the points are spaced. Roll (degrees in the file) eases from point to
//! point the same way. Same points, same bits: no clock, no randomness.

use super::values::{bad, number, Bad};
use super::write::number as number_text;
use super::{Notes, Placed};
use crate::math::Vec3;

/// One `path NAME` block, as written.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFilePath {
    pub name: String,
    pub line: usize,
    pub notes: Notes,
    pub points: Vec<Placed<PathPoint>>,
}

/// A `point X Y Z [ROLL]` line: where, and the roll in degrees if written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPoint {
    pub at: Vec3,
    pub roll: Option<f32>,
}

/// Who moves a camera along its path (`path-follow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathFollow {
    /// Its `path-at` stays where `set`, tracks and scripts put it.
    None,
    /// `path-speed` metres a second.
    Speed,
    /// The place nearest what it looks at.
    Nearest,
}

impl PathFollow {
    pub const ALL: [PathFollow; 3] = [PathFollow::None, PathFollow::Speed, PathFollow::Nearest];
    /// The words, in [`PathFollow::ALL`] order.
    pub const WORDS: [&'static str; 3] = ["none", "speed", "nearest"];

    pub fn name(self) -> &'static str {
        PathFollow::WORDS[self as usize]
    }

    pub fn from_name(word: &str) -> Option<PathFollow> {
        PathFollow::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(word))
    }
}

/// The farthest a point may be from the origin on each axis, metres.
const MAX_METRES: f32 = 100_000.0;

impl PathPoint {
    /// The words after `point`.
    pub fn read(args: &[&str]) -> Result<PathPoint, Bad> {
        let usage = || bad("syntax", "this point line doesn't read", "write it as point X Y Z [ROLL]");
        let metres = |s: &str| {
            number(s).and_then(|v| {
                super::values::limit(v, v.abs() <= MAX_METRES, "a point", "from -100000 to 100000 metres")
            })
        };
        let (xyz, roll) = match args {
            [x, y, z] => ([x, y, z], None),
            [x, y, z, r] => ([x, y, z], Some(*r)),
            _ => return Err(usage()),
        };
        let at = Vec3::new(metres(xyz[0])?, metres(xyz[1])?, metres(xyz[2])?);
        let roll = match roll {
            Some(r) => Some(number(r).and_then(|v| {
                super::values::limit(v, v.abs() <= 360.0, "a point's roll", "from -360 to 360 degrees")
            })?),
            None => None,
        };
        Ok(PathPoint { at, roll })
    }

    /// The line as a saved scene writes it.
    pub fn text(&self) -> String {
        let a = self.at;
        let roll = self.roll.map_or(String::new(), |r| format!(" {}", number_text(r)));
        format!("point {} {} {}{roll}", number_text(a.x), number_text(a.y), number_text(a.z))
    }
}

/// Steps of the length table per span: enough that metres along it are
/// within millimetres on spans tens of metres long.
const SAMPLES: usize = 32;

/// A path ready to ride: its points and its length table.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub name: String,
    points: Vec<Vec3>,
    /// Radians at each point.
    rolls: Vec<f32>,
    /// Metres from the start at each table step (`SAMPLES` a span, and the end).
    lengths: Vec<f32>,
    /// The curve at each table step.
    places: Vec<Vec3>,
}

impl Path {
    /// The curve through `points` (at least one).
    pub fn new(name: &str, points: &[PathPoint]) -> Path {
        let rolls = points.iter().map(|p| super::tuning::radians(p.roll.unwrap_or(0.0))).collect();
        let points: Vec<Vec3> = points.iter().map(|p| p.at).collect();
        let mut path = Path { name: name.to_string(), points, rolls, lengths: vec![0.0], places: Vec::new() };
        let spans = path.spans();
        path.places.push(path.curve(0, 0.0));
        for k in 1..=spans * SAMPLES {
            let p = path.curve((k - 1) / SAMPLES, (((k - 1) % SAMPLES) + 1) as f32 / SAMPLES as f32);
            let last = path.lengths[k - 1] + (p - path.places[k - 1]).length();
            path.lengths.push(last);
            path.places.push(p);
        }
        path
    }

    fn spans(&self) -> usize {
        self.points.len().saturating_sub(1)
    }

    /// Its length in metres.
    pub fn length(&self) -> f32 {
        *self.lengths.last().unwrap_or(&0.0)
    }

    /// Point `i`, the ends carried on straight (a mirror of their neighbour).
    fn point(&self, i: isize) -> Vec3 {
        let last = self.points.len() as isize - 1;
        match i {
            i if i < 0 && last > 0 => self.points[0] * 2.0 - self.points[1],
            i if i > last && last > 0 => self.points[last as usize] * 2.0 - self.points[last as usize - 1],
            i => self.points[i.clamp(0, last.max(0)) as usize],
        }
    }

    /// The curve `u` (0 to 1) of the way through span `s` (from point s to s + 1).
    fn curve(&self, s: usize, u: f32) -> Vec3 {
        if self.spans() == 0 {
            return self.points[0];
        }
        let s = s as isize;
        let p = [self.point(s - 1), self.point(s), self.point(s + 1), self.point(s + 2)];
        // Knots spaced by the square root of each chord (centripetal); a tiny
        // floor keeps two points in one place from dividing by zero.
        let gap = |a: Vec3, b: Vec3| (a - b).length().sqrt().max(1e-4);
        let t1 = gap(p[0], p[1]);
        let t2 = t1 + gap(p[1], p[2]);
        let t3 = t2 + gap(p[2], p[3]);
        let t = t1 + (t2 - t1) * u;
        let mix = |a: Vec3, b: Vec3, lo: f32, hi: f32| a * ((hi - t) / (hi - lo)) + b * ((t - lo) / (hi - lo));
        let a1 = mix(p[0], p[1], 0.0, t1);
        let a2 = mix(p[1], p[2], t1, t2);
        let a3 = mix(p[2], p[3], t2, t3);
        let b1 = mix(a1, a2, 0.0, t2);
        let b2 = mix(a2, a3, t1, t3);
        mix(b1, b2, t1, t2)
    }

    /// The table step at or before `metres` along, and how far on to the next (0 to 1).
    fn step_at(&self, metres: f32) -> (usize, f32) {
        let m = metres.clamp(0.0, self.length());
        let k = self.lengths.partition_point(|&l| l <= m).saturating_sub(1).min(self.lengths.len().saturating_sub(2));
        let span = self.lengths.get(k + 1).map_or(0.0, |next| next - self.lengths[k]);
        (k, if span > 0.0 { ((m - self.lengths[k]) / span).clamp(0.0, 1.0) } else { 0.0 })
    }

    /// Where it is `metres` from the start (kept within 0 and its length), and its roll there in radians.
    pub fn at(&self, metres: f32) -> (Vec3, f32) {
        if self.spans() == 0 {
            return (self.points[0], self.rolls[0]);
        }
        let (k, f) = self.step_at(metres);
        let (s, u) = (k / SAMPLES, ((k % SAMPLES) as f32 + f) / SAMPLES as f32);
        let (s, u) = if s >= self.spans() { (self.spans() - 1, 1.0) } else { (s, u) };
        // Smoothstep between the two points' rolls: no kink where spans meet.
        let e = u * u * (3.0 - 2.0 * u);
        (self.curve(s, u), self.rolls[s] + (self.rolls[s + 1] - self.rolls[s]) * e)
    }

    /// The metres along it of its place nearest `to`: the nearest table
    /// step, then the nearest point on the straight pieces either side.
    pub fn nearest(&self, to: Vec3) -> f32 {
        let distance = |p: Vec3| (p - to).dot(p - to);
        let best =
            (0..self.places.len())
                .fold(0, |b, k| if distance(self.places[k]) < distance(self.places[b]) { k } else { b });
        let mut found = (distance(self.places[best]), self.lengths[best]);
        for k in [best.wrapping_sub(1), best] {
            let (Some(&a), Some(&b)) = (self.places.get(k), self.places.get(k.wrapping_add(1))) else { continue };
            let d = b - a;
            let f = if d.dot(d) > 0.0 { ((to - a).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
            let here = distance(a + d * f);
            if here < found.0 {
                found = (here, self.lengths[k] + (self.lengths[k + 1] - self.lengths[k]) * f);
            }
        }
        found.1
    }
}

/// The checks on paths: a one-word name each, no two the same, at least two points.
pub(super) fn problems(paths: &[SceneFilePath]) -> Vec<(usize, Bad)> {
    let mut found = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        if let Some(first) = paths[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&p.name)) {
            let what = format!("two paths are called '{}' (the other is on line {})", p.name, first.line);
            found.push((p.line, bad("duplicate_name", what, "rename one")));
        }
        if p.points.len() < 2 {
            let what = format!("path '{}' has {} point lines; a path needs two or more", p.name, p.points.len());
            found.push((p.line, bad("syntax", what, "add point X Y Z lines under it")));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(points: &[[f32; 3]]) -> Path {
        let points: Vec<PathPoint> =
            points.iter().map(|&[x, y, z]| PathPoint { at: Vec3::new(x, y, z), roll: None }).collect();
        Path::new("p", &points)
    }

    #[test]
    fn metres_along_a_path_are_metres_and_it_passes_every_point() {
        let straight = path(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        assert!((straight.length() - 10.0).abs() < 1e-4);
        assert!((straight.at(2.5).0 - Vec3::new(2.5, 0.0, 0.0)).length() < 1e-4, "{:?}", straight.at(2.5));
        assert_eq!(straight.at(-5.0).0, Vec3::ZERO, "kept at its ends");
        // Unevenly spaced points: still metres, and through each point.
        let bent = path(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [10.0, 0.0, 5.0], [12.0, 0.0, 5.0]]);
        let quarter = bent.at(bent.length() * 0.25).0;
        let half = bent.at(bent.length() * 0.5).0;
        let step = |a: Vec3, b: Vec3| (a - b).length();
        assert!(step(Vec3::ZERO, quarter) > 0.2 * bent.length() && step(quarter, half) < 0.26 * bent.length());
        for (k, p) in [[1.0, 0.0, 0.0], [10.0, 0.0, 5.0]].iter().enumerate() {
            let at = bent.lengths[(k + 1) * SAMPLES];
            assert!(step(bent.at(at).0, Vec3::new(p[0], p[1], p[2])) < 1e-3, "through point {}", k + 1);
        }
        // Centripetal: a sharp turn between close points makes no loop (x never goes back past the corner).
        let sharp = path(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.1, 0.0, 0.0], [5.1, 0.0, 5.0]]);
        let most = (0..=200).map(|i| sharp.at(sharp.length() * i as f32 / 200.0).0.x).fold(f32::MIN, f32::max);
        assert!(most < 5.4, "no overshoot loop: {most}");
    }

    #[test]
    fn nearest_finds_the_metres_closest_to_a_point_and_roll_eases() {
        let straight = path(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0]]);
        assert!((straight.nearest(Vec3::new(7.3, 4.0, 0.0)) - 7.3).abs() < 1e-3);
        assert_eq!(straight.nearest(Vec3::new(-3.0, 0.0, 0.0)), 0.0);
        let rolled = Path::new(
            "r",
            &[
                PathPoint { at: Vec3::ZERO, roll: Some(0.0) },
                PathPoint { at: Vec3::new(10.0, 0.0, 0.0), roll: Some(90.0) },
            ],
        );
        let quarter_turn = crate::scene_file::tuning::radians(90.0);
        assert!((rolled.at(5.0).1 - 45f32.to_radians()).abs() < 1e-3 && rolled.at(10.0).1 == quarter_turn);
        let p = PathPoint::read(&["1", "2.5", "-3", "15"]).unwrap();
        assert_eq!(p.text(), "point 1 2.5 -3 15");
        assert_eq!(PathPoint::read(&["1", "2"]).unwrap_err().0, "syntax");
        assert_eq!(PathPoint::read(&["1", "2", "3", "400"]).unwrap_err().0, "out_of_range");
    }
}
