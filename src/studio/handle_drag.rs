//! Dragging a handle (`handles.rs`): from where the mouse went down to
//! where it is now, the new `at`, `turn` or `size` of every selected object,
//! as the words of its line. The studio writes them through the same path
//! as a typed edit (`Doc::set_many`), all under one merge key, so a whole
//! drag is one undo step.
//!
//! - Move along an axis: the point of the axis nearest the mouse's ray;
//!   in a plane: where the ray meets the plane. With snapping, world moves
//!   land on the grid of the move step; local ones move by whole steps.
//! - Rotate: the turn of the mouse around the pivot on the view, about the
//!   ring's axis (the world's, or the object's own when local), then read
//!   back as the scene file's `turn` (Y, then X, then Z, in degrees).
//! - Scale: the mouse's travel along the axis on the view over the axis's
//!   length; the centre dot scales all three by the mouse's travel right and up.

use super::handles::{Frame, Handles, Part, AXIS};
use lumel::math::{Mat4, Vec3};

/// Snapping: on or off (Ctrl held flips it for a drag), and the step of each tool.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub on: bool,
    /// Metres, degrees, and size units.
    pub moves: f32,
    pub turns: f32,
    pub sizes: f32,
}

impl Default for Snap {
    fn default() -> Snap {
        Snap { on: false, moves: 0.25, turns: 15.0, sizes: 0.1 }
    }
}

/// One selected object's place, turn and size when the drag began.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub name: String,
    pub at: Vec3,
    /// Degrees, as the file writes them.
    pub turn: Vec3,
    pub size: Vec3,
}

/// A handle drag under way.
#[derive(Clone, Debug)]
pub struct HandleDrag {
    pub part: Part,
    /// The handles when it began (their pivot and axes stay put during the drag).
    pub handles: Handles,
    /// The mouse when it began (UI pixels from the view's corner).
    pub from: [f32; 2],
    pub objects: Vec<Start>,
    /// Axes are the objects' own (local) rather than the world's.
    pub local: bool,
}

impl HandleDrag {
    /// Each object's changed line (keyword and words) with the mouse at `to`; `step` snaps when given.
    pub fn lines(&self, frame: &Frame, to: [f32; 2], step: Option<f32>) -> Vec<(String, &'static str, String)> {
        let h = &self.handles;
        let mut out = Vec::new();
        match self.part {
            Part::Axis(_) | Part::Plane(_) => {
                let Some(by) = self.moved(frame, to) else { return out };
                for o in &self.objects {
                    let mut at = o.at + by;
                    if let Some(step) = step {
                        at = match self.local {
                            false => self.grid(o.at, at, step),
                            true => o.at + self.whole_steps(by, step),
                        };
                    }
                    out.push((o.name.clone(), "at", words(at, 1000.0)));
                }
            }
            Part::Ring(k) => {
                let Some(centre) = frame.screen(h.pivot) else { return out };
                let angle = |p: [f32; 2]| (p[1] - centre[1]).atan2(p[0] - centre[0]);
                let mut turned = angle(to) - angle(self.from);
                if turned > std::f32::consts::PI {
                    turned -= std::f32::consts::TAU;
                } else if turned < -std::f32::consts::PI {
                    turned += std::f32::consts::TAU;
                }
                // On the view (y down) a turn toward +angle is clockwise: about an axis
                // pointing at the camera that is a negative turn.
                let toward = match frame.camera.parallel() {
                    Some(f) => -f,
                    None => frame.camera.position - h.pivot,
                };
                let sign = if h.axes[k].dot(toward) > 0.0 { -1.0 } else { 1.0 };
                let mut degrees = (turned * sign).to_degrees();
                if let Some(step) = step {
                    degrees = (degrees / step).round() * step;
                }
                for o in &self.objects {
                    let now = turn_matrix(o.turn);
                    let unit = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)][k];
                    let turned = match self.local {
                        true => now * about(unit, degrees.to_radians()),
                        false => about(h.axes[k], degrees.to_radians()) * now,
                    };
                    out.push((o.name.clone(), "turn", words(turn_of(&turned), 100.0)));
                }
            }
            Part::Scale(_) | Part::ScaleAll => {
                let factor = self.factor(frame, to);
                for o in &self.objects {
                    let mut size = o.size;
                    let grow = |v: f32| {
                        let v = v * factor;
                        let v = step.map_or(v, |s| (v / s).round() * s);
                        v.max(0.01)
                    };
                    match self.part {
                        Part::Scale(0) => size.x = grow(size.x),
                        Part::Scale(1) => size.y = grow(size.y),
                        Part::Scale(_) => size.z = grow(size.z),
                        _ => size = Vec3::new(grow(size.x), grow(size.y), grow(size.z)),
                    }
                    out.push((o.name.clone(), "size", words(size, 1000.0)));
                }
            }
        }
        out
    }

    /// How far the pivot moved: along the axis, or in the plane (world metres).
    fn moved(&self, frame: &Frame, to: [f32; 2]) -> Option<Vec3> {
        let h = &self.handles;
        match self.part {
            Part::Axis(k) => {
                let (a, b) = (
                    axis_param(h.pivot, h.axes[k], frame.ray(self.from))?,
                    axis_param(h.pivot, h.axes[k], frame.ray(to))?,
                );
                Some(h.axes[k] * (b - a))
            }
            Part::Plane(k) => {
                let (a, b) = (
                    plane_point(h.pivot, h.axes[k], frame.ray(self.from))?,
                    plane_point(h.pivot, h.axes[k], frame.ray(to))?,
                );
                Some(b - a)
            }
            _ => None,
        }
    }

    /// `to` with each world axis the drag moved along landed on the `step` grid.
    fn grid(&self, from: Vec3, to: Vec3, step: f32) -> Vec3 {
        let on = |v: f32| (v / step).round() * step;
        let moves = |k: usize| match self.part {
            Part::Axis(a) => a == k,
            Part::Plane(n) => n != k,
            _ => false,
        };
        Vec3::new(
            if moves(0) { on(to.x) } else { from.x },
            if moves(1) { on(to.y) } else { from.y },
            if moves(2) { on(to.z) } else { from.z },
        )
    }

    /// `by` measured along the handles' axes, each rounded to whole steps.
    fn whole_steps(&self, by: Vec3, step: f32) -> Vec3 {
        let axes = self.handles.axes;
        axes.iter().fold(Vec3::ZERO, |sum, a| sum + *a * ((by.dot(*a) / step).round() * step))
    }

    /// The size factor: travel along the axis on the view (or right and up for all) over an axis's length.
    fn factor(&self, frame: &Frame, to: [f32; 2]) -> f32 {
        let (dx, dy) = (to[0] - self.from[0], to[1] - self.from[1]);
        let travel = match self.part {
            Part::Scale(k) => {
                let h = &self.handles;
                let (Some(a), Some(b)) = (frame.screen(h.pivot), frame.screen(h.pivot + h.axes[k] * h.metres)) else {
                    return 1.0;
                };
                let (ax, ay) = (b[0] - a[0], b[1] - a[1]);
                let long = (ax * ax + ay * ay).sqrt();
                if long < 4.0 {
                    return 1.0;
                }
                (dx * ax + dy * ay) / long
            }
            _ => (dx - dy) / 2.0,
        };
        (1.0 + travel / AXIS).max(0.01)
    }
}

