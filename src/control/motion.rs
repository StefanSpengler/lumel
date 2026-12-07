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
    check_with(scene, samples, |_| false, |_| None)
}

/// [`check`] for a run whose world changes: `cut(frame)` says the move into
/// that frame is not motion (a kill sending the player back to the start: no
/// jump, snap or through there), and `removed(object)` is the frame whose
/// step removed that object; after that frame it is no longer there.
pub fn check_with(
    scene: &Scene,
    samples: &[Sample],
    cut: impl Fn(usize) -> bool,
    removed: impl Fn(usize) -> Option<usize>,
) -> Vec<Flag> {
    let mut flags = Vec::new();
    // For each object, the frame where the camera went inside its box, while it is inside.
    let mut inside_since: Vec<Option<usize>> = vec![None; scene.objects.len()];
    let removed: Vec<Option<usize>> = (0..scene.objects.len()).map(removed).collect();
    let max_move = FAST_MOVE_SPEED * STEP * 1.001 + 1e-5;
    for (frame, s) in samples.iter().enumerate() {
        // The move into frame N happens in step N before its removals, so the object is there for it.
        let there = |i: usize| !matches!(removed[i], Some(r) if frame > r);
        let boxes: Vec<Option<Aabb>> =
            (0..scene.objects.len()).map(|i| scene.object_bounds(i, s.time).filter(|_| there(i))).collect();
        if frame > 0 && !cut(frame) {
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
            let (a, c) = (before.camera.position, s.camera.position);
            for (i, b) in boxes.iter().enumerate() {
                let Some(b) = b else { continue };
                // A solid box the camera is inside at either end is reported as "inside" instead.
                let through = if is_flat(b) {
                    crosses_flat(b, a, c)
                } else {
                    !b.contains(a) && !b.contains(c) && segment_hits(b, a, c)
                };
                if through {
                    let detail = format!(
                        "the camera passed through {} between frames {} and {frame}",
                        scene.label(i),
                        frame - 1
                    );
                    flags.push(Flag { frame, last: frame, kind: "through", object: Some(i), detail });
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

fn axis(v: Vec3, k: usize) -> f32 {
    [v.x, v.y, v.z][k]
}

/// Whether the segment a-c goes from one side of the flat box `b` to the
/// other within its area. Lying exactly on it counts as the front side, so
/// starting on the floor and moving down is a crossing, moving up is not.
fn crosses_flat(b: &Aabb, a: Vec3, c: Vec3) -> bool {
    let s = b.size();
    let k = if s.y <= FLAT {
        1
    } else if s.x <= FLAT {
        0
    } else {
        2
    };
    let plane = axis(b.center(), k);
    let (da, dc) = (axis(a, k) - plane, axis(c, k) - plane);
    if (da >= 0.0) == (dc >= 0.0) {
        return false;
    }
    let hit = a.lerp(c, da / (da - dc));
    (0..3).filter(|&j| j != k).all(|j| (axis(b.min, j)..=axis(b.max, j)).contains(&axis(hit, j)))
}

/// Whether the segment a-c touches the box `b` anywhere (the slab test).
fn segment_hits(b: &Aabb, a: Vec3, c: Vec3) -> bool {
    let (mut enter, mut leave) = (0.0f32, 1.0f32);
    for k in 0..3 {
        let (start, step) = (axis(a, k), axis(c, k) - axis(a, k));
        let (low, high) = (axis(b.min, k), axis(b.max, k));
        if step == 0.0 {
            if start < low || start > high {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((low - start) / step, (high - start) / step);
        (enter, leave) = (enter.max(t0.min(t1)), leave.min(t0.max(t1)));
        if enter > leave {
            return false;
        }
    }
    true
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
                (5, "through", Some(0)),
                (5, "through", Some(1)),
            ]
        );
    }

    #[test]
    fn a_thin_wall_or_the_floor_passed_in_one_frame_is_caught() {
        let mut s = scene();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("plate").at(3.0, 2.0, 0.0).scaled(2.0, 0.02, 2.0));
        let kinds = |points| check(&s, &path(points)).iter().map(|f| (f.kind, f.object)).collect::<Vec<_>>();
        assert_eq!(kinds(&[(3.0, 2.1, 0.0), (3.0, 1.9, 0.0)]), [("through", Some(2))], "plate in one step");
        assert_eq!(
            kinds(&[(4.5, 0.0, 0.0), (4.5, -0.05, 0.0)]),
            [("through", Some(1))],
            "from on the floor to under it"
        );
        assert_eq!(kinds(&[(4.5, 0.0, 0.0), (4.5, 0.05, 0.0)]), [], "from on the floor up");
        assert_eq!(
            kinds(&[(4.5, 0.1, 0.0), (4.5, 0.0, 0.0), (4.5, -0.1, 0.0)]),
            [("through", Some(1))],
            "via the floor"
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
