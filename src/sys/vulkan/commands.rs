//! Command pools and buffers, semaphores and fences, synchronization2
//! barriers and submits, copies, and dynamic rendering (`vulkan_core.h`).

use super::{Extent3d, Handle, SubresourceRange, VkCommandBuffer};
use std::ffi::c_void;

pub const ST_FENCE_CREATE_INFO: u32 = 8;
pub const ST_SEMAPHORE_CREATE_INFO: u32 = 9;
pub const ST_COMMAND_POOL_CREATE_INFO: u32 = 39;
pub const ST_COMMAND_BUFFER_ALLOCATE_INFO: u32 = 40;
pub const ST_COMMAND_BUFFER_BEGIN_INFO: u32 = 42;
pub const ST_SEMAPHORE_TYPE_CREATE_INFO: u32 = 1_000_207_002;
pub const ST_SEMAPHORE_WAIT_INFO: u32 = 1_000_207_004;
pub const ST_MEMORY_BARRIER_2: u32 = 1_000_314_000;
pub const ST_BUFFER_MEMORY_BARRIER_2: u32 = 1_000_314_001;
pub const ST_IMAGE_MEMORY_BARRIER_2: u32 = 1_000_314_002;
pub const ST_DEPENDENCY_INFO: u32 = 1_000_314_003;
pub const ST_SUBMIT_INFO_2: u32 = 1_000_314_004;
pub const ST_SEMAPHORE_SUBMIT_INFO: u32 = 1_000_314_005;
pub const ST_COMMAND_BUFFER_SUBMIT_INFO: u32 = 1_000_314_006;
pub const ST_RENDERING_INFO: u32 = 1_000_044_000;
pub const ST_RENDERING_ATTACHMENT_INFO: u32 = 1_000_044_001;

/// `VK_COMMAND_POOL_CREATE_TRANSIENT_BIT`: buffers recorded once and reset with the pool.
pub const POOL_TRANSIENT: u32 = 0x1;
pub const BUFFER_LEVEL_PRIMARY: u32 = 0;
pub const BEGIN_ONE_TIME_SUBMIT: u32 = 0x1;
pub const SEMAPHORE_TIMELINE: u32 = 1;

// VkPipelineStageFlags2 (64-bit).
pub const STAGE2_NONE: u64 = 0;
pub const STAGE2_DRAW_INDIRECT: u64 = 0x2;
pub const STAGE2_VERTEX_INPUT: u64 = 0x4;
pub const STAGE2_VERTEX_SHADER: u64 = 0x8;
pub const STAGE2_FRAGMENT_SHADER: u64 = 0x80;
pub const STAGE2_EARLY_FRAGMENT_TESTS: u64 = 0x100;
pub const STAGE2_LATE_FRAGMENT_TESTS: u64 = 0x200;
pub const STAGE2_COLOR_ATTACHMENT_OUTPUT: u64 = 0x400;
pub const STAGE2_COMPUTE_SHADER: u64 = 0x800;
pub const STAGE2_TRANSFER: u64 = 0x1000;
pub const STAGE2_ALL_GRAPHICS: u64 = 0x8000;
pub const STAGE2_ALL_COMMANDS: u64 = 0x1_0000;
pub const STAGE2_HOST: u64 = 0x4000;
pub const STAGE2_ACCELERATION_STRUCTURE_BUILD: u64 = 0x200_0000;

