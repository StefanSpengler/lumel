//! The built-in worlds and their cameras, used by the app and the tests: the
//! small demo world (the scene file `scenes/demo.scene`, built into the
//! program), the stress world (thousands of objects, made in code, to see
//! how the renderers cope with a game-sized scene), and the textured world
//! (the stress world with images, `textures.rs`, its four images made in
//! code). `World` is what `--scene` picks; each world has its cameras
//! (default, orbit) and `LOOK_AT`; the demo is `scenes/demo.scene`, built in
//! with `include_str!` (`DEMO_SCENE`).
//!
//! # How to change the demo world
//!
//! Edit `scenes/demo.scene` (then `format` it), and the cameras here
//! (`default_camera` must stay the scene's start, `LOOK_AT`; `bench`'s orbit).
//! `the_demo_scene_builds_exactly_the_world_the_code_built` pins the old
//! scene: change its `reference_demo` the same way. `tests/render.rs` expects
//! the red sphere in the middle of the default view and sky along the top
//! row; `tests/cli.rs` expects 25 objects with the floor last; the reference
//! pictures change (look, then accept).

use crate::camera::Camera;
use crate::control::script::WorldTag;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, Object, Scene};
use crate::scene_file::{self, SceneFile};
use std::f32::consts::TAU;
use std::path::Path;

mod textures;

pub use textures::{build_textured, images};

/// The point the demo cameras look at.
pub const LOOK_AT: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// Objects in the stress world unless told otherwise.
pub const STRESS_OBJECTS: usize = 10_000;

/// Which built-in world to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum World {
    /// The small demo world ([`build_scene`]).
    Demo,
    /// The stress world with this many objects ([`build_stress`]).
    Stress { objects: usize },
    /// The stress world with an image on every object ([`build_textured`]).
    Textured { objects: usize },
}

impl World {
    /// The name `--scene` takes.
    pub fn name(self) -> &'static str {
        match self {
            World::Demo => "demo",
            World::Stress { .. } => "stress",
            World::Textured { .. } => "textured",
        }
    }

    /// How an input script names this world (its `world` line).
    pub fn tag(self) -> WorldTag {
        match self {
            World::Demo => WorldTag::Demo,
            World::Stress { objects } => WorldTag::Stress { objects },
            World::Textured { objects } => WorldTag::Textured { objects },
        }
    }

    /// The world an input script names (`None`, no `world` line: the demo).
    pub fn from_tag(tag: Option<WorldTag>) -> World {
        match tag {
            None | Some(WorldTag::Demo) => World::Demo,
            Some(WorldTag::Stress { objects }) => World::Stress { objects },
            Some(WorldTag::Textured { objects }) => World::Textured { objects },
        }
    }

    /// The world's scene. `extra` (a loaded model) only goes into the demo.
    pub fn build(self, extra: Option<Mesh>) -> Scene {
        match self {
            World::Demo => build_scene(extra),
            World::Stress { objects } => build_stress(objects),
            World::Textured { objects } => build_textured(objects),
        }
    }

    /// The point the world's cameras look at.
    pub fn look_at(self) -> Vec3 {
        match self {
            World::Demo => LOOK_AT,
            World::Stress { .. } | World::Textured { .. } => STRESS_LOOK_AT,
        }
    }

    /// Where `shot`, `inspect` and the window look from unless told otherwise.
    pub fn default_camera(self) -> Camera {
        match self {
            World::Demo => default_camera(),
            World::Stress { .. } | World::Textured { .. } => {
                Camera::new(Vec3::new(0.0, 7.0, 14.0)).looking_at(STRESS_LOOK_AT)
            }
        }
    }

    /// The camera `bench` flies at `time` seconds.
    pub fn orbit_camera(self, time: f32) -> Camera {
        match self {
            World::Demo => orbit_camera(time),
            World::Stress { .. } | World::Textured { .. } => {
                // Circles the middle of the world at radius 24, once every 8 pi (about 25) seconds.
                let angle = time * 0.25;
                Camera::new(Vec3::new(angle.sin() * 24.0, 7.0, angle.cos() * 24.0)).looking_at(Vec3::new(0.0, 1.0, 0.0))
            }
        }
    }
}

