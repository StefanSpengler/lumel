//! Turning a level into what the renderers draw: a [`Scene`] with every
//! object that has a shape (in file order, objects with the same shape
//! sharing one mesh), and the level's cameras.

use super::{Level, LevelObject, Property, Shape, Start};
use crate::camera::Camera;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, MeshId, Object, Scene};
use std::path::Path;

/// Base color of an object without a color or checker line.
pub const DEFAULT_COLOR: Vec3 = Vec3::splat(0.8);
/// Where a level without a start line starts (the demo's camera).
const DEFAULT_START: Start = Start::Look { position: Vec3::new(0.0, 3.2, 9.5), target: Vec3::new(0.0, 1.0, 0.0) };
/// How far ahead of a start given as angles its look point is, in metres.
const LOOK_DISTANCE: f32 = 10.0;

impl Level {
    /// The world at the start. `dir` is the folder model paths are relative
    /// to (the level file's folder). Errors name the line of the shape.
    pub fn build(&self, dir: &Path) -> Result<Scene, String> {
        let mut scene = Scene::default();
        let mut made: Vec<(&Shape, MeshId)> = Vec::new();
        for object in &self.objects {
            let shape = object.properties.iter().find_map(|p| match &p.value {
                Property::Shape(shape) => Some((p.line, shape)),
                _ => None,
            });
            let Some((line, shape)) = shape else { continue };
            let mesh = match made.iter().find(|(s, _)| *s == shape) {
                Some(&(_, id)) => id,
                None => {
                    let id = scene.add_mesh(mesh(shape, dir).map_err(|e| format!("line {line}: {e}"))?);
                    made.push((shape, id));
                    id
                }
            };
            scene.add(object_of(object, mesh));
        }
        Ok(scene)
    }

    fn start_or_default(&self) -> Start {
        self.start.as_ref().map_or(DEFAULT_START, |s| s.value)
    }

    /// Where the camera starts.
    pub fn start_camera(&self) -> Camera {
        match self.start_or_default() {
            Start::Angles { position, yaw, pitch } => {
                let mut camera = Camera::new(position);
                camera.rotate(yaw, pitch);
                camera
            }
            Start::Look { position, target } => Camera::new(position).looking_at(target),
        }
    }

    /// The point the start camera looks at (`--camera` without `--look` turns to it).
    pub fn look_at(&self) -> Vec3 {
        match self.start_or_default() {
            Start::Angles { position, .. } => position + self.start_camera().forward() * LOOK_DISTANCE,
            Start::Look { target, .. } => target,
        }
    }

    /// The camera `bench` flies at `time` seconds: circles the look point at
    /// the start's height and distance, once every 4 pi (about 12.6) seconds.
    pub fn orbit_camera(&self, time: f32) -> Camera {
        let (start, center) = (self.start_camera().position, self.look_at());
        let radius = Vec3::new(start.x - center.x, 0.0, start.z - center.z).length().max(1.0);
        let angle = time * 0.5;
        let position = Vec3::new(center.x + angle.sin() * radius, start.y, center.z + angle.cos() * radius);
        Camera::new(position).looking_at(center)
    }
}

fn mesh(shape: &Shape, dir: &Path) -> Result<Mesh, String> {
    Ok(match shape {
        Shape::Box => Mesh::cube(1.0),
        Shape::Ball { rings, segments } => Mesh::uv_sphere(1.0, *rings as usize, *segments as usize),
        Shape::Ring { thickness, rings, sides } => Mesh::torus(1.0, *thickness, *rings as usize, *sides as usize),
        Shape::Grid { reach, cells } => Mesh::grid(*reach, *cells as usize),
        Shape::Model(path) => Mesh::load_obj(&dir.join(path).to_string_lossy())?.fit(1.0),
    })
}

fn object_of(o: &LevelObject, mesh: MeshId) -> Object {
    let color = o.get(|p| if let Property::Color(c) = p { Some(*c) } else { None });
    let mut material =
        match o.get(|p| if let Property::Checker { a, b, tile } = p { Some((*a, *b, *tile)) } else { None }) {
            Some((a, b, tile)) => Material::checker(a, b, tile),
            None => Material::matte(color.unwrap_or(DEFAULT_COLOR)),
        };
    if let Some((strength, power)) =
        o.get(|p| if let Property::Shiny { strength, power } = p { Some((*strength, *power)) } else { None })
    {
        (material.specular, material.shininess) = (strength, power);
    }
    if let Some(r) = o.get(|p| if let Property::Reflect(r) = p { Some(*r) } else { None }) {
        material = material.reflective(r);
    }
    let mut object = Object::new(mesh, material).named(&o.name);
    let vec = |keyword: &str| {
        o.get(|p| match p {
            Property::At(v) | Property::Size(v) | Property::Turn(v) | Property::Spin(v) if p.keyword() == keyword => {
                Some(*v)
            }
            _ => None,
        })
    };
    object.position = vec("at").unwrap_or(object.position);
    object.scale = vec("size").unwrap_or(object.scale);
    object.rotation = vec("turn").unwrap_or(object.rotation);
    object.spin = vec("spin").unwrap_or(object.spin);
    if o.get(|p| if let Property::Shadow(on) = p { Some(*on) } else { None }) == Some(false) {
        object = object.no_shadow();
    }
    object
}
