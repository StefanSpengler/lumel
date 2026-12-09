//! Turning a scene file into what the renderers draw: a [`Scene`] with every
//! object that has a shape (in file order, objects with the same shape
//! sharing one mesh), each object's parts for the game to run, and the
//! scene's cameras.

use super::views::layer_bits;
use super::{Property, SceneFile, SceneFileObject, SceneFileTextures, Shape, Start, Surface};
use crate::camera::Camera;
use crate::collision::CollideAs;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, MeshId, Object, Scene, Slide};
use std::path::Path;

/// Base color of an object without a color or checker line.
pub const DEFAULT_COLOR: Vec3 = Vec3::splat(0.8);
/// Where a scene without a start line starts (the demo's camera).
const DEFAULT_START: Start = Start::Look { position: Vec3::new(0.0, 3.2, 9.5), target: Vec3::new(0.0, 1.0, 0.0) };
/// How far ahead of a start given as angles its look point is, in metres.
const LOOK_DISTANCE: f32 = 10.0;

/// One object of a scene, built: what it draws as and the parts that act
/// while the game runs (spin and mover are already in `object`).
#[derive(Clone, Debug)]
pub struct Built {
    pub name: String,
    /// Its `at` (also where a spawner puts its copies).
    pub at: Vec3,
    /// `None` without a shape: it is not drawn and can't be touched.
    pub object: Option<Object>,
    /// Collectible, kill, trigger, spawner and template lines, in file order.
    pub parts: Vec<Property>,
    /// What a walking player collides with it as; `None` if it isn't solid.
    /// A template has its copies' (it is never in the world itself).
    pub solid: Option<CollideAs>,
}

impl Built {
    pub fn is_template(&self) -> bool {
        self.parts.contains(&Property::Template)
    }
}

impl SceneFile {
    /// Every object, in file order, and a scene holding the meshes they use
    /// (objects with the same shape share one) but no objects yet. `dir` is
    /// the folder model paths are relative to (the scene file's folder).
    /// Errors name the line of the shape.
    pub fn build_objects(&self, dir: &Path) -> Result<(Scene, Vec<Built>), String> {
        self.build_objects_with(dir, &SceneFileTextures::load(self, dir))
    }

    /// [`SceneFile::build_objects`] with the scene's images already read
    /// (`textures`, a load of this scene), so no image file is read again.
    pub fn build_objects_with(&self, dir: &Path, textures: &SceneFileTextures) -> Result<(Scene, Vec<Built>), String> {
        let mut scene = Scene::default();
        crate::game::scene_props::apply_lines(&self.scene_values(), &mut scene.env);
        scene.textures = textures.scene_textures();
        let mut made: Vec<(&Shape, MeshId)> = Vec::new();
        let mut built = Vec::new();
        let layer_names = self.every_layer_name();
        if layer_names.len() > crate::scene::MAX_LAYERS {
            let (most, extra) = (crate::scene::MAX_LAYERS, &layer_names[crate::scene::MAX_LAYERS]);
            return Err(format!(
                "'{extra}' is layer name {} with the pieces placed, but a scene can have {most}",
                most + 1
            ));
        }
        scene.layers = layer_names.clone();
        // An object with a parent line: its place is in its parent's frame (`pieces.rs`).
        let places = super::pieces::world_places(&self.objects);
        for (index, object) in self.objects.iter().enumerate() {
            let shape = object.properties.iter().find_map(|p| match &p.value {
                Property::Shape(shape) => Some((p.line, shape)),
                _ => None,
            });
            let mesh = match shape {
                None => None,
                Some((line, shape)) => Some(match made.iter().find(|(s, _)| *s == shape) {
                    Some(&(_, id)) => id,
                    None => {
                        let id = add_shape(&mut scene, shape, dir, &textures.models)
                            .map_err(|e| format!("line {line}: {e}"))?;
                        made.push((shape, id));
                        id
                    }
                }),
            };
            let mut at = object.get(|p| if let Property::At(v) = p { Some(*v) } else { None }).unwrap_or(Vec3::ZERO);
            let parts = object.properties.iter().map(|p| &p.value);
            let parts =
                parts.filter(|p| p.is_part()).filter(|p| !matches!(p, Property::Spin(_) | Property::Mover { .. }));
            let parts = parts.cloned().collect();
            let mut drawn = mesh.map(|m| {
                let worn = wearing(object_of(object, m), object, textures.objects[index]);
                mapped(worn, object, textures.maps[index])
            });
            if let Some((world, turn, size)) = places[index] {
                at = world;
                if let Some(o) = drawn.as_mut() {
                    // Hanging from its parent, its own mover stops (as attaching does).
                    (o.position, o.rotation, o.scale, o.slide) = (world, turn, size, None);
                }
            }
            let layers =
                object.get(|p| if let Property::Layer(l) = p { Some(layer_bits(&layer_names, l)) } else { None });
            let drawn = drawn.map(|o| Object { layers: layers.unwrap_or(crate::scene::DEFAULT_LAYER), ..o });
            built.push(Built {
                name: object.name.clone(),
                at,
                object: drawn,
                parts,
                solid: object.copies_collide_as(),
            });
        }
        Ok((scene, built))
    }

