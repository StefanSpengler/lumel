//! The scene doctor: finds the known ways a scene silently draws wrong (an
//! object outside the shadow area, inside-out triangles, broken numbers, a
//! mirroring scale, two objects in the same place, the camera inside
//! something, things beyond the far limit, a sun below the horizon, a
//! light that lights nothing or sits inside an object) and says
//! how to fix each. Pure checks on the scene and camera; nothing is drawn.
//! Each is a `Warning { kind, object, problem, fix }` from `check`.
//!
//! # How to add a doctor check
//!
//! One block in `check` with a stable `kind`, a problem that names the
//! object and a fix, and a test that builds the broken scene.
//! `the_demo_world_is_healthy` must stay quiet.

use crate::camera::Camera;
use crate::math::Vec3;
use crate::scene::Scene;

/// One thing that will look wrong, and how to fix it.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    /// Short stable code for scripts, like "outside_shadow_area".
    pub kind: &'static str,
    /// Index into `scene.objects`, or `None` for the world itself.
    pub object: Option<usize>,
    pub problem: String,
    pub fix: String,
}

/// Checks `scene` at animation `time`, and the `camera` if one is given.
pub fn check(scene: &Scene, camera: Option<&Camera>, time: f32) -> Vec<Warning> {
    let mut out = Vec::new();
    let mut warn =
        |kind, object, problem: String, fix: &str| out.push(Warning { kind, object, problem, fix: fix.into() });
    let env = &scene.env;
    let sun_ok = env.sun_dir.length().is_finite() && (env.sun_dir.length() - 1.0).abs() <= 1e-3;

    if !sun_ok {
        warn(
            "sun_not_normalized",
            None,
            format!("env.sun_dir has length {:.3}, not 1", env.sun_dir.length()),
            "use .normalize() on it",
        );
    } else if env.sun_dir.y <= 0.0 {
        warn(
            "sun_below_horizon",
            None,
            "the sun is at or below the horizon, so nothing gets direct sunlight".into(),
            "give env.sun_dir a positive y",
        );
    }
    if !(env.fog_density.is_finite() && env.fog_density >= 0.0)
        || !(env.shadow_radius.is_finite() && env.shadow_radius > 0.0)
    {
        warn(
            "bad_number",
            None,
            "env.fog_density or env.shadow_radius is negative or not a number".into(),
            "set fog to 0 or more and the shadow radius above 0",
        );
    }

    for (i, object) in scene.objects.iter().enumerate() {
        let name = scene.label(i);
        let mesh = scene.mesh(object.mesh);
        let m = &object.material;
        let numbers = [object.position, object.rotation, object.scale, object.spin, m.color];
        let finite = |v: &Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !numbers.iter().all(finite)
            || ![m.specular, m.shininess, m.reflectivity].iter().all(|v| v.is_finite())
            || !mesh.vertices.iter().all(|v| finite(&v.pos) && finite(&v.normal))
        {
            warn(
                "bad_number",
                Some(i),
                format!("{name} has a number that is NaN or infinite"),
                "set real numbers for its position, rotation, scale, spin, material and mesh",
            );
            continue;
        }
        // A model's parts are drawn as objects after it (`scene::model`): its
        // own mesh draws nothing, and its parts share its place and box.
        let (model, part) = (!scene.parts_of(object.mesh).is_empty(), scene.is_part(i));
        if mesh.triangles.is_empty() && !model {
            warn(
                "empty_mesh",
                Some(i),
                format!("{name} has no triangles, so nothing is drawn"),
                "give it a mesh with triangles",
            );
            continue;
        }
        let s = object.scale;
        if part {
            // Its model's scale, already checked there.
        } else if s.x == 0.0 || s.y == 0.0 || s.z == 0.0 {
            warn(
                "flat",
                Some(i),
                format!("{name} has scale 0 on an axis, so it is flat or invisible"),
                "use a scale above 0 on every axis",
            );
        } else if [s.x, s.y, s.z].iter().filter(|v| **v < 0.0).count() % 2 == 1 {
            warn(
                "mirrored",
                Some(i),
                format!("{name} is mirrored by a negative scale, which turns it inside out"),
                "use positive scales and rotate it instead",
            );
        }
        let inward = mesh.inward_triangles().len();
        if inward > 0 {
            let total = mesh.triangles.len();
            warn(
                "inward_triangles",
                Some(i),
                format!("{inward} of {total} triangles of {name} face inward, so they are invisible from outside"),
                "swap two corners of each triangle that Mesh::inward_triangles lists",
            );
        }
        if part {
            continue;
        }
        let Some(bounds) = scene.object_bounds(i, time) else { continue };
        if object.casts_shadow && object.shadow_cells() > 0 && sun_ok {
            // Corners, face centres and the centre: enough to tell "all out" from "partly out"
            // even for a long object whose corners all stick out.
            let (c, h) = (bounds.center(), bounds.size() * 0.5);
            let faces = [Vec3::new(h.x, 0.0, 0.0), Vec3::new(0.0, h.y, 0.0), Vec3::new(0.0, 0.0, h.z)];
            let mut points: Vec<Vec3> = bounds.corners().to_vec();
            points.push(c);
            points.extend(faces.iter().flat_map(|&f| [c + f, c - f]));
            let inside = points.iter().filter(|&&p| env.in_shadow_box(p)).count();
            let fix = "move it closer to env.shadow_center, or raise env.shadow_radius (bigger means blurrier shadows)";
            if inside == 0 {
                warn(
                    "outside_shadow_area",
                    Some(i),
                    format!("{name} is outside the shadow area, so it casts no shadow"),
                    fix,
                );
            } else if inside < points.len() {
                warn(
                    "outside_shadow_area",
                    Some(i),
                    format!("{name} sticks out of the shadow area, so part of its shadow is cut off"),
                    fix,
                );
            }
        }
        if let Some(cam) = camera {
            if bounds.contains(cam.position) && bounds.size().y > 0.0 {
                warn(
                    "camera_inside",
                    Some(i),
                    format!("the camera is inside {name}'s box, so its faces may vanish (back faces are not drawn)"),
                    "move the camera out of it",
                );
            }
            // The renderer cuts at a depth along the view, not at a distance, so
            // measure the box's nearest corner along the view direction.
            let forward = cam.forward();
            let depth = bounds.corners().iter().map(|&c| (c - cam.position).dot(forward)).fold(f32::INFINITY, f32::min);
            if depth > cam.far {
                warn(
                    "too_far",
                    Some(i),
                    format!(
                        "{name} is {depth:.0} m ahead, beyond the camera's far limit of {:.0} m, so it is not drawn",
                        cam.far
                    ),
                    "move it closer or raise camera.far",
                );
            }
        }
        let twin = scene.objects[..i].iter().position(|o| {
            o.mesh == object.mesh
                && o.position == object.position
                && o.rotation == object.rotation
                && o.scale == object.scale
                && o.spin == object.spin
        });
        if let Some(j) = twin {
            warn(
                "same_place",
                Some(i),
                format!(
                    "{name} sits exactly on {} with the same mesh, so the two flicker through each other",
                    scene.label(j)
                ),
                "move or remove one of them",
            );
        }
    }
    out.extend(light_warnings(scene, time));
    out
}