/// The point the stress world's default camera looks at.
const STRESS_LOOK_AT: Vec3 = Vec3::new(0.0, 1.0, -12.0);
/// Metres between neighbouring objects in the stress world.
const STRESS_SPACING: f32 = 4.0;

/// A game-sized world: `objects` objects made from three shared meshes
/// (crates, pillars, balls and rings) in seven materials, on a square grid
/// 4 m apart with a little jitter, on a checkered floor. About three in
/// eight spin. Laid out from a hash of each object's number, so the same count
/// always gives the same world. 10,000 objects cover 400 x 400 m: from the
/// default camera most of them are behind it, beside it or lost in the fog,
/// and only the middle 60 x 60 m lies in the sun's shadow box.
pub fn build_stress(objects: usize) -> Scene {
    let mut s = Scene::default();
    s.env.shadow_radius = 30.0;
    let cube = s.add_mesh(Mesh::cube(1.0));
    let ball = s.add_mesh(Mesh::uv_sphere(1.0, 10, 20));
    let ring = s.add_mesh(Mesh::torus(0.6, 0.22, 20, 10));
    let side = (objects as f32).sqrt().ceil().max(1.0) as usize;
    let half = side as f32 * STRESS_SPACING * 0.5;
    let floor = s.add_mesh(Mesh::grid(half + 20.0, 64));
    let materials = [
        Material::shiny(Vec3::new(0.85, 0.28, 0.05), 0.4, 40.0),
        Material::shiny(Vec3::new(0.62, 0.03, 0.05), 1.2, 120.0).reflective(0.06),
        Material::shiny(Vec3::new(0.95, 0.58, 0.1), 1.5, 60.0).reflective(0.18),
        Material::shiny(Vec3::splat(0.05), 2.0, 200.0).reflective(0.75),
        Material::shiny(Vec3::new(0.45, 0.46, 0.5), 0.1, 16.0),
        Material::matte(Vec3::new(0.2, 0.5, 0.25)),
        Material::shiny(Vec3::new(0.1, 0.35, 0.85), 0.6, 40.0),
    ];
    for i in 0..objects {
        let n = i as u32;
        let (gx, gz) = ((i % side) as f32, (i / side) as f32);
        // Up to 0.6 m off the grid point: no object reaches past 1.1 m, so neighbours never touch.
        let x = (gx + 0.5) * STRESS_SPACING - half + (unit(n, 1) - 0.5) * 1.2;
        let z = (gz + 0.5) * STRESS_SPACING - half + (unit(n, 2) - 0.5) * 1.2;
        let size = 0.6 + unit(n, 3) * 0.6;
        let turn = unit(n, 4) * TAU;
        let material = materials[(hash(n, 5) % materials.len() as u32) as usize];
        let object = match hash(n, 6) % 8 {
            // Crates: a third of them float and spin.
            0..=2 if hash(n, 7) % 3 == 0 => {
                Object::new(cube, material).at(x, 1.2, z).scaled(size, size, size).spinning(0.4, 0.9, 0.0)
            }
            0..=2 => Object::new(cube, material).at(x, size * 0.5, z).scaled(size, size, size),
            // Pillars.
            3 => {
                let height = 2.5 + unit(n, 8) * 1.5;
                Object::new(cube, material).at(x, height * 0.5, z).scaled(0.7, height, 0.7)
            }
            // Balls resting on the floor.
            4 | 5 => Object::new(ball, material).at(x, size * 0.5, z).scaled(size * 0.5, size * 0.5, size * 0.5),
            // Rings, always spinning.
            _ => Object::new(ring, material).at(x, 1.3, z).spinning(0.0, 0.7, 0.5),
        };
        s.add(object.rotated(0.0, turn, 0.0));
    }
    let floor_material =
        Material::checker(Vec3::new(0.5, 0.48, 0.45), Vec3::new(0.11, 0.12, 0.14), 2.0).reflective(0.02);
    s.add(Object::new(floor, floor_material).named("floor").no_shadow());
    s
}

/// A well-mixed 32-bit hash of an object number and a salt.
fn hash(n: u32, salt: u32) -> u32 {
    let mut x = n.wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA77);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

