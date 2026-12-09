//! Materials, textures and images (glTF 2.0 §3.8, §3.9): what each part
//! looks like. Read: `pbrMetallicRoughness` base color factor and texture
//! (with its `texCoord` set), metallic and roughness factors and texture,
//! the normal texture and its scale, the occlusion texture and its
//! strength, the emissive factor and texture with
//! `KHR_materials_emissive_strength`, `KHR_materials_ior` (as reflectance),
//! `doubleSided`. They are Lumel's own material model (glTF Appendix B,
//! `render::brdf`) and its finish maps read the same channels (normal +Y up,
//! occlusion red, roughness green, metal blue), so they map one to one.
//! `alphaMode` MASK with its `alphaCutoff` is Lumel's `cutout` (the base
//! color factor's alpha folded into the threshold; a part cut everywhere is
//! left out). Everything else is noted and drawn without it (alphaMode
//! BLEND, drawn opaque; a map on another UV set than the part's, samplers
//! other than repeat + smooth, which Lumel always uses). Images are PNG (the `png` module) or JPEG (the
//! `jpeg` module), found by their first bytes, each decoded once per kind it
//! is used as (`texture::import::Kind`); one that can't be decoded is an
//! `Err` the part shows as the missing-image checker (a map: left out).

use super::data::{uri_bytes, Data};
use super::fields::{index, list, number, numbers, object, string, uint, Notes};
use super::json::Json;
use crate::texture::import::Kind;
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
    /// The finish maps (normal, occlusion, metal/roughness, emissive, as
    /// `scene::Maps`): an index into `Model::images`, and its UV set.
    pub maps: [Option<(usize, u32)>; 4],
    /// `normalTexture.scale` and `occlusionTexture.strength`.
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    /// `alphaMode` MASK's `alphaCutoff` (default 0.5) over the `baseColorFactor`'s alpha
    /// (§3.9.4 multiplies it with the texture's): Lumel's `cutout`; 0 for OPAQUE and BLEND.
    pub cutout: f32,
    /// MASK cuts all of it (its alpha is under the cutoff everywhere): the part is left out.
    pub hidden: bool,
    /// Both sides are drawn (the part gets a back copy of every triangle).
    pub double_sided: bool,
}

impl Look {
    /// The UV set the part's mesh keeps: the base color's, else the first map's.
    pub fn uv_set(&self) -> Option<u32> {
        self.image.or(self.maps.into_iter().flatten().next()).map(|(_, set)| set)
    }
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
    maps: [None; 4],
    normal_scale: 1.0,
    occlusion_strength: 1.0,
    cutout: 0.0,
    hidden: false,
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

/// One image a material uses, as one kind: where it came from, and its
/// texture or why it couldn't be read.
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
    let mut images = Images {
        textures: list(root, "textures")?,
        images: list(root, "images")?,
        samplers: list(root, "samplers")?,
        data,
        dir,
        used: Vec::new(),
    };
    let mut looks = Vec::new();
    for (m, material) in list(root, "materials")?.iter().enumerate() {
        let path = format!("materials[{m}]");
        let mut look = DEFAULT_LOOK;
        let mut alpha = 1.0f32;
        if let Some(pbr) = object(material, "pbrMetallicRoughness", &path)? {
            let p = format!("{path}.pbrMetallicRoughness");
            if let Some(c) = numbers::<4>(pbr, "baseColorFactor", &p)? {
                if c.iter().any(|v| !(0.0..=1.0).contains(v)) {
                    return Err(format!("{p}.baseColorFactor: each must be from 0 to 1"));
                }
                look.color = [c[0] as f32, c[1] as f32, c[2] as f32];
                alpha = c[3] as f32;
            }
            look.metallic = unit(pbr, "metallicFactor", &p)?.unwrap_or(1.0);
            look.roughness = unit(pbr, "roughnessFactor", &p)?.unwrap_or(1.0);
            if let Some(info) = object(pbr, "baseColorTexture", &p)? {
                look.image = Some(images.info(info, &format!("{p}.baseColorTexture"), Kind::Color, notes)?);
            }
            if let Some(info) = object(pbr, "metallicRoughnessTexture", &p)? {
                look.maps[2] = Some(images.info(info, &format!("{p}.metallicRoughnessTexture"), Kind::Data, notes)?);
            }
        }
        if let Some(info) = object(material, "normalTexture", &path)? {
            let ip = format!("{path}.normalTexture");
            look.maps[0] = Some(images.info(info, &ip, Kind::Normal, notes)?);
            // Negative turns the bumps inward (§5.20); past 10 (Lumel's normal-scale) is no real map.
            look.normal_scale = match number(info, "scale", &ip)? {
                Some(n) if !(-10.0..=10.0).contains(&n) => {
                    return Err(format!("{ip}.scale: {n} must be from -10 to 10"))
                }
                n => n.map_or(1.0, |n| n as f32),
            };
        }
        if let Some(info) = object(material, "occlusionTexture", &path)? {
            let ip = format!("{path}.occlusionTexture");
            look.maps[1] = Some(images.info(info, &ip, Kind::Data, notes)?);
            look.occlusion_strength = unit(info, "strength", &ip)?.unwrap_or(1.0);
        }
        if let Some(info) = object(material, "emissiveTexture", &path)? {
            look.maps[3] = Some(images.info(info, &format!("{path}.emissiveTexture"), Kind::Color, notes)?);
        }
        // One UV set per part: a map on another is drawn with the part's.
        let set = look.uv_set();
        if look.maps.iter().flatten().any(|&(_, s)| Some(s) != set) {
            notes.add("textures on more than one UV set (drawn with the base color's)".into());
        }
        if let Some(e) = numbers::<3>(material, "emissiveFactor", &path)? {
            if e.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return Err(format!("{path}.emissiveFactor: each must be from 0 to 1"));
            }
            look.emissive = [e[0] as f32, e[1] as f32, e[2] as f32];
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
            // §3.9.4: where the factor's alpha times the texture's is below the cutoff, the
            // surface is not there. Lumel's cutout tests the texture's alpha alone, so the
            // factor divides the threshold: texture x factor >= cutoff <=> texture >= cutoff / factor.
            "MASK" => {
                let cutoff = match number(material, "alphaCutoff", &path)? {
                    Some(c) if !(0.0..=1.0).contains(&c) => {
                        return Err(format!("{path}.alphaCutoff: {c} must be from 0 to 1"))
                    }
                    c => c.map_or(0.5, |c| c as f32),
                };
                // A texture's alpha is at most 1 (and without one it is 1): under the
                // cutoff even there, nothing of the part is left.
                look.hidden = alpha < cutoff;
                if look.image.is_some() && !look.hidden && cutoff > 0.0 {
                    look.cutout = cutoff / alpha;
                }
            }
            "BLEND" => notes.add("see-through blended materials (alphaMode BLEND is drawn opaque)".into()),
            other => return Err(format!("{path}.alphaMode: '{other}' must be OPAQUE, MASK or BLEND")),
        }
        look.double_sided = super::fields::boolean(material, "doubleSided", &path)?.unwrap_or(false);
        looks.push(look);
    }
    Ok((looks, images.used.into_iter().map(|(_, image)| image).collect()))
}

