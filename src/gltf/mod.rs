//! glTF 2.0 models (.gltf with its .bin and image files, or one .glb), read
//! by hand after the Khronos spec; comments cite the section that decides
//! each rule. A model becomes [`Part`]s: one Lumel mesh per material, every
//! node's transform baked in, in the model's own metres around its own
//! origin. glTF's axes are Lumel's (+Y up, right-handed, front faces
//! counter-clockwise, the asset's front facing +Z) and so is its UV origin
//! (top left), so nothing is flipped.
//!
//! Files: `json.rs` (a strict JSON reader), `fields.rs` (typed fields with
//! JSON paths in errors; Notes), `glb.rs` (the binary container), `data.rs`
//! (buffers, views, URIs, base64), `accessor.rs` (accessors: every component
//! type, normalized, strides, sparse), `nodes.rs` (the scene's node trees and
//! transforms), `looks.rs` (materials, textures, images; how metallic and
//! roughness map to Lumel's highlight), `primitives.rs` (triangles, normals,
//! winding, parts), `rig.rs` (a moving model's nodes, palette, clips and
//! per-part skins, and the skinning sum), `skin.rs` (reading nodes, skins and
//! JOINTS_0/WEIGHTS_0), `clips.rs` (reading animations), and tests:
//! `tests.rs` with `writer.rs` (models made in code), `fuzz.rs` (mutated
//! bytes), `hostile.rs` (overflowing transforms, huge key counts, accessors
//! used many times, buffer totals), `rig_tests.rs` (skins and clips).
//!
//! Supported: triangles, strips and fans; indexed or not; POSITION, NORMAL
//! (flat normals made when missing) and the textures' TEXCOORD_n; base
//! color, metallic/roughness, normal, occlusion and emissive factors and
//! PNG or JPEG textures (`looks.rs`); KHR_materials_emissive_strength and
//! KHR_materials_ior; double-sided materials; KHR_mesh_quantization; skins
//! (four joints per vertex) and animations of translation, rotation and
//! scale with STEP, LINEAR and CUBICSPLINE keys ([`Model::rig`];
//! `crate::anim` plays them). Read past with a note ([`Model::notes`],
//! which `check` lists): textures on a second UV set, alpha modes, samplers,
//! vertex colors, a second set of joints, morph targets and their
//! animation, cameras, and every other extension. A file that requires an
//! extension Lumel lacks is refused (§3.12 asks for that).
//!
//! # How a broken or hostile file fails
//!
//! Every problem is an `Err` naming its JSON path (`accessors[2].count: ...`)
//! or byte offset (`JSON byte 41: ...`, `GLB byte 24: ...`), never a panic:
//! ranges are checked in whole numbers before reading, buffers, accessors and
//! triangles are capped, each accessor is decoded once, placed vertices must
//! stay finite, node graphs must be trees, and JSON nesting is limited. `fuzz.rs` holds this up against thousands of mutated files.

mod accessor;
mod clips;
mod data;
#[cfg(test)]
mod examples;
mod fields;
#[cfg(test)]
mod figure;
#[cfg(test)]
mod fuzz;
mod glb;
#[cfg(test)]
mod hostile;
mod json;
mod looks;
mod nodes;
mod primitives;
mod rig;
#[cfg(test)]
mod rig_tests;
mod skin;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
pub mod writer;

pub use looks::{decode as decode_image, Look, ModelImage};
pub use primitives::{Part, MAX_TRIANGLES};
pub use rig::{Channel, Clip, Interp, Node, Path as ChannelPath, Rig, Skin, Trs};

use crate::math::Mat4;
use data::Data;
use fields::{list, object, string, Notes};
use json::Json;
use std::path::Path;

/// Extensions this reader follows; a file requiring any other is refused.
const SUPPORTED: [&str; 3] = ["KHR_mesh_quantization", "KHR_materials_emissive_strength", "KHR_materials_ior"];
/// The biggest .gltf or .glb file read, in bytes.
const MAX_FILE: u64 = 1 << 30;

/// A model read from a glTF file.
#[derive(Clone, Debug)]
pub struct Model {
    /// The meshes to draw, one per look (in the order the scene first uses them).
    pub parts: Vec<Part>,
    /// The materials' looks, then the default one (`Part::look` indexes this).
    pub looks: Vec<Look>,
    /// The images the looks show (`Look::image` indexes this).
    pub images: Vec<ModelImage>,
    /// What the file has that Lumel read past, one short phrase each.
    pub notes: Vec<String>,
    /// How many primitives had no normals (flat ones were made).
    pub flat_normals: usize,
    /// Its node tree, palette and clips, when the file has skins or
    /// animations (`rig.rs`); every part then has a [`Skin`].
    pub rig: Option<Rig>,
}

impl Model {
    /// Triangles over all parts.
    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.triangles.len()).sum()
    }
}

/// Whether a model path is glTF (.gltf or .glb, any case) rather than .obj.
pub fn is_gltf(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".gltf") || lower.ends_with(".glb")
}

