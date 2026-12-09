//! The boxes overlay: each object's world box as a wireframe in the object's
//! debug color, with the object's index on a label at the box centre. It
//! draws on the finished 8-bit picture after `post` and ignores depth, so
//! boxes behind other objects show too, like an x-ray. The index is the one
//! `inspect` reports, which ties a picture to the numbers. [`boxes`] works out
//! the lines and labels; the CPU draws them with a `Canvas`, the GPU renderer
//! with its own quads. The scene's marks (what scripts drew this step) go the
//! same way through [`marks`], drawn whenever there are any.

use super::debug::object_color;
use crate::canvas::Canvas;
use crate::math::{Aabb, Mat4, Vec3, Vec4};
use crate::scene::{Marks, Scene};

/// Boxes with a side longer than this (meters) are ground or world-sized
/// (the floor): they get a label but no wireframe, which would only draw a
/// line along the horizon.
const BIG_BOX: f32 = 50.0;

/// A point on the picture, in pixels (y down).
pub type Point = (f32, f32);

/// What the overlay draws on a `width` x `height` picture, in pixels (y down).
pub struct BoxesOverlay {
    /// From, to and color of each box edge.
    pub lines: Vec<(Point, Point, u32)>,
    /// Centre and text of each label.
    pub labels: Vec<(Point, String)>,
    /// Font pixel size of the labels.
    pub scale: usize,
}

/// The lines and labels for every object of `scene` at `time`, seen through `view_proj`.
pub fn boxes(scene: &Scene, view_proj: &Mat4, time: f32, width: usize, height: usize) -> BoxesOverlay {
    let size = (width as f32, height as f32);
    let boxes: Vec<(usize, Aabb)> =
        (0..scene.objects.len()).filter_map(|i| scene.object_bounds(i, time).map(|b| (i, b))).collect();
    let small = |b: &Aabb| {
        let s = b.size();
        s.x.max(s.y).max(s.z) <= BIG_BOX
    };
    let mut lines = Vec::new();
    for (index, bounds) in boxes.iter().filter(|(_, b)| small(b)) {
        let corners = bounds.corners().map(|c| view_proj.transform(Vec4::point(c)));
        for (a, b) in Aabb::EDGES {
            if let Some((from, to)) = clip_near(corners[a], corners[b]) {
                lines.push((to_pixels(from, size), to_pixels(to, size), object_color(*index)));
            }
        }
    }
    // Labels last, so no line crosses a number.
    let mut labels = Vec::new();
    for (index, bounds) in &boxes {
        let centre = view_proj.transform(Vec4::point(bounds.center()));
        if centre.z + centre.w > 0.0 {
            labels.push((to_pixels(centre, size), index.to_string()));
        }
    }
    BoxesOverlay { lines, labels, scale: (width / 640).max(1) }
}

/// Draws the box and index label of every object of `scene` at `time`, seen through `view_proj`.
pub fn draw_boxes(canvas: &mut Canvas, scene: &Scene, view_proj: &Mat4, time: f32) {
    let overlay = boxes(scene, view_proj, time, canvas.width, canvas.height);
    for (from, to, color) in overlay.lines {
        canvas.line(from, to, color);
    }
    for ((x, y), text) in &overlay.labels {
        canvas.label(*x, *y, text, overlay.scale);
    }
}

/// The lines and labels of the scene's marks (`scene::Marks`, what scripts
/// drew this step), seen through `view_proj`, in the boxes overlay's form.
pub fn marks(marks: &Marks, view_proj: &Mat4, width: usize, height: usize) -> BoxesOverlay {
    let size = (width as f32, height as f32);
    let clip = |p: Vec3| view_proj.transform(Vec4::point(p));
    let lines = (marks.lines.iter())
        .filter_map(|&(a, b, color)| {
            let (from, to) = clip_near(clip(a), clip(b))?;
            Some((to_pixels(from, size), to_pixels(to, size), color))
        })
        .collect();
    let labels = (marks.labels.iter())
        .filter_map(|(at, text)| {
            let c = clip(*at);
            (c.z + c.w > 0.0).then(|| (to_pixels(c, size), text.clone()))
        })
        .collect();
    BoxesOverlay { lines, labels, scale: (width / 640).max(1) }
}