// VkAccessFlags2 (64-bit).
pub const ACCESS2_NONE: u64 = 0;
pub const ACCESS2_INDIRECT_COMMAND_READ: u64 = 0x1;
pub const ACCESS2_INDEX_READ: u64 = 0x2;
pub const ACCESS2_VERTEX_ATTRIBUTE_READ: u64 = 0x4;
pub const ACCESS2_UNIFORM_READ: u64 = 0x8;
pub const ACCESS2_SHADER_READ: u64 = 0x20;
pub const ACCESS2_SHADER_WRITE: u64 = 0x40;
pub const ACCESS2_COLOR_ATTACHMENT_READ: u64 = 0x80;
pub const ACCESS2_COLOR_ATTACHMENT_WRITE: u64 = 0x100;
pub const ACCESS2_DEPTH_ATTACHMENT_READ: u64 = 0x200;
pub const ACCESS2_DEPTH_ATTACHMENT_WRITE: u64 = 0x400;
pub const ACCESS2_TRANSFER_READ: u64 = 0x800;
pub const ACCESS2_TRANSFER_WRITE: u64 = 0x1000;
pub const ACCESS2_HOST_READ: u64 = 0x2000;
pub const ACCESS2_HOST_WRITE: u64 = 0x4000;
pub const ACCESS2_MEMORY_READ: u64 = 0x8000;
pub const ACCESS2_MEMORY_WRITE: u64 = 0x1_0000;
pub const ACCESS2_ACCELERATION_STRUCTURE_READ: u64 = 0x20_0000;
pub const ACCESS2_ACCELERATION_STRUCTURE_WRITE: u64 = 0x40_0000;

// VkAttachmentLoadOp / StoreOp.
pub const LOAD_LOAD: u32 = 0;
pub const LOAD_CLEAR: u32 = 1;
pub const LOAD_DONT_CARE: u32 = 2;
pub const STORE_STORE: u32 = 0;
pub const STORE_DONT_CARE: u32 = 1;

pub const BIND_GRAPHICS: u32 = 0;
pub const BIND_COMPUTE: u32 = 1;
pub const INDEX_UINT32: u32 = 1;

#[repr(C)]
pub struct CommandPoolCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub family: u32,
}

#[repr(C)]
pub struct CommandBufferAllocateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub pool: Handle,
    pub level: u32,
    pub count: u32,
}

#[repr(C)]
pub struct CommandBufferBeginInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub inheritance: *const c_void,
}

#[repr(C)]
pub struct SemaphoreTypeCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub semaphore_type: u32,
    pub initial_value: u64,
}

#[repr(C)]
pub struct SemaphoreCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
}

#[repr(C)]
pub struct FenceCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
}

#[repr(C)]
pub struct SemaphoreWaitInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub count: u32,
    pub semaphores: *const Handle,
    pub values: *const u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryBarrier2 {
    pub s_type: u32,
    pub next: *const c_void,
    pub src_stage: u64,
    pub src_access: u64,
    pub dst_stage: u64,
    pub dst_access: u64,
}

impl MemoryBarrier2 {
    pub fn new((src_stage, src_access): (u64, u64), (dst_stage, dst_access): (u64, u64)) -> Self {
        MemoryBarrier2 {
            s_type: ST_MEMORY_BARRIER_2,
            next: std::ptr::null(),
            src_stage,
            src_access,
            dst_stage,
            dst_access,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImageMemoryBarrier2 {
    pub s_type: u32,
    pub next: *const c_void,
    pub src_stage: u64,
    pub src_access: u64,
    pub dst_stage: u64,
    pub dst_access: u64,
    pub old_layout: u32,
    pub new_layout: u32,
    pub src_family: u32,
    pub dst_family: u32,
    pub image: Handle,
    pub range: SubresourceRange,
}

impl ImageMemoryBarrier2 {
    /// A layout change of every subresource of `image`, after `src` and before `dst` (stage, access).
    pub fn new(
        image: Handle,
        aspect: u32,
        (old_layout, new_layout): (u32, u32),
        src: (u64, u64),
        dst: (u64, u64),
    ) -> Self {
        ImageMemoryBarrier2 {
            s_type: ST_IMAGE_MEMORY_BARRIER_2,
            next: std::ptr::null(),
            src_stage: src.0,
            src_access: src.1,
            dst_stage: dst.0,
            dst_access: dst.1,
            old_layout,
            new_layout,
            src_family: super::QUEUE_FAMILY_IGNORED,
            dst_family: super::QUEUE_FAMILY_IGNORED,
            image,
            range: SubresourceRange::all(aspect),
        }
    }
}

#[repr(C)]
pub struct DependencyInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub memory_count: u32,
    pub memory: *const MemoryBarrier2,
    pub buffer_count: u32,
    pub buffers: *const c_void,
    pub image_count: u32,
    pub images: *const ImageMemoryBarrier2,
}

impl DependencyInfo {
    pub fn new(memory: &[MemoryBarrier2], images: &[ImageMemoryBarrier2]) -> Self {
        DependencyInfo {
            s_type: ST_DEPENDENCY_INFO,
            next: std::ptr::null(),
            flags: 0,
            memory_count: memory.len() as u32,
            memory: memory.as_ptr(),
            buffer_count: 0,
            buffers: std::ptr::null(),
            image_count: images.len() as u32,
            images: images.as_ptr(),
        }
    }
}

#[repr(C)]
pub struct SemaphoreSubmitInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub semaphore: Handle,
    pub value: u64,
    pub stage: u64,
    pub device_index: u32,
}

impl SemaphoreSubmitInfo {
    pub fn new(semaphore: Handle, value: u64, stage: u64) -> Self {
        SemaphoreSubmitInfo {
            s_type: ST_SEMAPHORE_SUBMIT_INFO,
            next: std::ptr::null(),
            semaphore,
            value,
            stage,
            device_index: 0,
        }
    }
}

#[repr(C)]
pub struct CommandBufferSubmitInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub buffer: VkCommandBuffer,
    pub device_mask: u32,
}