    /// The world at the start as a scene: every object with a shape that is
    /// not a template, in file order. See [`SceneFile::build_objects`].
    pub fn build(&self, dir: &Path) -> Result<Scene, String> {
        let (mut scene, built) = self.build_objects(dir)?;
        for b in built.into_iter().filter(|b| !b.is_template()) {
            if let Some(object) = b.object {
                scene.add(object);
            }
        }
        Ok(scene)
    }

    /// The scene's property lines as (property, value), in file order.
    pub fn scene_values(&self) -> Vec<(crate::control::command::SceneValue, crate::control::command::Value)> {
        self.scene_lines.iter().map(|l| l.value.clone()).collect()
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

/// Adds the mesh of `shape` to `scene` (a model file is read relative to `dir`, `models.rs`).
fn add_shape(scene: &mut Scene, shape: &Shape, dir: &Path, models: &super::models::Models) -> Result<MeshId, String> {
    let mesh = match shape {
        Shape::Box => Mesh::cube(1.0),
        Shape::Ball { rings, segments } => Mesh::uv_sphere(1.0, *rings as usize, *segments as usize),
        Shape::Ring { thickness, rings, sides } => Mesh::torus(1.0, *thickness, *rings as usize, *sides as usize),
        Shape::Grid { reach, cells } => Mesh::grid(*reach, *cells as usize),
        Shape::Model(path) => return super::models::add(scene, path, dir, models),
    };
    Ok(scene.add_mesh(mesh))
}

/// `object` showing the image `surface` names (`Scene::textures` holds
/// [`SceneFileTextures::images`] in the same order), white unless a color line
/// tints it. An image that can't be read is an empty texture there, so both
/// renderers draw the magenta and black checker for it.
fn wearing(mut object: Object, o: &SceneFileObject, surface: Option<Surface>) -> Object {
    if let Some(s) = surface {
        if o.get(|p| if let Property::Color(c) = p { Some(*c) } else { None }).is_none() {
            object.material.color = Vec3::ONE;
        }
        object.material = object.material.textured(s.image as u32, s.tile);
    }
    object
}

/// `object` with the finish maps `maps` names (images in `Scene::textures`
/// as for [`wearing`]; one that can't be read is left out when drawn), at
/// the object's `tile`.
fn mapped(mut object: Object, o: &SceneFileObject, maps: [Option<usize>; 4]) -> Object {
    if maps.iter().any(Option::is_some) {
        let tile = o.get(|p| if let Property::Tile { u, v } = p { Some([*u, *v]) } else { None });
        let image = |i: Option<usize>| i.map(|i| i as u32);
        let f = object.material.finish_mut();
        f.maps.tile = tile.unwrap_or([1.0, 1.0]);
        (f.maps.normal, f.maps.occlusion) = (image(maps[0]), image(maps[1]));
        (f.maps.metal_rough, f.maps.emissive) = (image(maps[2]), image(maps[3]));
    }
    object
}

fn object_of(o: &SceneFileObject, mesh: MeshId) -> Object {
    let color = o.get(|p| if let Property::Color(c) = p { Some(*c) } else { None });
    // A glTF model's own colors show through white (its color tints them).
    let shape = o.get(|p| if let Property::Shape(s) = p { Some(s.clone()) } else { None });
    let default = if super::models::is_gltf_shape(shape.as_ref()) { Vec3::ONE } else { DEFAULT_COLOR };
    let mut material =
        match o.get(|p| if let Property::Checker { a, b, tile } = p { Some((*a, *b, *tile)) } else { None }) {
            Some((a, b, tile)) => Material::checker(a, b, tile),
            None => Material::matte(color.unwrap_or(default)),
        };
    // The old `shiny` line, mapped onto roughness and reflectance (`scene::legacy_shiny`); the
    // finish lines below come after it, so a file writing both gets its own numbers.
    if let Some((strength, power)) =
        o.get(|p| if let Property::Shiny { strength, power } = p { Some((*strength, *power)) } else { None })
    {
        let (roughness, reflectance) = crate::scene::legacy_shiny(strength, power);
        material = material.with(|f| (f.roughness, f.reflectance) = (roughness, reflectance));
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
    // A waiting mover waits for a trigger; any other runs back and forth from the clock's zero, like spin.
    object.slide = o.get(|p| match *p {
        Property::Mover { to, seconds, waiting } => {
            let since = (!waiting).then_some(0.0);
            Some(Box::new(Slide { to, seconds, repeat: !waiting, done: 0.0, since, turn: None }))
        }
        _ => None,
    });
    if o.get(|p| if let Property::Shadow(on) = p { Some(*on) } else { None }) == Some(false) {
        object = object.no_shadow();
    }
    // Opacity, shadow-opacity, order and the finish lines: as the property table sets them.
    for p in &o.properties {
        if let Property::Look { prop, value } = &p.value {
            if let crate::game::props::Setter::Object(set) = crate::game::props::row(*prop).set {
                set(&mut object, value, 0.0);
            }
        }
    }
    object
}