/// Lights that light nothing (no range, no brightness, black), and lights
/// inside an object other than the one they ride, whose faces all turn away
/// from them (point lights cast no shadows, so they still light past it).
fn light_warnings(scene: &Scene, time: f32) -> Vec<Warning> {
    let mut out = Vec::new();
    for l in &scene.lights {
        let name = if l.name.is_empty() { "a light".to_string() } else { format!("light '{}'", l.name) };
        let on = l.on.map(|i| i as usize);
        if !(l.range > 0.0 && l.brightness > 0.0) || l.color == Vec3::ZERO {
            out.push(Warning {
                kind: "light_lights_nothing",
                object: on,
                problem: format!(
                    "{name} has range {}, brightness {} and color {:?}, so it lights nothing",
                    l.range, l.brightness, l.color
                ),
                fix: "give it a range and a brightness above 0 and a color that isn't black".into(),
            });
            continue;
        }
        let at = match on.and_then(|i| scene.objects.get(i)) {
            Some(o) => o.model_matrix(time).transform_point(l.at),
            None => l.at,
        };
        let inside = (0..scene.objects.len()).filter(|&i| Some(i) != on).find(|&i| {
            let inner = |b: crate::math::Aabb| (b.min + Vec3::splat(0.01), b.max - Vec3::splat(0.01));
            scene.object_bounds(i, time).map(inner).is_some_and(|(lo, hi)| {
                lo.x < at.x && at.x < hi.x && lo.y < at.y && at.y < hi.y && lo.z < at.z && at.z < hi.z
            })
        });
        if let Some(i) = inside {
            out.push(Warning {
                kind: "light_inside_object",
                object: Some(i),
                problem: format!("{name} is inside {}, so the faces around it can't catch its light", scene.label(i)),
                fix: "move the light out of the object, or give the light to that object itself".into(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::scene::{Material, Object};

    fn kinds(scene: &Scene, camera: Option<&Camera>) -> Vec<(&'static str, Option<usize>)> {
        check(scene, camera, 0.0).iter().map(|w| (w.kind, w.object)).collect()
    }

    fn one_cube(object: impl FnOnce(Object) -> Object) -> Scene {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(object(Object::new(cube, Material::matte(Vec3::ONE))));
        s
    }

    #[test]
    fn finds_lights_that_light_nothing_or_sit_inside_an_object() {
        use crate::scene::Light;
        let mut s = one_cube(|o| o.scaled(2.0, 2.0, 2.0));
        s.lights = vec![
            Light { range: 0.0, ..Light::point(Vec3::new(5.0, 1.0, 0.0)) },
            Light::point(Vec3::new(0.2, 0.0, 0.0)),
            Light { on: Some(0), ..Light::point(Vec3::ZERO) }, // its own bulb: fine
            Light::point(Vec3::new(5.0, 1.0, 0.0)),
        ];
        assert_eq!(kinds(&s, None), [("light_lights_nothing", None), ("light_inside_object", Some(0))]);
    }

    #[test]
    fn the_demo_world_is_healthy() {
        let scene = crate::demo::build_scene(None);
        assert_eq!(check(&scene, Some(&crate::demo::default_camera()), 1.0), []);
    }

    #[test]
    fn finds_objects_outside_the_shadow_area() {
        assert_eq!(kinds(&one_cube(|o| o.at(100.0, 0.0, 0.0)), None), [("outside_shadow_area", Some(0))]);
        let long = one_cube(|o| o.scaled(80.0, 1.0, 1.0));
        assert!(check(&long, None, 0.0)[0].problem.contains("sticks out"), "all corners are out, the middle is in");
        assert_eq!(kinds(&one_cube(|o| o.at(100.0, 0.0, 0.0).no_shadow()), None), [], "casts no shadow anyway");
        let clear = |opacity: f32| {
            one_cube(|mut o| {
                o.opacity = opacity;
                o.at(100.0, 0.0, 0.0)
            })
        };
        assert_eq!(kinds(&clear(0.0), None), [], "opacity 0 (so shadow-opacity 0) casts none either");
        assert_eq!(kinds(&clear(0.5), None), [("outside_shadow_area", Some(0))], "a lighter shadow is a shadow");
    }

    #[test]
    fn finds_broken_numbers_scales_and_twins() {
        assert_eq!(kinds(&one_cube(|o| o.at(f32::NAN, 0.0, 0.0)), None), [("bad_number", Some(0))]);
        assert_eq!(kinds(&one_cube(|o| o.scaled(-1.0, 1.0, 1.0)), None), [("mirrored", Some(0))]);
        assert_eq!(kinds(&one_cube(|o| o.scaled(-1.0, -1.0, 1.0)), None), [], "two flips cancel out");
        assert_eq!(kinds(&one_cube(|o| o.scaled(1.0, 0.0, 1.0)), None), [("flat", Some(0))]);
        let mut twins = one_cube(|o| o);
        twins.add(twins.objects[0].clone());
        assert_eq!(kinds(&twins, None), [("same_place", Some(1))]);
    }

    #[test]
    fn finds_inside_out_meshes_and_camera_problems() {
        let mut s = Scene::default();
        let mut flipped = Mesh::cube(1.0);
        flipped.triangles[0].swap(1, 2);
        let id = s.add_mesh(flipped);
        s.add(Object::new(id, Material::matte(Vec3::ONE)));
        assert_eq!(kinds(&s, None), [("inward_triangles", Some(0))]);

        let inside = Camera::new(Vec3::new(0.1, 0.1, 0.1));
        assert_eq!(kinds(&one_cube(|o| o), Some(&inside)), [("camera_inside", Some(0))]);
        let far = Camera { far: 5.0, ..Camera::new(Vec3::new(0.0, 0.0, 50.0)) };
        assert_eq!(kinds(&one_cube(|o| o), Some(&far)), [("too_far", Some(0))]);
        // 7 m away but only 3 m ahead, off to the side: still drawn, so no warning.
        let side = Camera { far: 5.0, ..Camera::new(Vec3::new(-6.0, 0.0, 3.0)) };
        assert_eq!(kinds(&one_cube(|o| o), Some(&side)), []);
    }

    #[test]
    fn finds_a_bad_sun() {
        let mut s = one_cube(|o| o);
        s.env.sun_dir = Vec3::new(0.0, -1.0, 0.0);
        assert_eq!(kinds(&s, None), [("sun_below_horizon", None)]);
        s.env.sun_dir = Vec3::new(0.0, 2.0, 0.0);
        assert_eq!(kinds(&s, None), [("sun_not_normalized", None)]);
    }
}
