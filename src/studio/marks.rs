//! What the studio draws over the scene view, handed to the UI as values
//! (the `.ui` draws them with `line` and `repeat`):
//!
//! - `cam`: the view camera's position, to a tenth of a metre.
//! - `vw_x` `vw_y`: the view's top-left corner (UI pixels).
//! - `sel_lines`: the selected objects' boxes as lines, "X1 Y1 X2 Y2" from
//!   the view's corner, cut at the camera's near plane and at the view's edges.
//! - The axis marks in the view's bottom-left corner: `ax_cx` `ax_cy` (their
//!   centre's box), lists `ax_front` and `ax_back` (the axes pointing toward
//!   and away from the camera, from the centre), and each axis's letter
//!   `ax_N_x` `ax_N_y` `ax_N_back`. The letters sit at a fixed distance in
//!   the axis's direction and are pushed apart so they never overlap.

use super::look::{aspect, bounds, view_camera, view_rect};
use super::Studio;
use lumel::camera::Camera;
use lumel::math::{Aabb, Vec3, Vec4};

/// UI pixels from the axis marks' centre to the end of an axis drawn flat to the view, and to its letter.
/// A letter (16 across) stays 6 inside the box: at most 36 - 6 - 8 from its centre.
const AXIS: f32 = 22.0;
const LETTER: f32 = 22.0;
/// The letters' size and a gap: closer than this, they are pushed apart.
const APART: f32 = 20.0;
/// The axis marks' box (UI pixels) and its distance from the view's corner (as the view's bars).
const BOX: f32 = 72.0;
const INSET: f32 = 12.0;
/// The selection lines the `.ui` repeats.
const SEL_LINES: usize = 240;

pub fn publish(s: &mut Studio) {
    let camera = view_camera(s);
    let p = camera.position;
    let tenth = |v: f32| format!("{}", (v * 10.0).round() / 10.0 + 0.0);
    s.set_pub("cam", format!("{} {} {}", tenth(p.x), tenth(p.y), tenth(p.z)));
    let Some(rect) = view_rect(s) else { return };
    let scale = s.state.dpi as f32 / 96.0;
    let frame = super::handles::Frame { camera, rect, scale };
    super::handle_marks::publish(s, Some(&frame));
    let [x0, y0, _, y1] = rect.map(|v| v as f32 / scale);
    s.set_pub("vw_x", format!("{}", x0.round()));
    s.set_pub("vw_y", format!("{}", y0.round()));
    // At most the lines the `.ui` draws: a big selection outlines its first boxes (found
    // one by one, so Ctrl+A on thousands looks up only those).
    let mut lines = Vec::new();
    if s.playing.is_none() {
        for b in s.selected.iter().filter_map(|n| bounds(s, n)) {
            lines.extend(box_lines(&camera, rect, scale, &b));
            if lines.len() >= SEL_LINES {
                break;
            }
        }
    }
    lines.truncate(SEL_LINES);
    let text = |l: [f32; 4]| l.map(|v| format!("{}", (v * 10.0).round() / 10.0)).join(" ");
    s.set_list("sel_lines", lines.into_iter().map(text));
    let centre = [x0 + INSET + BOX / 2.0, y1 - INSET - BOX / 2.0];
    s.set_pub("ax_cx", format!("{}", (centre[0] - BOX / 2.0).round()));
    s.set_pub("ax_cy", format!("{}", (centre[1] - BOX / 2.0).round()));
    let axes = axis_marks(&camera);
    let (mut front, mut back) = (Vec::new(), Vec::new());
    for (k, name) in ["x", "y", "z"].into_iter().enumerate() {
        let (end, letter, away) = axes[k];
        let line = text([BOX / 2.0, BOX / 2.0, BOX / 2.0 + end[0], BOX / 2.0 + end[1]]);
        if away {
            back.push(line)
        } else {
            front.push(line)
        }
        s.set_pub(&format!("ax_{name}_x"), format!("{}", (centre[0] + letter[0] - 8.0).round()));
        s.set_pub(&format!("ax_{name}_y"), format!("{}", (centre[1] + letter[1] - 8.0).round()));
        s.set_pub(&format!("ax_{name}_back"), if away { "1" } else { "0" });
    }
    s.set_list("ax_front", front);
    s.set_list("ax_back", back);
}

