//! Pointing the camera at one object: try views around it and keep the
//! first where little of it is hidden, so "show me the key" works without
//! guessing a camera position. Each view is judged with a small `inspect`.

use crate::camera::Camera;
use crate::math::{Mat4, Vec3, Vec4};
use crate::render::{RenderSettings, Renderer};
use crate::scene::Scene;

/// Width of the quick test pictures (height follows the aspect).
const PROBE_WIDTH: usize = 160;
/// Turns around the object to try, in order: the hint first, then wider.
const TURNS_DEGREES: [f32; 8] = [0.0, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0];
/// Stop at the first view that hides at most this share of the object.
pub const CLEAR_ENOUGH: f32 = 0.05;
/// Views stay at least this steep (sine of the angle above the horizon), so
/// the camera does not end up looking along the floor.
const MIN_RISE: f32 = 0.25;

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
    let height = ((PROBE_WIDTH as f32 / aspect).round() as usize).max(1);
    let settings = RenderSettings { shadows: false, threads, ..RenderSettings::default() };
    let mut probe = Renderer::with_settings(PROBE_WIDTH, height, settings);

    let hint = if hint.length() > 1e-6 { hint.normalize() } else { Vec3::new(0.0, 0.5, 1.0).normalize() };
    let hint = if hint.y < MIN_RISE {
        (Vec3::new(hint.x, 0.0, hint.z).normalize() * 0.97 + Vec3::UP * MIN_RISE).normalize()
    } else {
        hint
    };
    let mut best: Option<Framed> = None;
    for degrees in TURNS_DEGREES {
        let direction = Mat4::rotation_y(degrees.to_radians()).transform(Vec4::direction(hint)).xyz();
        let camera = Camera::framing(bounds.center(), bounds.radius(), direction, aspect);
        let report = &probe.inspect(scene, &camera, time).objects[index];
        let blocked = if report.unblocked_pixels == 0 { 1.0 } else { report.blocked() };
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
}