/// Reads the model at `path` (its .bin and image files relative to it).
pub fn load(path: &Path) -> Result<Model, String> {
    let shown = path.display();
    let size = crate::assets::size(path).map_err(|e| format!("can't read {shown}: {e}"))?;
    if size > MAX_FILE {
        return Err(format!("{shown}: {size} bytes is more than the {MAX_FILE} a model may have"));
    }
    let bytes = crate::assets::read(path).map_err(|e| format!("can't read {shown}: {e}"))?;
    read(&bytes, Some(path.parent().unwrap_or(Path::new("")))).map_err(|e| format!("{shown}: {e}"))
}

/// The separate files (.bin, images) the .gltf or .glb in `bytes` reads,
/// relative to it, as its URIs name them (percent-decoded).
pub fn files(bytes: &[u8]) -> Result<Vec<String>, String> {
    let text = if glb::is_glb(bytes) { glb::split(bytes)?.0 } else { bytes };
    data::files(&json::parse(text)?)
}

/// Reads a model from the bytes of a .gltf or .glb file; `dir` is where its
/// other files are (`None`: everything must be inside the bytes).
pub fn read(bytes: &[u8], dir: Option<&Path>) -> Result<Model, String> {
    let (text, bin) = match glb::is_glb(bytes) {
        true => glb::split(bytes)?,
        false => (bytes, None),
    };
    let root = json::parse(text)?;
    if !matches!(root, Json::Obj(_)) {
        return Err("the JSON must be an object".into());
    }
    let mut notes = Notes::default();
    header(&root, &mut notes)?;
    let data = data::load(&root, bin, dir)?;
    let (mut looks, images) = looks::looks(&root, &data, dir, &mut notes)?;
    looks.push(looks::DEFAULT_LOOK);
    let placed = nodes::placed(&root, &mut notes)?;
    let (mut rig, bindings) = match skin::rigged(&root)? {
        true => skin::rig(&root, &data).map(|(r, b)| (Some(r), b))?,
        false => (None, Vec::new()),
    };
    let rest = rig.as_ref().map(Rig::rest_globals).unwrap_or_default();
    let rigging = rig.as_ref().map(|_| (&bindings[..], &rest[..]));
    let (mut parts, flat_normals) = primitives::parts(&root, &data, &placed, &looks, &mut notes, rigging)?;
    if parts.iter().all(|p| p.mesh.triangles.is_empty()) {
        return Err("nothing to draw: the scene has no mesh with triangles".into());
    }
    // A MASK material cut everywhere (`Look::hidden`) leaves nothing of its parts: said,
    // and an error when that is all of them (the model would be invisible).
    let before = parts.len();
    parts.retain(|p| !looks[p.look].hidden);
    if parts.iter().all(|p| p.mesh.triangles.is_empty()) {
        return Err("nothing to draw: every part's material is alphaMode MASK with its \
                    baseColorFactor alpha under alphaCutoff, so all of it is cut"
            .into());
    }
    if parts.len() < before {
        notes.add(format!("{} part(s) cut everywhere by alphaMode MASK (left out)", before - parts.len()));
    }
    if let Some(rig) = rig.as_mut() {
        rig.clips = clips::clips(&root, &mut accessor::Reads::new(&root, &data), rig, &mut notes)?;
        // The rest pose is drawn by the same sum as every other pose.
        let palette: Vec<Mat4> = rig.palette.iter().map(|&(n, offset)| rest[n as usize] * offset).collect();
        for part in parts.iter_mut() {
            let Some(skin) = part.skin.as_ref() else { continue };
            skin.place(&palette, &mut part.mesh.vertices);
            let finite = |v: &crate::mesh::Vertex| v.pos.x.is_finite() && v.pos.y.is_finite() && v.pos.z.is_finite();
            if !part.mesh.vertices.iter().all(finite) {
                return Err("a vertex is not a finite number once the rest pose places it".into());
            }
        }
    }
    Ok(Model { parts, looks, images, notes: notes.0, flat_normals, rig })
}

/// The asset's version (§3.2: `asset.version` 2.x) and its extensions.
fn header(root: &Json, notes: &mut Notes) -> Result<(), String> {
    let asset = object(root, "asset", "")?.ok_or("asset: is missing (every glTF file has one)")?;
    let version = string(asset, "version", "asset")?.ok_or("asset.version: is missing")?;
    if version.split('.').next() != Some("2") {
        return Err(format!("asset.version: {version}; only glTF 2 is supported"));
    }
    let names = |key: &str| -> Result<Vec<String>, String> {
        let Some(v) = root.get(key) else { return Ok(Vec::new()) };
        let items = v.items().ok_or(format!("{key}: must be an array of names"))?;
        items
            .iter()
            .map(
                |i| if let Json::Str(s) = i { Ok(s.clone()) } else { Err(format!("{key}: must be an array of names")) },
            )
            .collect()
    };
    for name in names("extensionsRequired")? {
        if !SUPPORTED.contains(&name.as_str()) {
            return Err(format!("extensionsRequired: the file needs {name}, which Lumel doesn't read"));
        }
    }
    for name in names("extensionsUsed")?.into_iter().filter(|n| !SUPPORTED.contains(&n.as_str())) {
        notes.add(format!("extension {name}"));
    }
    if !list(root, "cameras")?.is_empty() {
        notes.add("cameras".into());
    }
    Ok(())
}
