//! The motion check: walks the camera path of a run frame by frame and flags
//! what looks broken on screen. A jump (moved faster than flying allows), a
//! snap (the view turned too far in one frame), and passing through an
//! object (inside a solid box, or through a flat one like the floor).

use super::{FAST_MOVE_SPEED, STEP};
use crate::camera::Camera;
use crate::math::{Aabb, Vec3};
use crate::scene::Scene;

/// Most the view may turn in one frame before it reads as a cut, in degrees.
pub const SNAP_DEGREES: f32 = 30.0;
/// Boxes thinner than this on an axis count as flat (a floor, a sign).
const FLAT: f32 = 1e-4;

/// Where the camera was at one frame of a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub camera: Camera,
    /// Animation time, which moves the objects.
    pub time: f32,
}

/// One thing in a run that will look wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    /// The frame it starts at (0 is the start, before the first step).
    pub frame: usize,
    /// The last frame it lasts to (the same frame for a one-frame problem).
    pub last: usize,
    /// "jump", "snap", "inside" or "through".
    pub kind: &'static str,
    /// The object involved, by index, if any.
    pub object: Option<usize>,
    pub detail: String,
}

/// Checks a run, one sample per frame.
pub fn check(scene: &Scene, samples: &[Sample]) -> Vec<Flag> {
    let mut flags = Vec::new();
    // For each object, the frame where the camera went inside its box, while it is inside.
    let mut inside_since: Vec<Option<usize>> = vec![None; scene.objects.len()];
    let max_move = FAST_MOVE_SPEED * STEP * 1.001 + 1e-5;
    for (frame, s) in samples.iter().enumerate() {
        let boxes: Vec<Option<Aabb>> = (0..scene.objects.len()).map(|i| scene.object_bounds(i, s.time)).collect();
        if frame > 0 {
            let before = &samples[frame - 1];
            let moved = (s.camera.position - before.camera.position).length();
            if moved > max_move {
                let detail =
                    format!("the camera moved {moved:.2} m in one frame; flying moves at most {max_move:.2} m");
                flags.push(Flag { frame, last: frame, kind: "jump", object: None, detail });
            }
            let turned = before.camera.forward().dot(s.camera.forward()).clamp(-1.0, 1.0).acos().to_degrees();
            if turned > SNAP_DEGREES {
                let detail = format!(
                    "the view turned {turned:.0} degrees in one frame (more than {SNAP_DEGREES:.0} reads as a cut)"
                );
                flags.push(Flag { frame, last: frame, kind: "snap", object: None, detail });
            }
            for (i, b) in boxes.iter().enumerate() {
                if let Some(b) = b.filter(is_flat) {
                    if crosses(b, before.camera.position, s.camera.position) {
                        let detail = format!("the camera passed through {}", scene.label(i));
                        flags.push(Flag { frame, last: frame, kind: "through", object: Some(i), detail });
                    }
                }
            }
        }
        for (i, b) in boxes.iter().enumerate() {
            let inside = b.is_some_and(|b| !is_flat(&b) && b.contains(s.camera.position));
            match (inside, inside_since[i]) {
                (true, None) => inside_since[i] = Some(frame),
                (false, Some(start)) => {
                    flags.push(inside_flag(scene, i, start, frame - 1));
                    inside_since[i] = None;
                }
                _ => {}
            }
        }
    }
    for (i, start) in inside_since.iter().enumerate() {
        if let Some(start) = *start {
            flags.push(inside_flag(scene, i, start, samples.len() - 1));
        }
    }
    flags.sort_by_key(|f| f.frame);
    flags
}

/// The camera was inside the object's box (not necessarily the shape itself)
/// from frame `start` to `last`.
fn inside_flag(scene: &Scene, object: usize, start: usize, last: usize) -> Flag {
    let detail = format!(
        "the camera is inside the box of {} from frame {start} to {last}, so parts of it may vanish",
        scene.label(object)
    );
    Flag { frame: start, last, kind: "inside", object: Some(object), detail }
}

fn is_flat(b: &Aabb) -> bool {
    let s = b.size();
    s.x <= FLAT || s.y <= FLAT || s.z <= FLAT
}

/// Whether the segment a-c crosses the flat box `b` (from one side to the other) within its area.
fn crosses(b: Aabb, a: Vec3, c: Vec3) -> bool {
    let s = b.size();
    let axis = if s.y <= FLAT {
        1
    } else if s.x <= FLAT {
        0
    } else {
        2
    };
    let get = |v: Vec3, k: usize| [v.x, v.y, v.z][k];
    let plane = get(b.center(), axis);
    let (da, dc) = (get(a, axis) - plane, get(c, axis) - plane);
    if da == 0.0 || dc == 0.0 || (da > 0.0) == (dc > 0.0) {
        return false;
    }
    let hit = a.lerp(c, da / (da - dc));
    (0..3).filter(|&k| k != axis).all(|k| (get(b.min, k)..=get(b.max, k)).contains(&get(hit, k)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    fn path(points: &[(f32, f32, f32)]) -> Vec<Sample> {
        points.iter().map(|&(x, y, z)| Sample { camera: Camera::new(Vec3::new(x, y, z)), time: 0.0 }).collect()
    }

    fn scene() -> Scene {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("crate").at(0.0, 0.5, 0.0));
        let floor = s.add_mesh(Mesh::grid(5.0, 2));
        s.add(Object::new(floor, Material::matte(Vec3::ONE)).named("floor"));
        s
    }

    #[test]
    fn a_calm_path_has_no_flags() {
        let samples = path(&[(3.0, 1.0, 0.0), (3.0, 1.0, -0.05), (3.0, 1.0, -0.1)]);
        assert_eq!(check(&scene(), &samples), []);
    }

    #[test]
    fn flags_jumps_snaps_and_passing_through() {
        let mut samples =
            path(&[(3.0, 1.0, 0.0), (0.1, 0.5, 0.0), (0.1, 0.5, 0.05), (0.1, 2.0, 0.05), (0.1, 2.0, 0.1)]);
        samples.push(Sample { camera: Camera::new(Vec3::new(0.1, -0.1, 0.1)), time: 0.0 });
        samples[4].camera.rotate(1.0, 0.0);
        let flags: Vec<(usize, &str, Option<usize>)> =
            check(&scene(), &samples).iter().map(|f| (f.frame, f.kind, f.object)).collect();
        assert_eq!(
            flags,
            [
                (1, "jump", None),
                (1, "inside", Some(0)),
                (3, "jump", None),
                (4, "snap", None),
                (5, "jump", None),
                (5, "snap", None),
                (5, "through", Some(1)),
            ]
        );
    }

    #[test]
    fn inside_names_the_frames() {
        let samples = path(&[(0.0, 0.5, 2.0), (0.0, 0.5, 1.95), (0.0, 0.5, 0.45)]);
        let flags = check(&scene(), &samples);
        assert!(
            flags.iter().any(|f| f.kind == "inside" && f.last == 2 && f.detail.contains("from frame 2 to 2")),
            "{flags:?}"
        );
        let through = path(&[(0.0, 0.5, 2.0), (0.0, 0.5, 1.9), (0.0, 0.5, 0.0), (0.0, 0.5, -0.2), (0.0, 0.5, -0.6)]);
        let inside = check(&scene(), &through).into_iter().find(|f| f.kind == "inside").unwrap();
        assert_eq!((inside.frame, inside.last), (2, 3), "left the box at frame 4");
    }
}
