//! The scene's images on the card: one texture array per size group (images
//! with the same width, height and mip count share one, up to 2048 layers),
//! read through an `_SRGB` view so filtering happens in linear light like
//! `render::sample`. Each image's place is (group, layer), carried per
//! instance, so objects keep one instanced draw per mesh whatever they show.
//! Uploaded once, and again when the scene's list of images changes.
//!
//! Slots: t2..t17 hold the groups (unused ones a 1x1 stand-in, so every
//! slot the shader names is bound), b1 each group's size and mip count, s0
//! the trilinear, wrapping sampler.

use super::constants::Slot;
use crate::render::sample::usable;
use crate::scene::Scene;
use crate::sys::d3d11::*;
use crate::texture::Texture;
use std::sync::Arc;

/// Texture arrays the shader can read (`image0` to `image15` in `shaders.hlsl`).
pub const MAX_GROUPS: usize = 16;
/// Layers per array (Direct3D 11's limit).
const MAX_LAYERS: usize = 2048;
/// The first shader-resource slot of the arrays.
pub const FIRST_SLOT: u32 = 2;

pub struct GpuTextures {
    arrays: Vec<ShaderView>,
    /// A 1x1 array bound to the slots no group uses.
    stand_in: ShaderView,
    /// Per group: width, height, mip count, 0 (the `Images` constant buffer).
    pub sizes: Buffer,
    pub sampler: Sampler,
    /// Per scene image: where it is on the card (`None`: unusable, drawn as missing).
    pub slots: Vec<Slot>,
    /// The images uploaded, by address, to notice another list.
    uploaded: Vec<usize>,
}

impl GpuTextures {
    pub fn new(device: &Device) -> Result<Self, String> {
        let sampler = device.sampler(&SamplerDesc {
            filter: FILTER_TRILINEAR,
            address_u: ADDRESS_WRAP,
            address_v: ADDRESS_WRAP,
            address_w: ADDRESS_WRAP,
            max_anisotropy: 1,
            comparison_func: COMPARISON_NEVER,
            max_lod: f32::MAX,
            ..Default::default()
        })?;
        let white = [255u8; 4];
        let (_, stand_in) = array(device, (1, 1, 1), &[&[&white[..]]])?;
        Ok(GpuTextures {
            arrays: Vec::new(),
            stand_in,
            sizes: sizes_buffer(device, &[])?,
            sampler,
            slots: Vec::new(),
            uploaded: Vec::new(),
        })
    }

    /// Uploads the scene's images if they aren't on the card yet. Fails if
    /// they need more than [`MAX_GROUPS`] arrays.
    pub fn sync(&mut self, device: &Device, scene: &Scene) -> Result<(), String> {
        let address = |t: &Arc<Texture>| Arc::as_ptr(t) as usize;
        let same = scene.textures.len() == self.uploaded.len()
            && scene.textures.iter().zip(&self.uploaded).all(|(t, &a)| address(t) == a);
        if same {
            return Ok(()); // the usual frame: nothing allocated
        }
        let addresses: Vec<usize> = scene.textures.iter().map(address).collect();
        // Group usable images by (width, height, levels), in the scene's order.
        let mut groups: Vec<((u32, u32, u32), Vec<usize>)> = Vec::new();
        let mut slots = vec![None; scene.textures.len()];
        for (i, t) in scene.textures.iter().enumerate().filter(|(_, t)| usable(t)) {
            let key = (t.mips[0].width, t.mips[0].height, t.mips.len() as u32);
            let g = match groups.iter().position(|(k, members)| *k == key && members.len() < MAX_LAYERS) {
                Some(g) => g,
                None => {
                    groups.push((key, Vec::new()));
                    groups.len() - 1
                }
            };
            slots[i] = Some((g as u32, groups[g].1.len() as u32));
            groups[g].1.push(i);
        }
        if groups.len() > MAX_GROUPS {
            return Err(format!(
                "the images need {} texture arrays (one per size, 2048 images each); the graphics card renderer \
                 takes {MAX_GROUPS}: give more of them the same size",
                groups.len()
            ));
        }
        self.uploaded.clear(); // until the upload below has worked
        self.arrays.clear();
        let mut sizes = Vec::new();
        for (key, members) in &groups {
            let layers: Vec<Vec<&[u8]>> = members
                .iter()
                .map(|&i| scene.textures[i].mips.iter().map(|m| m.texels.as_flattened()).collect())
                .collect();
            let layers: Vec<&[&[u8]]> = layers.iter().map(|l| l.as_slice()).collect();
            self.arrays.push(array(device, *key, &layers)?.1);
            sizes.push([key.0 as f32, key.1 as f32, key.2 as f32, 0.0]);
        }
        self.sizes = sizes_buffer(device, &sizes)?;
        self.slots = slots;
        self.uploaded = addresses;
        Ok(())
    }

    /// What to bind to t2..t17: each group's array, the stand-in for the rest.
    pub fn views(&self) -> [Option<&ShaderView>; MAX_GROUPS] {
        std::array::from_fn(|g| Some(self.arrays.get(g).unwrap_or(&self.stand_in)))
    }
}

/// An immutable sRGB array of `layers` images of `size` (width, height,
/// levels), each given as its levels' texels, and its view.
fn array(device: &Device, size: (u32, u32, u32), layers: &[&[&[u8]]]) -> Result<(Texture2d, ShaderView), String> {
    let (width, height, mip_levels) = size;
    let desc = Texture2dDesc {
        width,
        height,
        mip_levels,
        array_size: layers.len() as u32,
        format: FORMAT_R8G8B8A8_UNORM_SRGB,
        sample_desc: SampleDesc { count: 1, quality: 0 },
        usage: USAGE_IMMUTABLE,
        bind_flags: BIND_SHADER_RESOURCE,
        ..Default::default()
    };
    let levels: Vec<(&[u8], u32)> = layers
        .iter()
        .flat_map(|levels| levels.iter().enumerate().map(|(l, texels)| (*texels, (width >> l).max(1) * 4)))
        .collect();
    let texture = device.texture_array(&desc, &levels)?;
    let view = ShaderViewDesc {
        format: FORMAT_R8G8B8A8_UNORM_SRGB,
        view_dimension: SRV_DIMENSION_TEXTURE2DARRAY,
        union: [0, mip_levels, 0, layers.len() as u32],
    };
    let view = device.shader_view(&texture.0, Some(&view))?;
    Ok((texture, view))
}

/// The `Images` constant buffer: one float4 per group, zeros after the last.
fn sizes_buffer(device: &Device, sizes: &[[f32; 4]]) -> Result<Buffer, String> {
    let mut all = [[0.0f32; 4]; MAX_GROUPS];
    all[..sizes.len()].copy_from_slice(sizes);
    let bytes: Vec<u8> = all.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
    let desc = BufferDesc {
        byte_width: bytes.len() as u32,
        usage: USAGE_IMMUTABLE,
        bind_flags: BIND_CONSTANT_BUFFER,
        ..Default::default()
    };
    device.buffer(&desc, Some(&bytes))
}