/// The parameter along the line through `origin` in unit direction `dir` nearest the ray `(from, ray)`.
pub fn axis_param(origin: Vec3, dir: Vec3, (from, ray): (Vec3, Vec3)) -> Option<f32> {
    let b = dir.dot(ray);
    let denom = 1.0 - b * b;
    if denom < 1e-4 {
        return None; // the axis points along the ray
    }
    let w = origin - from;
    Some((b * ray.dot(w) - dir.dot(w)) / denom)
}

/// Where the ray `(from, ray)` meets the plane through `origin` with unit `normal`.
pub fn plane_point(origin: Vec3, normal: Vec3, (from, ray): (Vec3, Vec3)) -> Option<Vec3> {
    let d = ray.dot(normal);
    if d.abs() < 1e-3 {
        return None; // the plane is edge-on
    }
    let t = (origin - from).dot(normal) / d;
    (t > 0.0).then(|| from + ray * t)
}

/// A turn in degrees (the file's X Y Z) as a matrix, as objects are turned: Y, then X, then Z.
pub fn turn_matrix(deg: Vec3) -> Mat4 {
    Mat4::rotation_y(deg.y.to_radians()) * Mat4::rotation_x(deg.x.to_radians()) * Mat4::rotation_z(deg.z.to_radians())
}

/// The file's turn (degrees) that makes the matrix `m` (its rotation part).
pub fn turn_of(m: &Mat4) -> Vec3 {
    let m = &m.m;
    let x = (-m[1][2]).clamp(-1.0, 1.0).asin();
    let (y, z) = if x.cos().abs() > 1e-4 {
        (m[0][2].atan2(m[2][2]), m[1][0].atan2(m[1][1]))
    } else {
        ((-m[2][0]).atan2(m[0][0]), 0.0)
    };
    Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees())
}

