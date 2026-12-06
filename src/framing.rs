//! Pointing the camera at one object: try views around it and keep the
//! first where little of it is hidden, so "show me the key" works without
//! guessing a camera position. Each view is judged with a small `inspect`.

use crate::camera::Camera;
use crate::math::{Mat4, Vec3, Vec4};
use crate::render::{RenderSettings, Renderer};
use crate::scene::Scene;

/// Longer side of the quick test pictures (the other follows the aspect).
const PROBE_SIZE: usize = 160;
/// Turns around the object to try, in order: the hint first, then wider.
const TURNS_DEGREES: [f32; 8] = [0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0];
/// Stop at the first view that hides at most this share of the object.
pub const CLEAR_ENOUGH: f32 = 0.05;
/// How steep views are (sine of the angle above the horizon): at least
/// enough not to look along the floor, at most enough that turning around
/// the object still gives different views.
const MIN_RISE: f32 = 0.25;
const MAX_RISE: f32 = 0.9;

/// A chosen view of one object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framed {
    pub camera: Camera,
    /// Share of the object hidden behind other things in this view, 0 to 1.
    pub blocked: f32,
}

/// Frames object `index` at `time` for a picture of `aspect` (width / height).
/// Tries views around it, starting from `hint` (pointing from the object to
/// where the camera should roughly be), and returns the first that hides at
/// most 5% of it, else the least hidden one. `None` if the object has no box.
pub fn frame_object(scene: &Scene, index: usize, time: f32, hint: Vec3, aspect: f32, threads: usize) -> Option<Framed> {
    let bounds = scene.object_bounds(index, time)?;
    let side = |s: f32| (s.round() as usize).clamp(1, PROBE_SIZE);
    let (width, height) = if aspect >= 1.0 {
        (PROBE_SIZE, side(PROBE_SIZE as f32 / aspect))
    } else {
        (side(PROBE_SIZE as f32 * aspect), PROBE_SIZE)
    };
    let settings = RenderSettings { shadows: false, threads, ..RenderSettings::default() };
    let mut probe = Renderer::with_settings(width, height, settings);

    // The hint's side, at a steepness between MIN_RISE and MAX_RISE.
    let flat = Vec3::new(hint.x, 0.0, hint.z);
    let flat = if flat.length() > 1e-6 { flat.normalize() } else { Vec3::new(0.0, 0.0, 1.0) };
    let rise = if hint.length() > 1e-6 { hint.normalize().y } else { 0.5 }.clamp(MIN_RISE, MAX_RISE);
    let hint = flat * (1.0 - rise * rise).sqrt() + Vec3::UP * rise;
    let mut best: Option<Framed> = None;
    for degrees in TURNS_DEGREES {
        let direction = Mat4::rotation_y(degrees.to_radians()).transform(Vec4::direction(hint)).xyz();
        let camera = Camera::framing(bounds.center(), bounds.radius(), direction, aspect);
        // From inside another object's box its faces vanish, so that view hides it instead of showing it.
        let in_another = (0..scene.objects.len())
            .any(|j| j != index && scene.object_bounds(j, time).is_some_and(|b| b.contains(camera.position)));
        let report = &probe.inspect(scene, &camera, time).objects[index];
        let blocked = if report.unblocked_pixels == 0 || in_another { 1.0 } else { report.blocked() };
        if best.map_or(true, |b| blocked < b.blocked) {
            best = Some(Framed { camera, blocked });
        }
        if blocked <= CLEAR_ENOUGH {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    #[test]
    fn walks_around_a_wall_to_see_what_is_behind_it() {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("key").at(0.0, 0.5, 0.0));
        // A wall at z 1.1 to 1.3, between the key and the hinted direction (+z).
        // The framed camera sits about 2 m from the key, so the wall is in its way.
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("wall").at(0.0, 1.0, 1.2).scaled(6.0, 6.0, 0.2));
        let framed = frame_object(&s, 0, 0.0, Vec3::new(0.0, 0.3, 1.0), 16.0 / 9.0, 2).unwrap();
        assert!(framed.blocked <= CLEAR_ENOUGH, "{framed:?}");
        assert!(
            framed.camera.position.z < 1.1,
            "the camera went round to the key's side: {:?}",
            framed.camera.position
        );
    }

    #[test]
    fn an_open_view_keeps_the_hinted_direction() {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)));
        let framed = frame_object(&s, 0, 0.0, Vec3::new(1.0, 1.0, 0.0), 1.0, 1).unwrap();
        assert_eq!(framed.blocked, 0.0);
        let d = framed.camera.position.normalize();
        assert!((d - Vec3::new(1.0, 1.0, 0.0).normalize()).length() < 1e-4, "{d:?}");
    }

    #[test]
    fn never_frames_from_inside_another_object() {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("key").at(0.0, 0.5, 0.0));
        // A big crate around where the hinted view would put the camera. Its
        // faces all face away from a camera inside, so the key looks unhidden.
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("crate").at(0.0, 1.5, 2.5).scaled(3.0, 3.0, 3.0));
        let framed = frame_object(&s, 0, 0.0, Vec3::new(0.0, 0.3, 1.0), 16.0 / 9.0, 2).unwrap();
        let crate_box = s.object_bounds(1, 0.0).unwrap();
        assert!(!crate_box.contains(framed.camera.position), "{framed:?}");
        assert!(framed.blocked <= CLEAR_ENOUGH, "{framed:?}");
    }

    #[test]
    fn a_hint_straight_up_and_a_very_narrow_picture_still_work() {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)));
        // The test pictures stay small (the longer side is 160) however narrow the picture is.
        let framed = frame_object(&s, 0, 0.0, Vec3::UP, 1.0 / 2000.0, 1).unwrap();
        let rise = framed.camera.position.normalize().y;
        assert!((rise - MAX_RISE).abs() < 1e-4, "steep but not straight down: {rise}");
    }
}