#[repr(C)]
pub struct SubmitInfo2 {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub wait_count: u32,
    pub waits: *const SemaphoreSubmitInfo,
    pub buffer_count: u32,
    pub buffers: *const CommandBufferSubmitInfo,
    pub signal_count: u32,
    pub signals: *const SemaphoreSubmitInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferCopy {
    pub src_offset: u64,
    pub dst_offset: u64,
    pub size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageSubresourceLayers {
    pub aspect: u32,
    pub mip: u32,
    pub base_layer: u32,
    pub layer_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferImageCopy {
    pub buffer_offset: u64,
    /// Texels per row in the buffer; 0 means tightly packed.
    pub row_length: u32,
    pub image_height: u32,
    pub subresource: ImageSubresourceLayers,
    pub offset: [i32; 3],
    pub extent: Extent3d,
}

/// One region of `vkCmdBlitImage`: corners as (x, y, z) from and to.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageBlit {
    pub src: ImageSubresourceLayers,
    pub src_corners: [[i32; 3]; 2],
    pub dst: ImageSubresourceLayers,
    pub dst_corners: [[i32; 3]; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect2d {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

/// `VkClearValue`: four floats for color, or depth then stencil.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ClearValue(pub [f32; 4]);

#[repr(C)]
pub struct RenderingAttachmentInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub view: Handle,
    pub layout: u32,
    pub resolve_mode: u32,
    pub resolve_view: Handle,
    pub resolve_layout: u32,
    pub load: u32,
    pub store: u32,
    pub clear: ClearValue,
}

impl RenderingAttachmentInfo {
    pub fn new(view: Handle, layout: u32, load: u32, clear: [f32; 4]) -> Self {
        RenderingAttachmentInfo {
            s_type: ST_RENDERING_ATTACHMENT_INFO,
            next: std::ptr::null(),
            view,
            layout,
            resolve_mode: 0,
            resolve_view: 0,
            resolve_layout: 0,
            load,
            store: STORE_STORE,
            clear: ClearValue(clear),
        }
    }
}

#[repr(C)]
pub struct RenderingInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub area: Rect2d,
    pub layer_count: u32,
    pub view_mask: u32,
    pub color_count: u32,
    pub colors: *const RenderingAttachmentInfo,
    pub depth: *const RenderingAttachmentInfo,
    pub stencil: *const RenderingAttachmentInfo,
}

/// `VkClearColorValue` for `vkCmdClearColorImage`.
pub type ClearColor = [f32; 4];

/// `vkCmdDrawIndexedIndirect`'s arguments (as Direct3D's, five numbers).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DrawIndexedIndirect {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}