/// A turn of `angle` radians about unit `axis` (right-handed).
pub fn about(axis: Vec3, angle: f32) -> Mat4 {
    let (s, c) = angle.sin_cos();
    let (x, y, z) = (axis.x, axis.y, axis.z);
    let t = 1.0 - c;
    Mat4 {
        m: [
            [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

/// The three axes of turn `deg` (the object's own x, y and z in the world).
pub fn local_axes(deg: Vec3) -> [Vec3; 3] {
    let m = turn_matrix(deg);
    [0, 1, 2].map(|k| Vec3::new(m.m[0][k], m.m[1][k], m.m[2][k]).normalize())
}

/// Three numbers as a scene line writes them, rounded to 1/`places` (no "-0").
pub fn words(v: Vec3, places: f32) -> String {
    let w = |n: f32| {
        let r = (n * places).round() / places;
        format!("{}", if r == 0.0 { 0.0 } else { r })
    };
    format!("{} {} {}", w(v.x), w(v.y), w(v.z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::handles::{Handles, Tool};
    use lumel::camera::Camera;

    fn frame() -> Frame {
        Frame { camera: Camera::new(Vec3::new(0.0, 0.0, 10.0)), rect: [0, 0, 800, 600], scale: 1.0 }
    }

    fn drag(part: Part, tool: Tool, local: bool, turn: Vec3) -> HandleDrag {
        let f = frame();
        let axes =
            if local { local_axes(turn) } else { [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)] };
        let handles = Handles::new(&f, Vec3::ZERO, axes, tool).unwrap();
        let start = Start { name: "box".into(), at: Vec3::ZERO, turn, size: Vec3::ONE };
        HandleDrag { part, handles, from: [400.0, 300.0], objects: vec![start], local }
    }

    #[test]
    fn moving_follows_the_mouse_and_snaps_to_the_grid() {
        let f = frame();
        let d = drag(Part::Axis(0), Tool::Move, false, Vec3::ZERO);
        let ppm = f.pixels_per_metre(Vec3::ZERO).unwrap();
        let line = &d.lines(&f, [400.0 + ppm * 1.3, 300.0], None)[0];
        assert_eq!((line.1, line.2.as_str()), ("at", "1.3 0 0"));
        let off = &d.lines(&f, [400.0 + ppm * 1.3, 340.0], None)[0].2;
        assert!(off.starts_with("1.2") && off.ends_with(" 0 0"), "only along x: {off}");
        assert_eq!(d.lines(&f, [400.0 + ppm * 1.3, 300.0], Some(0.25))[0].2, "1.25 0 0");
        let d = drag(Part::Plane(2), Tool::Move, false, Vec3::ZERO);
        assert_eq!(d.lines(&f, [400.0 + ppm, 300.0 - ppm * 2.0], None)[0].2, "1 2 0");
        // Straight down the z axis: it can't be dragged, so nothing changes.
        assert!(drag(Part::Axis(2), Tool::Move, false, Vec3::ZERO).lines(&f, [500.0, 300.0], None).is_empty());
    }

    #[test]
    fn turns_read_back_and_rings_turn_the_right_way() {
        for t in [Vec3::new(10.0, 20.0, 30.0), Vec3::new(-45.0, 170.0, 5.0), Vec3::new(0.0, -90.0, 0.0)] {
            let back = turn_of(&turn_matrix(t));
            assert!((back - t).length() < 0.01, "{t:?} came back {back:?}");
        }
        let f = frame();
        // Seen from +z, a quarter turn of the mouse anticlockwise on the screen is +90 about z.
        let d = drag(Part::Ring(2), Tool::Rotate, false, Vec3::ZERO);
        assert_eq!(d.lines(&f, [400.0, 300.0 - 1.0], None).len(), 1);
        let from = HandleDrag { from: [500.0, 300.0], ..d };
        assert_eq!(from.lines(&f, [400.0, 200.0], None)[0].2, "0 0 90");
        assert_eq!(from.lines(&f, [400.0, 200.0], Some(15.0))[0].2, "0 0 90");
        assert_eq!(from.lines(&f, [500.0, 290.0], Some(15.0))[0].2, "0 0 0", "under a step: snapped to none");
        // Local: a box turned 90 about y, turned about its own x, stays at y 90.
        let d = drag(Part::Ring(0), Tool::Rotate, true, Vec3::new(0.0, 90.0, 0.0));
        let line = &HandleDrag { from: [500.0, 300.0], ..d }.lines(&f, [400.0, 200.0], Some(15.0))[0];
        assert_eq!(line.2.split(' ').nth(1), Some("90"), "{}", line.2);
    }

    #[test]
    fn scaling_grows_with_the_mouse_and_never_below_a_centimetre() {
        let f = frame();
        let d = drag(Part::Scale(0), Tool::Scale, false, Vec3::ZERO);
        assert_eq!(d.lines(&f, [400.0 + AXIS, 300.0], None)[0].2, "2 1 1");
        assert_eq!(d.lines(&f, [0.0, 300.0], None)[0].2, "0.01 1 1");
        let d = drag(Part::ScaleAll, Tool::Scale, false, Vec3::ZERO);
        assert_eq!(d.lines(&f, [400.0 + AXIS, 300.0 - AXIS], Some(0.1))[0].2, "2 2 2");
    }
}