/// Draws the scene's marks seen through `view_proj`.
pub fn draw_marks(canvas: &mut Canvas, marks: &Marks, view_proj: &Mat4) {
    let overlay = self::marks(marks, view_proj, canvas.width, canvas.height);
    for (from, to, color) in overlay.lines {
        canvas.line(from, to, color);
    }
    for ((x, y), text) in &overlay.labels {
        canvas.label(*x, *y, text, overlay.scale);
    }
}

/// Cuts the clip-space segment `a`-`b` to the part in front of the near plane (z >= -w).
fn clip_near(a: Vec4, b: Vec4) -> Option<(Vec4, Vec4)> {
    let (da, db) = (a.z + a.w, b.z + b.w);
    match (da >= 0.0, db >= 0.0) {
        (true, true) => Some((a, b)),
        (false, false) => None,
        (true, false) => Some((a, a + (b - a) * (da / (da - db)))),
        (false, true) => Some((a + (b - a) * (da / (da - db)), b)),
    }
}

/// Clip space to pixel coordinates (y down) on an image of `size`.
fn to_pixels(c: Vec4, size: (f32, f32)) -> (f32, f32) {
    let w = c.w.max(1e-6);
    ((c.x / w + 1.0) * 0.5 * size.0, (1.0 - c.y / w) * 0.5 * size.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::Vec3;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    #[test]
    fn a_box_in_front_gets_lines_in_its_color_and_a_label() {
        let mut scene = Scene::default();
        let cube = scene.add_mesh(Mesh::cube(1.0));
        scene.add(Object::new(cube, Material::matte(Vec3::ONE)));
        let cam = Camera::new(Vec3::new(0.0, 0.0, 4.0));
        let (w, h) = (64, 64);
        let mut px = vec![0; w * h];
        draw_boxes(&mut Canvas::new(&mut px, w, h), &scene, &(cam.projection(1.0) * cam.view()), 0.0);
        let lines = px.iter().filter(|&&p| p == object_color(0)).count();
        assert!(lines > 50, "{lines} line pixels");
        assert_eq!(px[32 * w + 32], crate::canvas::LABEL_PLATE, "label plate at the centre");
    }

    #[test]
    fn marks_draw_their_lines_in_their_color_and_labels_unless_behind() {
        let cam = Camera::new(Vec3::new(0.0, 0.0, 4.0));
        let view_proj = cam.projection(1.0) * cam.view();
        let mut marks = Marks::default();
        marks.lines.push((Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 0x00ff00));
        marks.labels.push((Vec3::new(0.0, 1.0, 0.0), "HI".into()));
        marks.labels.push((Vec3::new(0.0, 0.0, 9.0), "BEHIND".into()));
        let (w, h) = (64, 64);
        let mut px = vec![0; w * h];
        draw_marks(&mut Canvas::new(&mut px, w, h), &marks, &view_proj);
        let green = px.iter().filter(|&&p| p == 0x00ff00).count();
        assert!(green > 20, "{green} line pixels");
        assert_eq!(px[32 * w + 32], 0x00ff00, "the line crosses the middle");
        let overlay = super::marks(&marks, &view_proj, w, h);
        assert_eq!(overlay.labels.len(), 1, "the label behind the camera is left out");
        assert!(overlay.labels[0].0 .1 < 32.0, "the label sits above the middle");
        assert!(px.contains(&crate::canvas::LABEL_PLATE));
    }

    #[test]
    fn segments_through_the_near_plane_are_cut() {
        let front = Vec4::new(0.0, 0.0, 0.0, 1.0);
        let behind = Vec4::new(0.0, 0.0, -3.0, 1.0);
        let (a, b) = clip_near(front, behind).unwrap();
        assert_eq!(a, front);
        assert!((b.z + b.w).abs() < 1e-6, "ends on the near plane: {b:?}");
        assert!(clip_near(behind, behind).is_none());
    }
}