/// Each world axis (x, y, z) as the camera sees it: the end of its line and
/// its letter (UI pixels from the centre, y down), and whether it points away.
pub fn axis_marks(camera: &Camera) -> [([f32; 2], [f32; 2], bool); 3] {
    let (r, u, f) = (camera.right(), camera.up(), camera.forward());
    let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)];
    let flat = axes.map(|a| [a.dot(r), -a.dot(u)]);
    let mut letters = flat.map(|[x, y]| {
        let long = (x * x + y * y).sqrt();
        match long > 0.2 {
            true => [x / long * LETTER, y / long * LETTER],
            false => [x * AXIS, y * AXIS],
        }
    });
    // Push letters apart until none overlap, keeping each inside the box (a few rounds settle three).
    let inside = |p: [f32; 2]| {
        let long = (p[0] * p[0] + p[1] * p[1]).sqrt();
        if long > LETTER {
            [p[0] / long * LETTER, p[1] / long * LETTER]
        } else {
            p
        }
    };
    for _ in 0..24 {
        letters = letters.map(inside);
        for i in 0..3 {
            for j in i + 1..3 {
                let (dx, dy) = (letters[i][0] - letters[j][0], letters[i][1] - letters[j][1]);
                let d = (dx * dx + dy * dy).sqrt();
                if d >= APART {
                    continue;
                }
                let (nx, ny) = if d > 0.01 { (dx / d, dy / d) } else { (0.0, 1.0) };
                let push = (APART - d) / 2.0 + 0.01;
                letters[i] = [letters[i][0] + nx * push, letters[i][1] + ny * push];
                letters[j] = [letters[j][0] - nx * push, letters[j][1] - ny * push];
            }
        }
    }
    let letters = letters.map(inside);
    [0, 1, 2].map(|k| ([flat[k][0] * AXIS, flat[k][1] * AXIS], letters[k], axes[k].dot(f) > 0.05))
}

/// Box `b`'s 12 edges seen by `camera` in the view `rect` (picture pixels),
/// as lines in UI pixels from the view's corner, cut to what shows.
fn box_lines(camera: &Camera, rect: [i32; 4], scale: f32, b: &Aabb) -> Vec<[f32; 4]> {
    let corners = b.corners();
    let near = camera.near + 0.01;
    let depth = |p: Vec3| (p - camera.position).dot(camera.forward());
    let to_view = camera.projection(aspect(rect)) * camera.view();
    let (w, h) = ((rect[2] - rect[0]) as f32, (rect[3] - rect[1]) as f32);
    let on_view = |p: Vec3| {
        let c = to_view.transform(Vec4::point(p));
        [(c.x / c.w + 1.0) * 0.5 * w / scale, (1.0 - c.y / c.w) * 0.5 * h / scale]
    };
    let mut out = Vec::new();
    for (i, j) in Aabb::EDGES {
        let (mut a, mut c) = (corners[i], corners[j]);
        let (da, dc) = (depth(a), depth(c));
        if da < near && dc < near {
            continue;
        }
        if da < near {
            a = a + (c - a) * ((near - da) / (dc - da));
        } else if dc < near {
            c = c + (a - c) * ((near - dc) / (da - dc));
        }
        let (pa, pc) = (on_view(a), on_view(c));
        if let Some(l) = cut([pa[0], pa[1], pc[0], pc[1]], w / scale, h / scale) {
            out.push(l);
        }
    }
    out
}

/// Line `l` cut to the box 0..`w` x 0..`h` (Liang and Barsky), if any of it is inside.
fn cut(l: [f32; 4], w: f32, h: f32) -> Option<[f32; 4]> {
    let (dx, dy) = (l[2] - l[0], l[3] - l[1]);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, l[0]), (dx, w - l[0]), (-dy, l[1]), (dy, h - l[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
    }
    (t0 <= t1).then(|| [l[0] + t0 * dx, l[1] + t0 * dy, l[0] + t1 * dx, l[1] + t1 * dy])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_cut_to_the_view() {
        assert_eq!(cut([-10.0, 5.0, 20.0, 5.0], 10.0, 10.0), Some([0.0, 5.0, 10.0, 5.0]));
        assert_eq!(cut([-10.0, -5.0, 20.0, -5.0], 10.0, 10.0), None);
        assert_eq!(cut([2.0, 2.0, 3.0, 3.0], 10.0, 10.0), Some([2.0, 2.0, 3.0, 3.0]));
    }

    #[test]
    fn axis_letters_never_overlap() {
        // Looking straight down an axis, and at odd angles all round.
        for yaw in (0..360).step_by(15) {
            for pitch in [-89.0f32, -60.0, -30.0, 0.0, 30.0, 60.0, 89.0] {
                let mut c = Camera::new(Vec3::ZERO);
                (c.yaw, c.pitch) = ((yaw as f32).to_radians(), pitch.to_radians());
                let m = axis_marks(&c);
                for (_, l, _) in m {
                    assert!(
                        (l[0] * l[0] + l[1] * l[1]).sqrt() <= LETTER + 0.01,
                        "yaw {yaw} pitch {pitch}: off the card"
                    );
                }
                for i in 0..3 {
                    for j in i + 1..3 {
                        let (a, b) = (m[i].1, m[j].1);
                        let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
                        assert!(d >= APART - 0.05, "yaw {yaw} pitch {pitch}: letters {i} and {j} are {d} apart");
                    }
                }
            }
        }
    }
}
