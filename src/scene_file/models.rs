//! Model files in scenes (`shape model FILE`). An .obj becomes one mesh,
//! fitted to 1 m. A glTF file (.gltf or .glb, read by `crate::gltf`) keeps
//! its size in metres and its origin (glTF's unit is the metre, §3.4, and an
//! artist places the origin on purpose: it is where `at` puts the model and
//! what it turns around) and becomes a model with parts (`scene::model`):
//! one drawn part per material, all moving as the one object, so scripts
//! see one object with one box. Its images go into `Scene::textures` after
//! the scene file's own.
//!
//! `check` (and so `doctor`) loads each model once and reports: an error
//! `broken_model` with the reason and where in the file (JSON path or byte),
//! and warnings `model_ignores` (what Lumel draws without), `model_image` (an
//! image that shows the magenta checker), `model_flat_normals` (made flat
//! normals) and `model_heavy` (past [`HEAVY`] triangles).

use super::{Problem, Property, SceneFile, Shape};
use crate::gltf;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::scene::{Material, MeshId, Scene};
use crate::texture::Texture;
use std::path::Path;
use std::sync::Arc;

/// Triangles past which `check` warns that a model is heavy.
pub const HEAVY: usize = 200_000;

/// Adds the model at `path` (relative to `dir`) to `scene`; the mesh id objects use.
pub(super) fn add(scene: &mut Scene, path: &str, dir: &Path) -> Result<MeshId, String> {
    let file = dir.join(path);
    if !gltf::is_gltf(path) {
        return Ok(scene.add_mesh(Mesh::load_obj(&file.to_string_lossy())?.fit(1.0)));
    }
    let model = gltf::load(&file)?;
    let first = scene.textures.len() as u32;
    let missing = Arc::new(Texture { mips: Vec::new() });
    let images = model.images.iter().map(|i| i.texture.clone().map_or_else(|_| missing.clone(), Arc::new));
    scene.textures.extend(images);
    let parts = model.parts.into_iter().map(|p| (p.mesh, material(&model.looks[p.look], first))).collect();
    Ok(scene.add_model(parts))
}

/// A glTF look as a Lumel material (`gltf::Look::highlight` says how);
/// its image is `first` + its index in the model's images.
pub fn material(look: &gltf::Look, first: u32) -> Material {
    let (specular, shininess, reflectivity) = look.highlight();
    let [r, g, b] = look.color;
    let m = Material { reflectivity, ..Material::shiny(Vec3::new(r, g, b), specular, shininess) };
    match look.image {
        Some((image, _)) => m.textured(first + image as u32, [1.0, 1.0]),
        None => m,
    }
}

/// Whether the object's shape is a glTF model (its color defaults to white).
pub(super) fn is_gltf_shape(shape: Option<&Shape>) -> bool {
    matches!(shape, Some(Shape::Model(path)) if gltf::is_gltf(path))
}

/// The problems of every model the scene uses, each at the first line naming it.
pub(super) fn problems(scene_file: &SceneFile, dir: &Path) -> Vec<Problem> {
    let mut seen: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for p in scene_file.objects.iter().flat_map(|o| &o.properties) {
        let Property::Shape(Shape::Model(path)) = &p.value else { continue };
        if seen.contains(&path.as_str()) {
            continue;
        }
        seen.push(path);
        let mut say = |kind, what: String, fix: &str, error| {
            found.push(Problem { line: p.line, kind, what, fix: fix.into(), error });
        };
        let file = dir.join(path);
        if !gltf::is_gltf(path) {
            if let Err(e) = Mesh::load_obj(&file.to_string_lossy()) {
                say("broken_model", e, "fix the path (relative to the scene file) or the file", true);
            }
            continue;
        }
        let model = match gltf::load(&file) {
            Ok(model) => model,
            Err(e) => {
                // The message names the file and where in it (a JSON path or a byte).
                let fix = "fix the path, re-export it as glTF 2.0 (a .glb is one file), or fix the place named";
                say("broken_model", e, fix, true);
                continue;
            }
        };
        if !model.notes.is_empty() {
            let what = format!("model {path} has things Lumel draws without: {}", model.notes.join("; "));
            say("model_ignores", what, "nothing to do if it looks right; else bake them into the base color", false);
        }
        for image in model.images.iter().filter_map(|i| Some((&i.name, i.texture.as_ref().err()?))) {
            let what = format!(
                "model {path} image {} can't be used ({}), so it shows a magenta and black checker",
                image.0, image.1
            );
            say("model_image", what, "save it as PNG or baseline JPEG, each side at most 4096", false);
        }
        if model.flat_normals > 0 {
            let what = format!("model {path} has {} primitive(s) without normals, so they are drawn faceted (flat normals made, as glTF asks)", model.flat_normals);
            say("model_flat_normals", what, "export it with normals for smooth shading", false);
        }
        let triangles = model.triangles();
        if triangles > HEAVY {
            let what = format!("model {path} has {triangles} triangles; every copy costs that much to draw");
            say("model_heavy", what, "use a lighter version (decimate it in the modelling tool)", false);
        }
    }
    found
}
