//! The move, rotate and scale handles on the selected object: their shapes
//! on the view and which part is under the mouse. No editing here (that is
//! `handle_drag.rs`), and no drawing: the shapes go to the UI as lines
//! (`handle_marks.rs`), so both renderers draw them alike.
//!
//! Every size is in UI pixels and the handles keep it at any distance: the
//! world length of an axis is its pixel length over the pixels a metre
//! covers at the pivot. Move: three axes ending in tapered tips, and three
//! squares for moving in a plane. Rotate: a ring around each axis; only
//! the half toward the camera is picked. Scale: three axes ending in dots,
//! and a dot at the centre for all three at once.

use super::look::aspect;
use lumel::camera::Camera;
use lumel::math::{Vec3, Vec4};

/// UI pixels: an axis, a ring's radius, and how close the mouse must come to pick a part.
pub const AXIS: f32 = 110.0;
pub const RING: f32 = 96.0;
const NEAR: f32 = 8.0;
/// A plane square spans this share of an axis: in the corner between its two arms.
const PLANE: [f32; 2] = [0.06, 0.24];
/// Segments drawn per ring.
const RING_STEPS: usize = 64;

/// Which handles show (W, E, R).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    Rotate,
    Scale,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Move => "move",
            Tool::Rotate => "rotate",
            Tool::Scale => "scale",
        }
    }

    pub fn from_name(name: &str) -> Option<Tool> {
        [Tool::Move, Tool::Rotate, Tool::Scale].into_iter().find(|t| t.name() == name)
    }
}

/// A part of the handles: an axis (0 x, 1 y, 2 z), the plane square across
/// an axis (the plane of the other two), a ring, a scale axis, or the scale centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Axis(usize),
    Plane(usize),
    Ring(usize),
    Scale(usize),
    ScaleAll,
}

/// The view the handles are drawn in: its camera and its box (picture pixels), and the UI scale.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub camera: Camera,
    pub rect: [i32; 4],
    pub scale: f32,
}

impl Frame {
    /// Where `p` is on the view, in UI pixels from its corner; `None` behind the near plane.
    pub fn screen(&self, p: Vec3) -> Option<[f32; 2]> {
        let c = &self.camera;
        if (p - c.position).dot(c.forward()) < c.near + 0.01 {
            return None;
        }
        let clip = (c.projection(aspect(self.rect)) * c.view()).transform(Vec4::point(p));
        let (w, h) = ((self.rect[2] - self.rect[0]) as f32, (self.rect[3] - self.rect[1]) as f32);
        Some([(clip.x / clip.w + 1.0) * 0.5 * w / self.scale, (1.0 - clip.y / clip.w) * 0.5 * h / self.scale])
    }

    /// The ray under UI pixel `at` (from the view's corner): its start and unit direction.
    pub fn ray(&self, at: [f32; 2]) -> (Vec3, Vec3) {
        let (w, h) = ((self.rect[2] - self.rect[0]).max(1) as f32, (self.rect[3] - self.rect[1]).max(1) as f32);
        let ndc = [at[0] * self.scale / w * 2.0 - 1.0, 1.0 - at[1] * self.scale / h * 2.0];
        self.camera.ray(aspect(self.rect), ndc[0], ndc[1])
    }

    /// UI pixels a metre covers at `p` (across the view), if `p` shows.
    pub fn pixels_per_metre(&self, p: Vec3) -> Option<f32> {
        let a = self.screen(p)?;
        let b = self.screen(p + self.camera.up())?;
        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        (d > 1e-4).then_some(d)
    }
}

/// The handles of one object: where they sit, their three axes and the tool.
#[derive(Clone, Copy, Debug)]
pub struct Handles {
    pub pivot: Vec3,
    /// Unit axes (world, or the object's own when local).
    pub axes: [Vec3; 3],
    pub tool: Tool,
    /// Metres an axis is long here (its pixel length at the pivot).
    pub metres: f32,
}

