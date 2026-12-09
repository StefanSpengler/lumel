//! The scene's images on the card, as `gpu::textures` lays them out (one
//! texture array per size group, `render::sample::arrays`), uploaded
//! through one staging buffer the card copies from. Each group gets two
//! views: sRGB colors (t2..t17) and the same bytes as numbers (t43..t58);
//! each scene image's place is a typed buffer (t42) and the groups' sizes
//! the `Images` constants (b1). Uploaded again only when the scene's list
//! of images changes; what it replaces is released once the card is past it.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::meshes::transition;
use crate::gpu::constants::Slot;
use crate::render::sample::{arrays, MAX_ARRAYS};
use crate::scene::Scene;
use crate::sys::d3d11::{
    FORMAT_R32G32_FLOAT, FORMAT_R8G8B8A8_TYPELESS, FORMAT_R8G8B8A8_UNORM, FORMAT_R8G8B8A8_UNORM_SRGB,
};
use crate::sys::d3d12::*;
use crate::texture::Texture;
use std::sync::Arc;

pub const FIRST_SLOT: usize = 2;
pub const PLACES_SLOT: usize = 42;
pub const DATA_SLOT: usize = 43;

struct Group {
    texture: Resource,
    colors: CpuHandle,
    numbers: CpuHandle,
}

#[derive(Default)]
pub struct Images {
    groups: Vec<Group>,
    /// Each scene image's place (t42), an upload-memory buffer, and its view.
    places: Option<(Resource, CpuHandle)>,
    /// The `Images` constants (b1): 16 float4s in upload memory.
    sizes: Option<Resource>,
    pub slots: Vec<Slot>,
    uploaded: Vec<Arc<Texture>>,
    synced: bool,
}

/// A buffer in upload memory holding `bytes` (written once, then only read).
pub fn upload_buffer(device: &Device, bytes: &[u8]) -> Result<Resource, String> {
    let r =
        device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(bytes.len().max(16) as u64, 0), STATE_GENERIC_READ, None)?;
    let data = r.map(false)?;
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
    Ok(r)
}

impl Images {
    /// Uploads the scene's images if they aren't on the card yet.
    pub fn sync(
        &mut self,
        device: &Device,
        frames: &mut Frames,
        d: &mut Descriptors,
        scene: &Scene,
    ) -> Result<(), String> {
        let same = self.synced
            && scene.textures.len() == self.uploaded.len()
            && scene.textures.iter().zip(&self.uploaded).all(|(t, u)| Arc::ptr_eq(t, u));
        if same {
            return Ok(());
        }
        self.release(frames, d);
        let (slots, groups) = arrays(scene.textures.iter().map(|t| &**t));
        let mut sizes = [[0.0f32; 4]; MAX_ARRAYS];
        for (g, &(width, height, mips)) in groups.iter().enumerate() {
            let members: Vec<&Texture> = (slots.iter().enumerate())
                .filter(|(_, s)| s.is_some_and(|(a, _)| a as usize == g))
                .map(|(i, _)| &*scene.textures[i])
                .collect();
            self.groups.push(group(device, frames, d, (width, height, mips), &members)?);
            sizes[g] = [width as f32, height as f32, mips as f32, 0.0];
        }
        let mut places: Vec<f32> =
            slots.iter().flat_map(|s| s.map_or([-1.0, -1.0], |(g, l)| [g as f32, l as f32])).collect();
        if places.is_empty() {
            places = vec![-1.0, -1.0];
        }
        let buffer = upload_buffer(device, super::as_bytes(&places))?;
        let view = d.views.take()?;
        device.shader_view(Some(&buffer), &SrvDesc::buffer(FORMAT_R32G32_FLOAT, 0, (places.len() / 2) as u32), view);
        self.places = Some((buffer, view));
        self.sizes = Some(upload_buffer(device, crate::gpu::constants::bytes_of(&sizes))?);
        self.slots = slots;
        self.uploaded = scene.textures.clone();
        self.synced = true;
        Ok(())
    }

    /// Releases every image (after the card is past them) and gives their views back.
    pub fn release(&mut self, frames: &mut Frames, d: &mut Descriptors) {
        for g in self.groups.drain(..) {
            d.views.give(g.colors);
            d.views.give(g.numbers);
            frames.retire(g.texture.0);
        }
        if let Some((buffer, view)) = self.places.take() {
            d.views.give(view);
            frames.retire(buffer.0);
        }
        if let Some(s) = self.sizes.take() {
            frames.retire(s.0);
        }
        self.synced = false;
    }

    /// Group `g`'s views (colors, numbers), `None` past the last group.
    pub fn group_views(&self, g: usize) -> Option<(CpuHandle, CpuHandle)> {
        self.groups.get(g).map(|g| (g.colors, g.numbers))
    }

    pub fn places_view(&self) -> Option<CpuHandle> {
        self.places.as_ref().map(|p| p.1)
    }

    /// The `Images` constants' address.
    pub fn sizes(&self) -> u64 {
        self.sizes.as_ref().map_or(0, Resource::address)
    }
}

/// One size group's texture array, filled from `members`' levels, and its two views.
fn group(
    device: &Device,
    frames: &mut Frames,
    d: &mut Descriptors,
    (width, height, mips): (u32, u32, u32),
    members: &[&Texture],
) -> Result<Group, String> {
    let layers = members.len() as u16;
    let desc = ResourceDesc::texture(width, height, layers, mips as u16, FORMAT_R8G8B8A8_TYPELESS, 0);
    let texture = device.resource(HEAP_DEFAULT, &desc, STATE_COPY_DEST, None)?;
    let count = (mips * layers as u32) as usize;
    let mut places = vec![Footprint::default(); count];
    let total = device.footprints(&desc, 0, &mut places);
    let staging = device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(total, 0), STATE_GENERIC_READ, None)?;
    let data = staging.map(false)?;
    // Subresources go layer by layer, each layer's levels in turn (as Direct3D numbers them).
    for (sub, place) in places.iter().enumerate() {
        let (layer, level) = (sub / mips as usize, sub % mips as usize);
        let mip = &members[layer].mips[level];
        let row = mip.width as usize * 4;
        let texels = mip.texels.as_flattened();
        for y in 0..mip.height as usize {
            let to = place.offset as usize + y * place.row_pitch as usize;
            unsafe { std::ptr::copy_nonoverlapping(texels[y * row..].as_ptr(), data.add(to), row) };
        }
        frames.list.copy_texture(&CopyLocation::level(&texture, sub as u32), &CopyLocation::placed(&staging, *place));
    }
    frames.list.barriers(&[transition(
        &texture,
        STATE_COPY_DEST,
        STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE,
    )]);
    frames.retire(staging.0);
    let (colors, numbers) = (d.views.take()?, d.views.take()?);
    device.shader_view(Some(&texture), &SrvDesc::array(FORMAT_R8G8B8A8_UNORM_SRGB, layers as u32), colors);
    device.shader_view(Some(&texture), &SrvDesc::array(FORMAT_R8G8B8A8_UNORM, layers as u32), numbers);
    Ok(Group { texture, colors, numbers })
}
