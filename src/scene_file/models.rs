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
//! normals), `model_heavy` (past [`HEAVY`] triangles) and
//! `too_many_texture_sizes` (a model image past the card's image sizes).

use super::{Problem, Property, SceneFile, SceneFileTextures, Shape};
use crate::gltf;
use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::render::sample::{arrays, usable, MAX_ARRAYS};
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
    if let Some(rig) = model.rig {
        // A model that moves keeps its rig and skins (`scene::rigged`).
        let parts = model.parts.into_iter().map(|p| {
            let skin = p.skin.unwrap_or_default();
            (p.mesh, material(&model.looks[p.look], first), skin)
        });
        return Ok(scene.add_rigged_model(parts.collect(), Arc::new(rig)));
    }
    let parts = model.parts.into_iter().map(|p| (p.mesh, material(&model.looks[p.look], first))).collect();
    Ok(scene.add_model(parts))
}

/// A glTF look as a Lumel material: the same metal/roughness model, so its
/// factors and maps carry over as they are; each image is `first` + its
/// index in the model's images.
pub fn material(look: &gltf::Look, first: u32) -> Material {
    let [r, g, b] = look.color;
    let [er, eg, eb] = look.emissive;
    let image = |map: Option<(usize, u32)>| map.map(|(i, _)| first + i as u32);
    let m = Material::matte(Vec3::new(r, g, b)).with(|f| {
        (f.metallic, f.roughness, f.reflectance) = (look.metallic, look.roughness, look.reflectance);
        (f.emissive, f.emissive_brightness) = (Vec3::new(er, eg, eb), look.emissive_strength);
        (f.normal_scale, f.occlusion_strength) = (look.normal_scale, look.occlusion_strength);
        let [normal, occlusion, metal_rough, emissive] = look.maps.map(image);
        (f.maps.normal, f.maps.occlusion, f.maps.metal_rough, f.maps.emissive) =
            (normal, occlusion, metal_rough, emissive);
    });
    match look.image {
        Some((image, _)) => m.textured(first + image as u32, [1.0, 1.0]),
        None => m,
    }
}

/// Whether the object's shape is a glTF model (its color defaults to white).
pub(super) fn is_gltf_shape(shape: Option<&Shape>) -> bool {
    matches!(shape, Some(Shape::Model(path)) if gltf::is_gltf(path))
}

/// The problems of every model the scene uses, each at the first line naming
/// it. `textures` are the scene file's own images, which the card holds first.
pub(super) fn problems(scene_file: &SceneFile, dir: &Path, textures: &SceneFileTextures) -> Vec<Problem> {
    let mut seen: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    // Each model image that decoded: the line, the model and image names, the image.
    let mut images: Vec<(usize, &str, String, Texture)> = Vec::new();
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
        let decoded = model.images.into_iter().filter_map(|i| Some((p.line, path.as_str(), i.name, i.texture.ok()?)));
        images.extend(decoded);
    }
    // In the order `add` puts them in `Scene::textures`: after the scene file's.
    let empty = Texture { mips: Vec::new() };
    let own = textures.images.iter().map(|i| i.texture.as_ref().unwrap_or(&empty));
    let (places, _) = arrays(own.chain(images.iter().map(|i| &i.3)));
    let first = textures.images.len();
    for (k, (line, path, name, image)) in images.iter().enumerate() {
        if places[first + k].is_some() || !usable(image) {
            continue;
        }
        found.push(Problem {
            line: *line,
            kind: "too_many_texture_sizes",
            what: format!(
                "model {path} image {name} is one image size more than the {MAX_ARRAYS} the graphics card holds, \
                 so it shows a magenta and black checker"
            ),
            fix: "give it the width and height of another image of the scene".into(),
            error: false,
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::read;

    #[test]
    fn a_model_image_past_the_cards_image_sizes_is_a_warning() {
        let dir = std::env::temp_dir().join(format!("lumel-model-sizes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 16 scene images of 16 sizes fill the card's arrays; the model's 4x4 image is a 17th size.
        let mut scene = String::from("lumel scene 1\nobject ship\n  shape model ship.glb\n");
        for i in 0..16u32 {
            let png = crate::png::encode_rgba(i + 1, 1, &vec![[255; 4]; i as usize + 1]);
            std::fs::write(dir.join(format!("t{i}.png")), png).unwrap();
            scene.push_str(&format!("object box {i}\n  shape box\n  texture t{i}.png\n"));
        }
        std::fs::write(dir.join("ship.glb"), crate::gltf::tests::textured_cube().glb()).unwrap();
        std::fs::write(dir.join("sizes.scene"), scene).unwrap();
        let (_, problems) = read(dir.join("sizes.scene").to_str().unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let found = problems.iter().find(|p| p.kind == "too_many_texture_sizes");
        assert!(found.is_some_and(|p| p.line == 3 && p.what.contains("model ship.glb")), "{problems:?}");
    }
}
