//! The scene doctor: finds the known ways a scene silently draws wrong
//! (inside-out triangles, broken numbers, a
//! mirroring scale, two objects in the same place, the camera inside
//! something, things beyond the far limit, a sun below the horizon, a
//! physical sky with no sun or a tinted one, a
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
    /// Short stable code for scripts, like "too_far".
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
            format!("the sun's direction is broken (its length is {:.3}, not 1)", env.sun_dir.length()),
            "set the scene's sun-angle TURN HEIGHT (degrees)",
        );
    } else if env.sun_dir.y <= 0.0 {
        warn(
            "sun_below_horizon",
            None,
            "the sun is at or below the horizon, so nothing gets direct sunlight".into(),
            "raise it: sun-angle TURN HEIGHT with HEIGHT above 0 (or sun off for a night scene)",
        );
    }
    let air = &env.atmosphere;
    if air.physical && air.sun.x.max(air.sun.y).max(air.sun.z) <= 0.0 {
        warn(
            "physical_sky_unlit",
            None,
            "the sky is physical but the sun is off or has no brightness, and the sun is its only light: it is black"
                .into(),
            "turn the sun on (sun on, sun-brightness above 0), or use sky-model gradient for a lit night sky",
        );
    } else if air.physical && (air.sun.x - air.sun.z).abs() > 0.2 * air.sun.x.max(air.sun.z) {
        warn(
            "physical_sky_tinted_sun",
            None,
            "the sky is physical and sun-color is tinted: the air already reddens a low sun, so it is tinted twice"
                .into(),
            "set sun-color 1 1 1 and let the air color the sun",
        );
    }
    if !(env.fog_density.is_finite() && env.fog_density >= 0.0)
        || !(env.shadow_distance.is_finite() && env.shadow_distance > 0.0)
    {
        warn(
            "bad_number",
            None,
            "the fog density or the shadow distance is negative or not a number".into(),
            "set fog-density to 0 or more and shadow-distance above 0",
        );
    }

    for (i, object) in scene.objects.iter().enumerate() {
        let name = scene.label(i);
        let mesh = scene.mesh(object.mesh);
        let (m, f) = (&object.material, object.material.finish());
        let numbers = [object.position, object.rotation, object.scale, object.spin, m.color, f.emissive];
        let finite = |v: &Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let finish = [
            f.metallic,
            f.roughness,
            f.reflectance,
            f.emissive_brightness,
            f.normal_scale,
            f.occlusion_strength,
            f.cutout,
        ];
        if !numbers.iter().all(finite)
            || !finish.iter().all(|v| v.is_finite())
            || !mesh.vertices.iter().all(|v| finite(&v.pos) && finite(&v.normal))
        {
            warn(
                "bad_number",
                Some(i),
                format!("{name} has a number that is NaN or infinite"),
                "give it real numbers for at, turn, size, spin and its colors, and a model without broken points",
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
                "give it a shape, or a model that has faces",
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
                format!("{name} has size 0 on an axis, so it is flat or invisible"),
                "give it a size above 0 on every axis",
            );
        } else if [s.x, s.y, s.z].iter().filter(|v| **v < 0.0).count() % 2 == 1 {
            warn(
                "mirrored",
                Some(i),
                format!("{name} is mirrored by a negative size, which turns it inside out"),
                "give it positive sizes and turn it instead",
            );
        }
        let inward = mesh.inward_triangles().len();
        if inward > 0 {
            let total = mesh.triangles.len();
            warn(
                "inward_triangles",
                Some(i),
                format!("{inward} of {total} triangles of {name} face inward, so they are invisible from outside"),
                "flip those faces outward in the modelling tool (recalculate normals) and export the model again",
            );
        }
        if part {
            continue;
        }
        let Some(bounds) = scene.object_bounds(i, time) else { continue };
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
                    "move it closer, or raise the camera's far",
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
                fix: "give it range and brightness above 0 and a light-color that isn't black (doctor says nothing \
                      when a track, a rule or a script may turn it up)"
                    .into(),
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
                fix: "move the light out of the object, or put the light on that object itself".into(),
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
    fn shadows_follow_the_camera_so_far_objects_are_fine_but_a_broken_distance_is_not() {
        assert_eq!(kinds(&one_cube(|o| o.at(100.0, 0.0, 0.0).scaled(80.0, 1.0, 1.0)), None), []);
        let mut broken = one_cube(|o| o);
        broken.env.shadow_distance = f32::NAN;
        assert_eq!(kinds(&broken, None), [("bad_number", None)]);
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

    #[test]
    fn finds_a_physical_sky_without_a_sun_or_with_a_tinted_one() {
        let mut s = one_cube(|o| o);
        s.env.atmosphere.physical = true;
        s.env.atmosphere.sun = Vec3::splat(1.6);
        assert_eq!(kinds(&s, None), []);
        s.env.atmosphere.sun = Vec3::ZERO;
        assert_eq!(kinds(&s, None), [("physical_sky_unlit", None)]);
        s.env.atmosphere.sun = Vec3::new(1.0, 0.72, 0.5);
        assert_eq!(kinds(&s, None), [("physical_sky_tinted_sun", None)]);
        // The gradient's warm default, set by hand under the physical sky (24% off white), is tinted too.
        s.env.atmosphere.sun = crate::scene::SUN_COLOR * 1.6;
        assert_eq!(kinds(&s, None), [("physical_sky_tinted_sun", None)]);
        // A scene that only says `sky-model physical` gets a white sun: nothing to warn of.
        let lines =
            [(crate::control::command::SceneValue::SkyModel, crate::control::command::Value::Name("physical".into()))];
        let mut env = crate::scene::Environment::default();
        crate::game::scene_props::apply_lines(&lines, &mut env);
        s.env = env;
        assert_eq!(kinds(&s, None), []);
        s.env.atmosphere.physical = false;
        assert_eq!(kinds(&s, None), [], "the gradient's sun may have any color");
    }

    #[test]
    fn every_problem_and_fix_speaks_scene_words_not_code() {
        let mut bad_sun = one_cube(|o| o.at(f32::NAN, 0.0, 0.0));
        bad_sun.env.sun_dir = Vec3::new(0.0, 2.0, 0.0);
        let mut low_sun = one_cube(|o| o.scaled(-1.0, 1.0, 1.0));
        (low_sun.env.sun_dir, low_sun.env.fog_density) = (Vec3::new(0.0, -1.0, 0.0), -1.0);
        let mut flipped = Mesh::cube(1.0);
        flipped.triangles[0].swap(1, 2);
        let id = low_sun.add_mesh(flipped);
        low_sun.add(Object::new(id, Material::matte(Vec3::ONE)).at(9.0, 0.0, 0.0));
        low_sun.lights = vec![crate::scene::Light { range: 0.0, ..crate::scene::Light::point(Vec3::ONE) }];
        let far = Camera { far: 1.0, ..Camera::new(Vec3::new(0.0, 0.0, 50.0)) };
        let mut seen = 0;
        for (scene, camera) in [(&bad_sun, None), (&low_sun, Some(&far))] {
            for w in check(scene, camera, 0.0) {
                for text in [&w.problem, &w.fix] {
                    let code = ["::", "env.", "()", "sun_dir", "Mesh", "camera.far", "scale"];
                    assert!(!code.iter().any(|c| text.contains(c)), "{}: {text}", w.kind);
                }
                seen += 1;
            }
        }
        assert!(seen >= 7, "{seen} warnings looked at");
    }
}
