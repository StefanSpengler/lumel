//! Materials, textures and images (glTF 2.0 §3.8, §3.9): what each part
//! looks like. Read: `pbrMetallicRoughness` base color factor and texture
//! (with its `texCoord` set), metallic and roughness factors, the emissive
//! factor with `KHR_materials_emissive_strength`, `KHR_materials_ior` (as
//! reflectance), `doubleSided`. They are Lumel's own material model (glTF
//! Appendix B, `render::brdf`), so they map one to one. Everything else is
//! noted and drawn without it (normal, occlusion, emissive and metal/roughness
//! textures, alpha modes, samplers other than
//! repeat + smooth, which Lumel always uses). Images are PNG (the `png`
//! module) or JPEG (the `jpeg` module), found by their first bytes; one that
//! can't be decoded is an `Err` the part shows as the missing-image checker.

use super::data::{uri_bytes, Data};
use super::fields::{index, list, number, numbers, object, string, uint, Notes};
use super::json::Json;
use crate::texture::Texture;
use std::path::Path;

/// How one material looks, in glTF's terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Base color factor, linear RGB.
    pub color: [f32; 3],
    /// The base color image: an index into `Model::images`, and its UV set.
    pub image: Option<(usize, u32)>,
    /// Metallic and roughness factors (§3.9.2), Lumel's own meaning too.
    pub metallic: f32,
    pub roughness: f32,
    /// Lumel's reflectance from the `KHR_materials_ior` index of refraction:
    /// glTF's dielectric F0 is `((ior - 1) / (ior + 1))^2` and Lumel's is
    /// `0.16 x reflectance^2`, so 1.5 (the default, F0 4%) is 0.5.
    pub reflectance: f32,
    /// `emissiveFactor` (linear RGB) times `KHR_materials_emissive_strength`.
    pub emissive: [f32; 3],
    pub emissive_strength: f32,
    /// Both sides are drawn (the part gets a back copy of every triangle).
    pub double_sided: bool,
}

/// The default material (§3.9.6): white, metallic 1, roughness 1, one-sided.
pub const DEFAULT_LOOK: Look = Look {
    color: [1.0; 3],
    image: None,
    metallic: 1.0,
    roughness: 1.0,
    reflectance: 0.5,
    emissive: [0.0; 3],
    emissive_strength: 1.0,
    double_sided: false,
};

/// Lumel's reflectance for index of refraction `ior` (see [`Look::reflectance`]);
/// glTF allows 1 (no reflection) up, and 0 meaning "infinite" (F0 1).
pub fn reflectance_of_ior(ior: f32) -> f32 {
    if ior == 0.0 {
        return 1.0;
    }
    let f0 = ((ior - 1.0) / (ior + 1.0)) * ((ior - 1.0) / (ior + 1.0));
    (f0 / 0.16).sqrt().min(1.0)
}

/// One image a base color texture uses: where it came from, and its texture
/// or why it couldn't be read.
#[derive(Clone, Debug)]
pub struct ModelImage {
    /// `images[N]` and its file name, if it has one (for messages).
    pub name: String,
    pub texture: Result<Texture, String>,
}