impl Handles {
    /// The handles at `pivot` in `frame`, or `None` when the pivot is behind the camera.
    pub fn new(frame: &Frame, pivot: Vec3, axes: [Vec3; 3], tool: Tool) -> Option<Handles> {
        let ppm = frame.pixels_per_metre(pivot)?;
        Some(Handles { pivot, axes, tool, metres: AXIS / ppm })
    }
}

/// One straight piece of the handles on the view (UI pixels): the part it
/// belongs to, and whether it is on the far side of a ring (drawn dimmer, never picked).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub width: f32,
    pub part: Part,
    pub back: bool,
}

/// The pieces of `h` as `frame` shows them, in drawing order.
pub fn segments(h: &Handles, frame: &Frame) -> Vec<Seg> {
    let mut out = Vec::new();
    let at = |p: Vec3| frame.screen(p);
    let piece = |a: Vec3, b: Vec3, width: f32, part: Part, back: bool, out: &mut Vec<Seg>| {
        if let (Some(a), Some(b)) = (at(a), at(b)) {
            out.push(Seg { a, b, width, part, back });
        }
    };
    let m = h.metres;
    match h.tool {
        Tool::Move => {
            for k in 0..3 {
                let (u, v) = (h.axes[(k + 1) % 3], h.axes[(k + 2) % 3]);
                let corner = |s: f32, t: f32| h.pivot + u * (s * m) + v * (t * m);
                let [lo, hi] = PLANE;
                let square = [corner(lo, lo), corner(hi, lo), corner(hi, hi), corner(lo, hi)];
                for i in 0..4 {
                    piece(square[i], square[(i + 1) % 4], 2.0, Part::Plane(k), false, &mut out);
                }
            }
            for k in 0..3 {
                let tip = h.pivot + h.axes[k] * m;
                piece(h.pivot, h.pivot + h.axes[k] * (m * 0.78), 2.5, Part::Axis(k), false, &mut out);
                // A tapered tip about 15 px wide: short pieces, each narrower toward the end.
                for (i, width) in [15.0, 12.0, 8.0, 4.0].into_iter().enumerate() {
                    let from = h.pivot + h.axes[k] * (m * (0.78 + 0.055 * i as f32));
                    let to = if i == 3 { tip } else { h.pivot + h.axes[k] * (m * (0.835 + 0.055 * i as f32)) };
                    piece(from, to, width, Part::Axis(k), false, &mut out);
                }
            }
        }
        Tool::Rotate => {
            let r = m * RING / AXIS;
            let toward = match frame.camera.parallel() {
                Some(f) => -f,
                None => (frame.camera.position - h.pivot).normalize(),
            };
            for k in 0..3 {
                let (u, v) = (h.axes[(k + 1) % 3], h.axes[(k + 2) % 3]);
                let point = |i: usize| {
                    let t = i as f32 / RING_STEPS as f32 * std::f32::consts::TAU;
                    u * (t.cos() * r) + v * (t.sin() * r)
                };
                for i in 0..RING_STEPS {
                    let (a, b) = (point(i), point(i + 1));
                    let back = (a + b).dot(toward) < 0.0;
                    piece(h.pivot + a, h.pivot + b, if back { 1.5 } else { 2.5 }, Part::Ring(k), back, &mut out);
                }
            }
        }
        Tool::Scale => {
            for k in 0..3 {
                let tip = h.pivot + h.axes[k] * m;
                piece(h.pivot, tip, 2.5, Part::Scale(k), false, &mut out);
                piece(tip, tip, 14.0, Part::Scale(k), false, &mut out);
            }
            piece(h.pivot, h.pivot, 16.0, Part::ScaleAll, false, &mut out);
        }
    }
    out
}

