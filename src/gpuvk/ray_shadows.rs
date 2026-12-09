//! The sun's shadow traced with `VK_KHR_ray_query`, as `gpu12/ray_shadows.rs`
//! traces it with DXR 1.1: the same shader source (`gpu12/ray_shadows.hlsl`,
//! compiled to SPIR-V by dxc with the scene's shaders), the same constants
//! ([`RayConstants`]) and one ray per pixel toward the sun through the
//! scene's top-level structure (`accel.rs`), writing 0 or 1 into the same R8
//! mask the shadow-map pass draws, so everything after is unchanged.
//!
//! Registers: b0 the constants, t0 the top-level structure, t1 the depth, u0
//! the mask. b0, t0 and t1 are the scene's frame constants, sun maps and
//! light slot too, so the pass puts back what they held.

use super::binds::{Constants, View};
use super::VulkanRenderer;
use crate::gpu::constants::FrameConstants;
use crate::gpu12::ray_shadows::RayConstants;
use crate::gpu12::usage::{passes, ResourceId, Use};
use crate::sys::vulkan::*;

const STRUCTURE_SLOT: usize = 0;
const DEPTH_SLOT: usize = 1;
const MASK_SLOT: usize = 0;
const CONSTANTS_B: usize = 0;

impl VulkanRenderer {
    /// Traces the sun's shadow whatever the scene says (`--ray-shadows`), or, off (the
    /// default), as each scene says. An error, and nothing changes, where the device has no
    /// ray queries or the shader isn't compiled.
    pub fn set_ray_traced_shadows(&mut self, on: bool) -> Result<(), String> {
        if !on {
            self.force_rays = false;
            return Ok(());
        }
        if !self.gpu.ray_tracing {
            return Err(format!("{} has no Vulkan ray queries (VK_KHR_ray_query)", self.adapter()));
        }
        self.pipes.compute(&self.gpu, "cs_ray_shadow")?;
        self.force_rays = true;
        Ok(())
    }

    /// True while the sun's shadow is traced whatever the scene says.
    pub fn ray_traced_shadows(&self) -> bool {
        self.force_rays
    }

    /// True when this device can trace the sun's shadow.
    pub fn can_trace_shadows(&self) -> bool {
        self.gpu.ray_tracing
    }

    /// The constants the last traced pane used, if one was traced.
    pub fn last_rays(&self) -> Option<RayConstants> {
        self.last_rays
    }

    /// Fills the mask over `area` by tracing (after the prepass wrote the depth there).
    pub(super) fn trace_mask(&mut self, frame: &FrameConstants, area: [u32; 4]) -> Result<(), String> {
        let tlas = self.accel.as_ref().and_then(super::accel::Accel::tlas).ok_or("no structure to trace")?;
        let mask = self.targets.as_mut().expect("targets exist").mask(&mut self.gpu, &mut self.states)?;
        self.declare(passes::RAY_MASK, true, true)?;
        let constants = RayConstants::new(frame, area);
        self.last_rays = Some(constants);
        let at = self.ring.constants(&mut self.gpu, &constants)?;
        let depth = self.targets_ref().depth.view;
        let kept = (self.binds.srv_of(STRUCTURE_SLOT), self.binds.srv_of(DEPTH_SLOT), self.binds.cbv_of(CONSTANTS_B));
        self.binds.cbv(CONSTANTS_B, Some(Constants::ring(at)));
        self.binds.srv(STRUCTURE_SLOT, View::Structure(tlas));
        self.binds.srv(DEPTH_SLOT, View::Image(depth, LAYOUT_DEPTH_READ_ONLY));
        self.binds.uav(MASK_SLOT, View::Image(mask.view, LAYOUT_GENERAL));
        // A cutout's alpha test: the corners (the images, material table and object rows are bound already).
        let corners = self.binds.srv_of(super::ray_cutout::SLOT);
        self.binds.srv(super::ray_cutout::SLOT, self.cuts.buffer.map_or(View::None, |b| View::Texel(b.view)));
        self.compute("cs_ray_shadow")?;
        self.dispatch(area[2].div_ceil(8), area[3].div_ceil(8), 1)?;
        self.binds.srv(super::ray_cutout::SLOT, corners);
        self.binds.uav(MASK_SLOT, View::None);
        self.binds.srv(STRUCTURE_SLOT, kept.0);
        self.binds.srv(DEPTH_SLOT, kept.1);
        self.binds.cbv(CONSTANTS_B, kept.2);
        Ok(())
    }

    /// The sun's mask (one byte a pixel, 255 lit) and the depth (0 near to 1 far) as the
    /// last frame left them, row by row; `None` for the mask when no pane used it. Waits.
    pub fn mask_and_depth(&mut self) -> Result<(Option<Vec<u8>>, Vec<f32>), String> {
        let depth = self.read_image(self.targets_ref().depth.id, 4)?;
        let depth = depth.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let mask = match self.targets_ref().mask.map(|m| m.id) {
            Some(id) => Some(self.read_image(id, 1)?),
            None => None,
        };
        Ok((mask, depth))
    }

    /// An image's texels, `bytes` each, row by row (a one-off buffer: for checks, not frames). Waits.
    pub(super) fn read_image(&mut self, id: ResourceId, bytes: usize) -> Result<Vec<u8>, String> {
        let (w, h) = self.states.image(id).size;
        let total = w as u64 * h as u64 * bytes as u64;
        let back = self.gpu.buffer(total, BUFFER_TRANSFER_DST, super::memory::Usage::Readback)?;
        let result = self.copy_image_out(id, back.handle).and_then(|_| self.gpu.wait_idle());
        if let Err(e) = result {
            self.gpu.retire_buffer(back);
            return Err(e);
        }
        let mut out = vec![0u8; total as usize];
        // SAFETY: the mapped readback buffer holds `total` bytes the copy wrote (waited above).
        unsafe { std::ptr::copy_nonoverlapping(back.mapped(), out.as_mut_ptr(), out.len()) };
        self.gpu.free_buffer(back);
        Ok(out)
    }

    /// Records a copy of all of image `id` into `buffer`, rows packed.
    pub(super) fn copy_image_out(&mut self, id: ResourceId, buffer: Handle) -> Result<(), String> {
        self.need(&[(id, Use::CopySource)])?;
        let cmd = self.cmd()?;
        let image = self.states.image(id);
        let aspect = if image.format == super::pipelines::DEPTH_FORMAT { ASPECT_DEPTH } else { ASPECT_COLOR };
        let region = BufferImageCopy {
            buffer_offset: 0,
            row_length: 0,
            image_height: 0,
            subresource: ImageSubresourceLayers { aspect, mip: 0, base_layer: 0, layer_count: 1 },
            offset: [0; 3],
            extent: Extent3d { width: image.size.0, height: image.size.1, depth: 1 },
        };
        // SAFETY: the image is in the copy source layout (declared above), the buffer big enough.
        unsafe {
            (self.gpu.device.fns.vkCmdCopyImageToBuffer)(cmd, image.handle, LAYOUT_TRANSFER_SRC, buffer, 1, &region)
        };
        self.gpu.barrier(
            &[MemoryBarrier2::new((STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE), (STAGE2_HOST, ACCESS2_HOST_READ))],
            &[],
        )
    }
}