/// Every material's look (in `materials` order) and the images they use.
pub fn looks(
    root: &Json,
    data: &Data,
    dir: Option<&Path>,
    notes: &mut Notes,
) -> Result<(Vec<Look>, Vec<ModelImage>), String> {
    let (textures, images, samplers) = (list(root, "textures")?, list(root, "images")?, list(root, "samplers")?);
    let mut used: Vec<(Result<usize, usize>, ModelImage)> = Vec::new();
    let mut looks = Vec::new();
    for (m, material) in list(root, "materials")?.iter().enumerate() {
        let path = format!("materials[{m}]");
        let mut look = DEFAULT_LOOK;
        if let Some(pbr) = object(material, "pbrMetallicRoughness", &path)? {
            let p = format!("{path}.pbrMetallicRoughness");
            if let Some(c) = numbers::<4>(pbr, "baseColorFactor", &p)? {
                if c.iter().any(|v| !(0.0..=1.0).contains(v)) {
                    return Err(format!("{p}.baseColorFactor: each must be from 0 to 1"));
                }
                look.color = [c[0] as f32, c[1] as f32, c[2] as f32];
            }
            look.metallic = unit(pbr, "metallicFactor", &p)?.unwrap_or(1.0);
            look.roughness = unit(pbr, "roughnessFactor", &p)?.unwrap_or(1.0);
            if let Some(info) = object(pbr, "baseColorTexture", &p)? {
                let ip = format!("{p}.baseColorTexture");
                let t =
                    index(info, "index", &ip, textures.len(), "texture")?.ok_or(format!("{ip}.index: is missing"))?;
                let set = uint(info, "texCoord", &ip)?.unwrap_or(0).min(u32::MAX as u64) as u32;
                // Keyed by the image, or by the texture when it has no image.
                let source = texture_source(&textures[t], t, samplers, images.len(), notes)?.ok_or(t);
                let at = match used.iter().position(|(i, _)| *i == source) {
                    Some(at) => at,
                    None => {
                        let made = match source {
                            Ok(i) => image(&images[i], i, data, dir)?,
                            Err(t) => ModelImage {
                                name: format!("textures[{t}]"),
                                texture: Err("it has no PNG or JPEG source (only an extension's)".into()),
                            },
                        };
                        used.push((source, made));
                        used.len() - 1
                    }
                };
                look.image = Some((at, set));
            }
            if pbr.get("metallicRoughnessTexture").is_some() {
                notes.add("metal/roughness textures (their factors are used)".into());
            }
        }
        for (key, note) in [("normalTexture", "normal maps"), ("occlusionTexture", "occlusion maps")] {
            if material.get(key).is_some() {
                notes.add(note.into());
            }
        }
        if let Some(e) = numbers::<3>(material, "emissiveFactor", &path)? {
            if e.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return Err(format!("{path}.emissiveFactor: each must be from 0 to 1"));
            }
            look.emissive = [e[0] as f32, e[1] as f32, e[2] as f32];
        }
        if material.get("emissiveTexture").is_some() {
            notes.add("emissive textures (the emissive factor is used)".into());
        }
        if let Some(ext) = object(material, "extensions", &path)? {
            let ep = format!("{path}.extensions");
            if let Some(s) = object(ext, "KHR_materials_emissive_strength", &ep)? {
                let sp = format!("{ep}.KHR_materials_emissive_strength");
                match number(s, "emissiveStrength", &sp)? {
                    Some(n) if !(0.0..=100_000.0).contains(&n) => {
                        return Err(format!("{sp}.emissiveStrength: {n} must be from 0 to 100000"))
                    }
                    Some(n) => look.emissive_strength = n as f32,
                    None => {}
                }
            }
            if let Some(i) = object(ext, "KHR_materials_ior", &ep)? {
                let ip = format!("{ep}.KHR_materials_ior");
                match number(i, "ior", &ip)? {
                    Some(n) if n != 0.0 && !(1.0..=10.0).contains(&n) => {
                        return Err(format!("{ip}.ior: {n} must be 0 or from 1 to 10"))
                    }
                    Some(n) => look.reflectance = reflectance_of_ior(n as f32),
                    None => {}
                }
            }
        }
        match string(material, "alphaMode", &path)?.unwrap_or("OPAQUE") {
            "OPAQUE" => {}
            "MASK" | "BLEND" => notes.add("see-through materials (alphaMode MASK and BLEND are drawn opaque)".into()),
            other => return Err(format!("{path}.alphaMode: '{other}' must be OPAQUE, MASK or BLEND")),
        }
        look.double_sided = super::fields::boolean(material, "doubleSided", &path)?.unwrap_or(false);
        looks.push(look);
    }
    Ok((looks, used.into_iter().map(|(_, image)| image).collect()))
}

/// A number from 0 to 1.
fn unit(v: &Json, key: &str, path: &str) -> Result<Option<f32>, String> {
    match number(v, key, path)? {
        Some(n) if !(0.0..=1.0).contains(&n) => Err(format!("{path}.{key}: {n} must be from 0 to 1")),
        n => Ok(n.map(|n| n as f32)),
    }
}

/// The image texture `t` shows, noting a sampler Lumel can't follow.
fn texture_source(
    texture: &Json,
    t: usize,
    samplers: &[Json],
    images: usize,
    notes: &mut Notes,
) -> Result<Option<usize>, String> {
    let path = format!("textures[{t}]");
    if let Some(s) = index(texture, "sampler", &path, samplers.len(), "sampler")? {
        // §3.8.4: wrap 10497 is REPEAT (the default), filter 9728 is NEAREST.
        let s = &samplers[s];
        let repeat = |key: &str| s.get(key).map_or(true, |v| *v == Json::Num(10497.0));
        let nearest = [("magFilter", 9728.0), ("minFilter", 9728.0), ("minFilter", 9984.0), ("minFilter", 9986.0)]
            .iter()
            .any(|(key, code)| s.get(key) == Some(&Json::Num(*code)));
        if !repeat("wrapS") || !repeat("wrapT") || nearest {
            notes.add("texture samplers other than repeat and smooth (drawn repeating and smooth)".into());
        }
    }
    index(texture, "source", &path, images, "image")
}

/// Reads and decodes image `i` (§3.8.2: a URI, or a bufferView with a mimeType).
fn image(img: &Json, i: usize, data: &Data, dir: Option<&Path>) -> Result<ModelImage, String> {
    let path = format!("images[{i}]");
    let uri = string(img, "uri", &path)?;
    let name = match uri.filter(|u| !u.starts_with("data:")) {
        Some(file) => format!("{path} ({file})"),
        None => path.clone(),
    };
    let bytes = match (uri, index(img, "bufferView", &path, data.views.len(), "bufferView")?) {
        (Some(uri), None) => uri_bytes(uri, dir, &path, super::data::MAX_BUFFER),
        (None, Some(view)) => Ok(data.bytes(view).to_vec()),
        _ => return Err(format!("{path}: needs exactly one of uri and bufferView")),
    };
    let texture = bytes.and_then(|b| decode(&b));
    Ok(ModelImage { name, texture })
}

/// PNG or JPEG bytes as a texture, told apart by their first bytes.
pub fn decode(bytes: &[u8]) -> Result<Texture, String> {
    if bytes.starts_with(b"\x89PNG") {
        return crate::texture::import::import(bytes);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let image = crate::jpeg::decode(bytes, crate::texture::import::MAX_SIDE)?;
        return Ok(crate::texture::import::from_rgba(image.width, image.height, image.pixels));
    }
    Err("not a PNG or JPEG image (other formats need extensions Lumel doesn't read)".into())
}
