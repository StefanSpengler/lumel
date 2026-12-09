//! The scene's images on the card, as `gpu12/images.rs` lays them out (one
//! image array per size group, `render::sample::arrays`), uploaded through
//! one staging buffer. Each group is one image with two views of the same
//! bytes: sRGB colors (t2..t17) and numbers (t43..t58); each scene image's
//! place is a typed buffer (t42) and the groups' sizes the `Images`
//! constants (b1). Uploaded again only when the scene's list of images
//! changes; what it replaces is retired.

use super::binds::Constants;
use super::context::{Buffer, Gpu, Image};
use super::memory::Usage;
use crate::gpu::constants::Slot;
use crate::render::sample::{arrays, MAX_ARRAYS};
use crate::scene::Scene;
use crate::sys::vulkan::*;
use crate::texture::Texture;
use std::sync::Arc;

pub const FIRST_SLOT: usize = 2;
pub const PLACES_SLOT: usize = 42;
pub const DATA_SLOT: usize = 43;
/// `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT`: an sRGB and a plain view of the same bytes.
const MUTABLE_FORMAT: u32 = 0x8;

struct Group {
    image: Image,
    numbers: Handle,
}

#[derive(Default)]
pub struct Images {
    groups: Vec<Group>,
    /// Each scene image's place (t42) and its view.
    places: Option<(Buffer, Handle)>,
    /// The `Images` constants (b1).
    sizes: Option<Buffer>,
    pub slots: Vec<Slot>,
    uploaded: Vec<Arc<Texture>>,
    synced: bool,
}

/// A buffer in upload memory holding `bytes` (written once, then only read), with `usage`.
pub fn upload_buffer(gpu: &mut Gpu, bytes: &[u8], usage: u32) -> Result<Buffer, String> {
    let b = gpu.buffer(bytes.len().max(16) as u64, usage, Usage::Upload)?;
    // SAFETY: the mapped buffer holds at least `bytes.len()` bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), b.mapped(), bytes.len()) };
    Ok(b)
}

impl Images {
    /// Uploads the scene's images if they aren't on the card yet.
    pub fn sync(&mut self, gpu: &mut Gpu, scene: &Scene) -> Result<(), String> {
        let same = self.synced
            && scene.textures.len() == self.uploaded.len()
            && scene.textures.iter().zip(&self.uploaded).all(|(t, u)| Arc::ptr_eq(t, u));
        if same {
            return Ok(());
        }
        self.release(gpu);
        let (slots, groups) = arrays(scene.textures.iter().map(|t| &**t));
        let mut sizes = [[0.0f32; 4]; MAX_ARRAYS];
        for (g, &(width, height, mips)) in groups.iter().enumerate() {
            let members: Vec<&Texture> = (slots.iter().enumerate())
                .filter(|(_, s)| s.is_some_and(|(a, _)| a as usize == g))
                .map(|(i, _)| &*scene.textures[i])
                .collect();
            self.groups.push(group(gpu, (width, height, mips), &members)?);
            sizes[g] = [width as f32, height as f32, mips as f32, 0.0];
        }
        let mut places: Vec<f32> =
            slots.iter().flat_map(|s| s.map_or([-1.0, -1.0], |(g, l)| [g as f32, l as f32])).collect();
        if places.is_empty() {
            places = vec![-1.0, -1.0];
        }
        let buffer = upload_buffer(gpu, super::as_bytes(&places), BUFFER_UNIFORM_TEXEL)?;
        let bytes = (places.len() * 4) as u64;
        let view = gpu.device.buffer_view(buffer.handle, FORMAT_R32G32_SFLOAT, 0, bytes)?;
        self.places = Some((buffer, view));
        self.sizes = Some(upload_buffer(gpu, crate::gpu::constants::bytes_of(&sizes), BUFFER_UNIFORM)?);
        self.slots = slots;
        self.uploaded = scene.textures.clone();
        self.synced = true;
        Ok(())
    }

    /// Retires every image and view.
    pub fn release(&mut self, gpu: &mut Gpu) {
        for g in self.groups.drain(..) {
            gpu.retire(Kind::ImageView, g.numbers);
            gpu.retire_image(g.image);
        }
        if let Some((buffer, view)) = self.places.take() {
            gpu.retire(Kind::BufferView, view);
            gpu.retire_buffer(buffer);
        }
        if let Some(s) = self.sizes.take() {
            gpu.retire_buffer(s);
        }
        self.synced = false;
    }