/// A number from 0 to 1 (not 1) from [`hash`].
fn unit(n: u32, salt: u32) -> f32 {
    (hash(n, salt) >> 8) as f32 / (1u32 << 24) as f32
}

/// The demo world as a scene file, built into the program so it runs alone.
pub const DEMO_SCENE: &str = include_str!("../scenes/demo.scene");

/// The demo scene file, read from [`DEMO_SCENE`]. A test keeps it free of problems.
pub fn demo_scene_file() -> SceneFile {
    let (scene_file, problems) = scene_file::parse(DEMO_SCENE);
    assert!(problems.is_empty(), "scenes/demo.scene has problems: {problems:?}");
    scene_file
}

/// Builds the demo world from `scenes/demo.scene` (its comments describe the
/// layout). `extra` is an optional loaded model, shown up front at
/// (-1.4, 1.3, 2.4) just before the floor, which stays last.
pub fn build_scene(extra: Option<Mesh>) -> Scene {
    let mut s = demo_scene_file().build(Path::new(".")).expect("the demo scene loads no files");
    if let Some(mesh) = extra {
        let floor = s.objects.pop().expect("the demo world ends with its floor");
        let id = s.add_mesh(mesh.fit(2.2));
        let blue = Material::shiny(Vec3::new(0.1, 0.35, 0.85), 0.6, 40.0);
        s.add(Object::new(id, blue).named("loaded model").at(-1.4, 1.3, 2.4).spinning(0.0, 0.6, 0.0));
        s.objects.push(floor);
    }
    s
}

/// Where the app and `shot` look from unless told otherwise (the demo scene's start).
pub fn default_camera() -> Camera {
    Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(LOOK_AT)
}