/// The model's textures and images, and each image decoded so far as one kind.
struct Images<'a> {
    textures: &'a [Json],
    images: &'a [Json],
    samplers: &'a [Json],
    data: &'a Data<'a>,
    dir: Option<&'a Path>,
    used: Vec<(ImageKey, ModelImage)>,
}

/// An image used (or the texture, when it has no image) and the kind it is decoded as.
type ImageKey = (Result<usize, usize>, Kind);

impl Images<'_> {
    /// A texture reference (`textureInfo`, §5.88, at `ip`): its image as
    /// `kind` (an index into the images used, each decoded once) and its UV set.
    fn info(&mut self, info: &Json, ip: &str, kind: Kind, notes: &mut Notes) -> Result<(usize, u32), String> {
        let t = index(info, "index", ip, self.textures.len(), "texture")?.ok_or(format!("{ip}.index: is missing"))?;
        let set = uint(info, "texCoord", ip)?.unwrap_or(0).min(u32::MAX as u64) as u32;
        let source = texture_source(&self.textures[t], t, self.samplers, self.images.len(), notes)?.ok_or(t);
        if let Some(at) = self.used.iter().position(|(key, _)| *key == (source, kind)) {
            return Ok((at, set));
        }
        let made = match source {
            Ok(i) => image(&self.images[i], i, kind, self.data, self.dir)?,
            Err(t) => ModelImage {
                name: format!("textures[{t}]"),
                texture: Err("it has no PNG or JPEG source (only an extension's)".into()),
            },
        };
        self.used.push(((source, kind), made));
        Ok((self.used.len() - 1, set))
    }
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

/// Reads and decodes image `i` as `kind` (§3.8.2: a URI, or a bufferView with a mimeType).
fn image(img: &Json, i: usize, kind: Kind, data: &Data, dir: Option<&Path>) -> Result<ModelImage, String> {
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
    let texture = bytes.and_then(|b| decode(kind, &b));
    Ok(ModelImage { name, texture })
}

/// PNG or JPEG bytes as a texture of `kind`, told apart by their first bytes.
pub fn decode(kind: Kind, bytes: &[u8]) -> Result<Texture, String> {
    if bytes.starts_with(b"\x89PNG") {
        return crate::texture::import::import_as(kind, bytes);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let image = crate::jpeg::decode(bytes, crate::texture::import::MAX_SIDE)?;
        return Ok(crate::texture::import::from_rgba_as(kind, image.width, image.height, image.pixels));
    }
    Err("not a PNG or JPEG image (other formats need extensions Lumel doesn't read)".into())
}
