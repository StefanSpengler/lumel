//! The demo world and its cameras, used by the app and the tests. Everything
//! about the demo lives here; change the world only in this file.

use crate::camera::Camera;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, Object, Scene};
use std::f32::consts::TAU;

/// The point the demo cameras look at.
pub const LOOK_AT: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// Builds the demo world. `extra` is an optional loaded model shown up front.
///
/// Layout, seen from [`default_camera`] (at z = 9.5, looking towards -z):
/// a row of objects along x from -3.4 to 3.4 around z = 0 (cube, red sphere
/// at the centre of the view, gold ring), a chrome ball at (1.6, 1.9), the
/// extra model at (-1.4, 2.4), ten pillars on a circle of radius 11, and the
/// floor. Open floor that is still in view: x from -6 to 6 with z from 3 to 6,
/// and x beyond +-5 with z from -2 to 2.
pub fn build_scene(extra: Option<Mesh>) -> Scene {
    let mut s = Scene::default();
    let cube = s.add_mesh(Mesh::cube(1.0));
    let sphere = s.add_mesh(Mesh::uv_sphere(1.0, 32, 64));
    let torus = s.add_mesh(Mesh::torus(1.0, 0.35, 64, 32));
    let floor = s.add_mesh(Mesh::grid(120.0, 48));

    let orange = Material::shiny(Vec3::new(0.85, 0.28, 0.05), 0.4, 40.0);
    let red = Material::shiny(Vec3::new(0.62, 0.03, 0.05), 1.2, 120.0).reflective(0.06);
    let gold = Material::shiny(Vec3::new(0.95, 0.58, 0.1), 1.5, 60.0).reflective(0.18);
    let chrome = Material::shiny(Vec3::splat(0.05), 2.0, 200.0).reflective(0.75);
    let stone = Material::shiny(Vec3::new(0.45, 0.46, 0.5), 0.1, 16.0);
    let floor_material =
        Material::checker(Vec3::new(0.5, 0.48, 0.45), Vec3::new(0.11, 0.12, 0.14), 2.0).reflective(0.02);

    s.add(
        Object::new(cube, orange).named("orange cube").at(-3.4, 1.6, 0.0).scaled(1.6, 1.6, 1.6).spinning(0.5, 0.8, 0.0),
    );
    s.add(Object::new(sphere, red).named("red sphere").at(0.0, 1.2, -1.8).scaled(1.2, 1.2, 1.2));
    s.add(Object::new(torus, gold).named("gold ring").at(3.4, 1.6, 0.0).spinning(0.9, 0.3, 0.0));
    s.add(Object::new(sphere, chrome).named("chrome ball").at(1.6, 0.55, 1.9).scaled(0.55, 0.55, 0.55));

    for i in 0..10 {
        let a = i as f32 / 10.0 * TAU;
        let (x, z) = (a.cos() * 11.0, a.sin() * 11.0);
        let pillar = Object::new(cube, stone).named(&format!("pillar {i}"));
        s.add(pillar.at(x, 2.0, z).scaled(0.9, 4.0, 0.9).rotated(0.0, -a, 0.0));
        let top =
            Object::new(cube, Material::shiny(rainbow(i as f32 / 10.0), 0.6, 48.0)).named(&format!("pillar {i} top"));
        s.add(top.at(x, 4.6, z).scaled(0.6, 0.6, 0.6).spinning(0.0, 1.2, 0.0));
    }

    if let Some(mesh) = extra {
        let id = s.add_mesh(mesh.fit(2.2));
        let blue = Material::shiny(Vec3::new(0.1, 0.35, 0.85), 0.6, 40.0);
        s.add(Object::new(id, blue).named("loaded model").at(-1.4, 1.3, 2.4).spinning(0.0, 0.6, 0.0));
    }

    // The floor stays last (see `Scene::objects`). Add new objects above this line.
    s.add(Object::new(floor, floor_material).named("floor").no_shadow());
    s
}

/// Where the app and `shot` look from unless told otherwise.
pub fn default_camera() -> Camera {
    Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(LOOK_AT)
}

/// The camera `bench` uses at `time` seconds: circles the world at radius 10,
/// once every 4 pi (about 12.6) seconds.
pub fn orbit_camera(time: f32) -> Camera {
    let angle = time * 0.5;
    Camera::new(Vec3::new(angle.sin() * 10.0, 3.2, angle.cos() * 10.0)).looking_at(LOOK_AT)
}

/// A bright color around the color wheel (`t` from 0 to 1).
fn rainbow(t: f32) -> Vec3 {
    let channel = |offset: f32| {
        let x = ((t + offset) * TAU).cos() * 0.5 + 0.5;
        0.04 + 0.8 * x * x
    };
    Vec3::new(channel(0.0), channel(-1.0 / 3.0), channel(-2.0 / 3.0))
}