    /// Group `g`'s views (colors, numbers), `None` past the last group.
    pub fn group_views(&self, g: usize) -> Option<(Handle, Handle)> {
        self.groups.get(g).map(|g| (g.image.view, g.numbers))
    }

    pub fn places_view(&self) -> Option<Handle> {
        self.places.as_ref().map(|p| p.1)
    }

    /// The `Images` constants.
    pub fn sizes(&self) -> Option<Constants> {
        self.sizes.as_ref().map(|b| Constants { buffer: b.handle, range: b.size, offset: 0 })
    }
}

/// One size group's image array, filled from `members`' levels, and its numbers view.
fn group(gpu: &mut Gpu, (width, height, mips): (u32, u32, u32), members: &[&Texture]) -> Result<Group, String> {
    let layers = members.len() as u32;
    let mut info =
        ImageCreateInfo::new_2d(FORMAT_R8G8B8A8_SRGB, (width, height), layers, IMAGE_SAMPLED | IMAGE_TRANSFER_DST);
    (info.mip_levels, info.flags) = (mips, MUTABLE_FORMAT);
    let image = gpu.image(&info, VIEW_TYPE_2D_ARRAY, ASPECT_COLOR)?;
    let numbers = match gpu.device.image_view(image.handle, VIEW_TYPE_2D_ARRAY, FORMAT_R8G8B8A8_UNORM, ASPECT_COLOR) {
        Ok(v) => v,
        Err(e) => {
            gpu.retire_image(image);
            return Err(e);
        }
    };
    let total: usize = members.iter().flat_map(|m| m.mips[..mips as usize].iter()).map(|l| l.texels.len() * 4).sum();
    let staging = match gpu.buffer(total as u64, BUFFER_TRANSFER_SRC, Usage::Upload) {
        Ok(s) => s,
        Err(e) => {
            gpu.retire(Kind::ImageView, numbers);
            gpu.retire_image(image);
            return Err(e);
        }
    };
    let mut regions = Vec::with_capacity((layers * mips) as usize);
    let mut at = 0usize;
    for (layer, m) in members.iter().enumerate() {
        for (level, mip) in m.mips[..mips as usize].iter().enumerate() {
            let bytes = mip.texels.as_flattened();
            // SAFETY: inside the mapped staging buffer (sized to every level above).
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), staging.mapped().add(at), bytes.len()) };
            regions.push(BufferImageCopy {
                buffer_offset: at as u64,
                row_length: 0,
                image_height: 0,
                subresource: ImageSubresourceLayers {
                    aspect: ASPECT_COLOR,
                    mip: level as u32,
                    base_layer: layer as u32,
                    layer_count: 1,
                },
                offset: [0; 3],
                extent: Extent3d { width: mip.width, height: mip.height, depth: 1 },
            });
            at += bytes.len();
        }
    }
    let to_copy = ImageMemoryBarrier2::new(
        image.handle,
        ASPECT_COLOR,
        (LAYOUT_UNDEFINED, LAYOUT_TRANSFER_DST),
        (STAGE2_NONE, ACCESS2_NONE),
        (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE),
    );
    gpu.barrier(&[], &[to_copy])?;
    let cmd = gpu.cmd()?;
    // SAFETY: every region is inside the staging buffer and the image.
    unsafe {
        (gpu.device.fns.vkCmdCopyBufferToImage)(
            cmd,
            staging.handle,
            image.handle,
            LAYOUT_TRANSFER_DST,
            regions.len() as u32,
            regions.as_ptr(),
        )
    };
    let shaders = STAGE2_VERTEX_SHADER | STAGE2_FRAGMENT_SHADER | STAGE2_COMPUTE_SHADER;
    let to_read = ImageMemoryBarrier2::new(
        image.handle,
        ASPECT_COLOR,
        (LAYOUT_TRANSFER_DST, LAYOUT_SHADER_READ_ONLY),
        (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE),
        (shaders, ACCESS2_SHADER_READ),
    );
    gpu.barrier(&[], &[to_read])?;
    gpu.retire_buffer(staging);
    Ok(Group { image, numbers })
}