/// The camera `bench` uses at `time` seconds: circles the world at radius 10,
/// once every 4 pi (about 12.6) seconds.
pub fn orbit_camera(time: f32) -> Camera {
    let angle = time * 0.5;
    Camera::new(Vec3::new(angle.sin() * 10.0, 3.2, angle.cos() * 10.0)).looking_at(LOOK_AT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The demo world as the code built it before it became a scene file.
    fn reference_demo(extra: Option<Mesh>) -> Scene {
        let rainbow = |t: f32| {
            let channel = |offset: f32| {
                let x = ((t + offset) * TAU).cos() * 0.5 + 0.5;
                0.04 + 0.8 * x * x
            };
            Vec3::new(channel(0.0), channel(-1.0 / 3.0), channel(-2.0 / 3.0))
        };
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        let sphere = s.add_mesh(Mesh::uv_sphere(1.0, 32, 64));
        let torus = s.add_mesh(Mesh::torus(1.0, 0.35, 64, 32));
        let floor = s.add_mesh(Mesh::grid(120.0, 48));
        let stone = Material::shiny(Vec3::new(0.45, 0.46, 0.5), 0.1, 16.0);
        let orange = Material::shiny(Vec3::new(0.85, 0.28, 0.05), 0.4, 40.0);
        s.add(
            Object::new(cube, orange)
                .named("orange cube")
                .at(-3.4, 1.6, 0.0)
                .scaled(1.6, 1.6, 1.6)
                .spinning(0.5, 0.8, 0.0),
        );
        let red = Material::shiny(Vec3::new(0.62, 0.03, 0.05), 1.2, 120.0).reflective(0.06);
        s.add(Object::new(sphere, red).named("red sphere").at(0.0, 1.2, -1.8).scaled(1.2, 1.2, 1.2));
        let gold = Material::shiny(Vec3::new(0.95, 0.58, 0.1), 1.5, 60.0).reflective(0.18);
        s.add(Object::new(torus, gold).named("gold ring").at(3.4, 1.6, 0.0).spinning(0.9, 0.3, 0.0));
        let chrome = Material::shiny(Vec3::splat(0.05), 2.0, 200.0).reflective(0.75);
        s.add(Object::new(sphere, chrome).named("chrome ball").at(1.6, 0.55, 1.9).scaled(0.55, 0.55, 0.55));
        for i in 0..10 {
            let a = i as f32 / 10.0 * TAU;
            let (x, z) = (a.cos() * 11.0, a.sin() * 11.0);
            let pillar = Object::new(cube, stone).named(&format!("pillar {i}"));
            s.add(pillar.at(x, 2.0, z).scaled(0.9, 4.0, 0.9).rotated(0.0, -a, 0.0));
            let top = Material::shiny(rainbow(i as f32 / 10.0), 0.6, 48.0);
            let top = Object::new(cube, top).named(&format!("pillar {i} top"));
            s.add(top.at(x, 4.6, z).scaled(0.6, 0.6, 0.6).spinning(0.0, 1.2, 0.0));
        }
        if let Some(mesh) = extra {
            let id = s.add_mesh(mesh.fit(2.2));
            let blue = Material::shiny(Vec3::new(0.1, 0.35, 0.85), 0.6, 40.0);
            s.add(Object::new(id, blue).named("loaded model").at(-1.4, 1.3, 2.4).spinning(0.0, 0.6, 0.0));
        }
        let floor_material =
            Material::checker(Vec3::new(0.5, 0.48, 0.45), Vec3::new(0.11, 0.12, 0.14), 2.0).reflective(0.02);
        s.add(Object::new(floor, floor_material).named("floor").no_shadow());
        s
    }

    #[test]
    fn the_demo_scene_builds_exactly_the_world_the_code_built() {
        let model = Mesh::uv_sphere(0.3, 4, 8);
        for extra in [None, Some(model)] {
            let (old, new) = (reference_demo(extra.clone()), build_scene(extra));
            assert_eq!(old.objects.len(), new.objects.len());
            let positions = |s: &Scene| -> Vec<Vec<Vec3>> {
                s.meshes().iter().map(|m| m.vertices.iter().map(|v| v.pos).collect()).collect()
            };
            assert!(positions(&old) == positions(&new), "the same meshes in the same order");
            for (a, b) in old.objects.iter().zip(&new.objects) {
                // -0 and 0 count as equal here: a turn of -0 draws the same as none.
                let same = (a.name == b.name && a.mesh == b.mesh && a.material == b.material)
                    && (a.position == b.position && a.rotation == b.rotation)
                    && (a.scale == b.scale && a.spin == b.spin && a.casts_shadow == b.casts_shadow);
                assert!(same, "{a:?}\n{b:?}");
            }
        }
        let scene_file = demo_scene_file();
        assert_eq!(scene_file.start_camera(), default_camera());
        assert_eq!(scene_file.look_at(), LOOK_AT);
        let file = DEMO_SCENE.replace("\r\n", "\n"); // however git checked it out
        assert_eq!(scene_file.to_text(), file, "the built-in file is saved in the fixed order");
    }

    #[test]
    fn the_stress_world_is_the_same_every_time_and_mostly_out_of_view() {
        let world = World::Stress { objects: 2_000 };
        let (a, b) = (world.build(None), world.build(None));
        assert_eq!(a.objects.len(), 2_001, "the objects asked for, then the floor");
        assert!(a.objects.iter().zip(&b.objects).all(|(x, y)| x.position == y.position && x.mesh == y.mesh));
        assert_eq!(a.meshes().len(), 4, "a few meshes shared by every object");
        let spinning = a.objects.iter().filter(|o| o.spin != Vec3::ZERO).count();
        assert!((600..900).contains(&spinning), "about three in eight spin: {spinning}");
        let in_shadow_box = (0..2_000).filter(|&i| a.env.in_shadow_box(a.object_bounds(i, 0.0).unwrap().center()));
        assert!(in_shadow_box.count() < 1_000, "much of the world lies outside the sun's shadow box");
    }

    #[test]
    fn stress_objects_never_overlap_their_neighbours() {
        let scene = build_stress(400);
        let boxes: Vec<_> = (0..400).map(|i| scene.object_bounds(i, 0.0).unwrap()).collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let apart = (a.center() - b.center()).length() > a.radius() + b.radius();
                let disjoint = a.max.x < b.min.x || b.max.x < a.min.x || a.max.z < b.min.z || b.max.z < a.min.z;
                assert!(apart || disjoint, "{a:?} and {b:?} touch");
            }
        }
    }
}