/// The part under UI pixel `at`: a plane square the mouse is inside, else
/// the nearest piece within reach (far ring halves never).
pub fn pick(segs: &[Seg], at: [f32; 2]) -> Option<Part> {
    for k in 0..3 {
        let square: Vec<[f32; 2]> = segs.iter().filter(|s| s.part == Part::Plane(k)).map(|s| s.a).collect();
        if square.len() == 4 && inside(&square, at) {
            return Some(Part::Plane(k));
        }
    }
    let mut best: Option<(f32, Part)> = None;
    for s in segs.iter().filter(|s| !s.back && !matches!(s.part, Part::Plane(_))) {
        let d = distance(s.a, s.b, at) - s.width / 2.0;
        // The centre dot wins over the axes that start under it.
        let d = if s.part == Part::ScaleAll { d - 2.0 } else { d };
        if d <= NEAR && best.map_or(true, |(b, _)| d < b) {
            best = Some((d, s.part));
        }
    }
    best.map(|(_, p)| p)
}

/// Distance from `p` to the piece from `a` to `b`.
fn distance(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let long = dx * dx + dy * dy;
    let t = if long < 1e-6 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / long).clamp(0.0, 1.0) };
    ((a[0] + dx * t - p[0]).powi(2) + (a[1] + dy * t - p[1]).powi(2)).sqrt()
}

/// Whether `p` is inside the convex outline `poly` (either winding).
fn inside(poly: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    sign != 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn frame() -> Frame {
        let camera = Camera::new(Vec3::new(0.0, 0.0, 10.0));
        Frame { camera, rect: [0, 0, 800, 600], scale: 1.0 }
    }

    const WORLD: [Vec3; 3] = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];

    #[test]
    fn handles_keep_their_pixel_size_at_any_distance() {
        let f = frame();
        for z in [5.0, 0.0, -40.0] {
            let h = Handles::new(&f, Vec3::new(0.0, 0.0, z), WORLD, Tool::Move).unwrap();
            let x =
                segments(&h, &f).into_iter().filter(|s| s.part == Part::Axis(0)).map(|s| s.b[0]).fold(0.0, f32::max);
            assert!((x - 400.0 - AXIS).abs() < 0.5, "at z {z} the x axis ends {x}");
        }
        assert!(Handles::new(&f, Vec3::new(0.0, 0.0, 20.0), WORLD, Tool::Move).is_none(), "behind the camera");
    }

    #[test]
    fn the_mouse_picks_axes_planes_rings_and_the_scale_centre() {
        let f = frame();
        let h = Handles::new(&f, Vec3::ZERO, WORLD, Tool::Move).unwrap();
        let segs = segments(&h, &f);
        assert_eq!(pick(&segs, [400.0 + 60.0, 302.0]), Some(Part::Axis(0)));
        assert_eq!(pick(&segs, [401.0, 300.0 - 70.0]), Some(Part::Axis(1)));
        // The x-y square sits up and right of the pivot (the plane across z).
        assert_eq!(pick(&segs, [400.0 + 14.0, 300.0 - 14.0]), Some(Part::Plane(2)));
        assert_eq!(pick(&segs, [400.0 - 60.0, 300.0 + 60.0]), None, "nothing there");
        let h = Handles { tool: Tool::Rotate, ..h };
        let segs = segments(&h, &f);
        // Seen down z, the z ring is a circle round the pivot; x and y rings are edge-on lines.
        assert_eq!(
            pick(
                &segs,
                [400.0 + RING * std::f32::consts::FRAC_1_SQRT_2, 300.0 + RING * std::f32::consts::FRAC_1_SQRT_2]
            ),
            Some(Part::Ring(2))
        );
        let h = Handles { tool: Tool::Scale, ..h };
        let segs = segments(&h, &f);
        assert_eq!(pick(&segs, [402.0, 300.0]), Some(Part::ScaleAll));
        assert_eq!(pick(&segs, [400.0 + AXIS, 301.0]), Some(Part::Scale(0)));
    }

    #[test]
    fn points_inside_a_square_either_way_round() {
        let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(inside(&sq, [5.0, 5.0]));
        assert!(!inside(&sq, [15.0, 5.0]));
        let back: Vec<[f32; 2]> = sq.iter().rev().copied().collect();
        assert!(inside(&back, [5.0, 5.0]));
    }
}
