//! Memory, buffers, images, views, samplers and descriptors: their creation
//! infos, flags and formats (`vulkan_core.h`).

use super::{Bool, Handle};
use std::ffi::c_void;

pub const ST_MEMORY_ALLOCATE_INFO: u32 = 5;
pub const ST_BUFFER_CREATE_INFO: u32 = 12;
pub const ST_BUFFER_VIEW_CREATE_INFO: u32 = 13;
pub const ST_IMAGE_CREATE_INFO: u32 = 14;
pub const ST_IMAGE_VIEW_CREATE_INFO: u32 = 15;
pub const ST_SAMPLER_CREATE_INFO: u32 = 31;
pub const ST_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;
pub const ST_DESCRIPTOR_POOL_CREATE_INFO: u32 = 33;
pub const ST_DESCRIPTOR_SET_ALLOCATE_INFO: u32 = 34;
pub const ST_WRITE_DESCRIPTOR_SET: u32 = 35;
pub const ST_MEMORY_ALLOCATE_FLAGS_INFO: u32 = 1_000_060_000;
pub const ST_BUFFER_DEVICE_ADDRESS_INFO: u32 = 1_000_244_001;
pub const ST_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO: u32 = 1_000_161_000;
pub const ST_WRITE_DESCRIPTOR_SET_ACCELERATION_STRUCTURE: u32 = 1_000_150_007;
pub const ST_QUERY_POOL_CREATE_INFO: u32 = 11;

// VkMemoryPropertyFlags.
pub const MEMORY_DEVICE_LOCAL: u32 = 0x1;
pub const MEMORY_HOST_VISIBLE: u32 = 0x2;
pub const MEMORY_HOST_COHERENT: u32 = 0x4;
pub const MEMORY_HOST_CACHED: u32 = 0x8;
/// `VK_MEMORY_HEAP_DEVICE_LOCAL_BIT`.
pub const HEAP_DEVICE_LOCAL: u32 = 0x1;
/// `VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT`.
pub const MEMORY_ALLOCATE_DEVICE_ADDRESS: u32 = 0x2;

// VkBufferUsageFlags.
pub const BUFFER_TRANSFER_SRC: u32 = 0x1;
pub const BUFFER_TRANSFER_DST: u32 = 0x2;
pub const BUFFER_UNIFORM_TEXEL: u32 = 0x4;
pub const BUFFER_STORAGE_TEXEL: u32 = 0x8;
pub const BUFFER_UNIFORM: u32 = 0x10;
pub const BUFFER_STORAGE: u32 = 0x20;
pub const BUFFER_INDEX: u32 = 0x40;
pub const BUFFER_VERTEX: u32 = 0x80;
pub const BUFFER_INDIRECT: u32 = 0x100;
pub const BUFFER_DEVICE_ADDRESS: u32 = 0x2_0000;
pub const BUFFER_ACCELERATION_STRUCTURE_INPUT: u32 = 0x8_0000;
pub const BUFFER_ACCELERATION_STRUCTURE_STORAGE: u32 = 0x10_0000;

// VkImageUsageFlags.
pub const IMAGE_TRANSFER_SRC: u32 = 0x1;
pub const IMAGE_TRANSFER_DST: u32 = 0x2;
pub const IMAGE_SAMPLED: u32 = 0x4;
pub const IMAGE_STORAGE: u32 = 0x8;
pub const IMAGE_COLOR_ATTACHMENT: u32 = 0x10;
pub const IMAGE_DEPTH_ATTACHMENT: u32 = 0x20;

// VkFormat.
pub const FORMAT_UNDEFINED: u32 = 0;
pub const FORMAT_R8_UNORM: u32 = 9;
pub const FORMAT_R8G8B8A8_UNORM: u32 = 37;
pub const FORMAT_R8G8B8A8_UINT: u32 = 41;
pub const FORMAT_R8G8B8A8_SRGB: u32 = 43;
pub const FORMAT_B8G8R8A8_UNORM: u32 = 44;
pub const FORMAT_B8G8R8A8_SRGB: u32 = 50;
pub const FORMAT_R16G16B16A16_FLOAT: u32 = 97;
pub const FORMAT_R32_UINT: u32 = 98;
pub const FORMAT_R32_SINT: u32 = 99;
pub const FORMAT_R32_SFLOAT: u32 = 100;
pub const FORMAT_R32G32_UINT: u32 = 101;
pub const FORMAT_R32G32_SFLOAT: u32 = 103;
pub const FORMAT_R32G32B32_SFLOAT: u32 = 106;
pub const FORMAT_R32G32B32A32_UINT: u32 = 107;
pub const FORMAT_R32G32B32A32_SFLOAT: u32 = 109;
pub const FORMAT_R16G16_SFLOAT: u32 = 83;
pub const FORMAT_R11G11B10_UFLOAT: u32 = 122;
pub const FORMAT_D32_SFLOAT: u32 = 126;

// VkImageType, VkImageViewType, tiling, samples, aspects.
pub const IMAGE_TYPE_2D: u32 = 1;
pub const VIEW_TYPE_2D: u32 = 1;
pub const VIEW_TYPE_2D_ARRAY: u32 = 5;
pub const TILING_OPTIMAL: u32 = 0;
pub const TILING_LINEAR: u32 = 1;
pub const SAMPLES_1: u32 = 1;
pub const ASPECT_COLOR: u32 = 0x1;
pub const ASPECT_DEPTH: u32 = 0x2;

// VkImageLayout.
pub const LAYOUT_UNDEFINED: u32 = 0;
pub const LAYOUT_GENERAL: u32 = 1;
pub const LAYOUT_COLOR_ATTACHMENT: u32 = 2;
pub const LAYOUT_DEPTH_ATTACHMENT: u32 = 3;
pub const LAYOUT_DEPTH_READ_ONLY: u32 = 4;
pub const LAYOUT_SHADER_READ_ONLY: u32 = 5;
pub const LAYOUT_TRANSFER_SRC: u32 = 6;
pub const LAYOUT_TRANSFER_DST: u32 = 7;
pub const LAYOUT_PRESENT_SRC: u32 = 1_000_001_002;

// VkDescriptorType.
pub const DESCRIPTOR_SAMPLER: u32 = 0;
pub const DESCRIPTOR_SAMPLED_IMAGE: u32 = 2;
pub const DESCRIPTOR_STORAGE_IMAGE: u32 = 3;
pub const DESCRIPTOR_UNIFORM_TEXEL_BUFFER: u32 = 4;
pub const DESCRIPTOR_STORAGE_TEXEL_BUFFER: u32 = 5;
pub const DESCRIPTOR_UNIFORM_BUFFER: u32 = 6;
pub const DESCRIPTOR_STORAGE_BUFFER: u32 = 7;
pub const DESCRIPTOR_UNIFORM_BUFFER_DYNAMIC: u32 = 8;
pub const DESCRIPTOR_ACCELERATION_STRUCTURE: u32 = 1_000_150_000;

// VkDescriptorBindingFlags and pool/layout flags.
pub const BINDING_UPDATE_AFTER_BIND: u32 = 0x1;
pub const BINDING_UPDATE_UNUSED_WHILE_PENDING: u32 = 0x2;
pub const BINDING_PARTIALLY_BOUND: u32 = 0x4;
pub const POOL_FREE_DESCRIPTOR_SET: u32 = 0x1;
pub const POOL_UPDATE_AFTER_BIND: u32 = 0x2;
pub const LAYOUT_UPDATE_AFTER_BIND_POOL: u32 = 0x2;

// VkShaderStageFlags.
pub const STAGE_VERTEX: u32 = 0x1;
pub const STAGE_FRAGMENT: u32 = 0x10;
pub const STAGE_COMPUTE: u32 = 0x20;
pub const STAGE_ALL_GRAPHICS: u32 = 0x1f;
pub const STAGE_ALL: u32 = 0x7fff_ffff;

// VkFilter, VkSamplerAddressMode, mipmap modes.
pub const FILTER_NEAREST: u32 = 0;
pub const FILTER_LINEAR: u32 = 1;
pub const MIPMAP_NEAREST: u32 = 0;
pub const MIPMAP_LINEAR: u32 = 1;
pub const ADDRESS_REPEAT: u32 = 0;
pub const ADDRESS_CLAMP_TO_EDGE: u32 = 2;

// VkQueryType.
pub const QUERY_TIMESTAMP: u32 = 2;
pub const QUERY_ACCELERATION_STRUCTURE_COMPACTED_SIZE: u32 = 1_000_150_000;
pub const QUERY_RESULT_64: u32 = 0x1;
pub const QUERY_RESULT_WAIT: u32 = 0x2;

#[repr(C)]
pub struct MemoryAllocateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub size: u64,
    pub type_index: u32,
}

#[repr(C)]
pub struct MemoryAllocateFlagsInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub device_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct MemoryRequirements {
    pub size: u64,
    pub alignment: u64,
    pub type_bits: u32,
}

#[repr(C)]
pub struct BufferCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub size: u64,
    pub usage: u32,
    pub sharing_mode: u32,
    pub family_count: u32,
    pub families: *const u32,
}

impl BufferCreateInfo {
    pub fn new(size: u64, usage: u32) -> Self {
        BufferCreateInfo {
            s_type: ST_BUFFER_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            size,
            usage,
            sharing_mode: 0,
            family_count: 0,
            families: std::ptr::null(),
        }
    }
}

#[repr(C)]
pub struct BufferDeviceAddressInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub buffer: Handle,
}

#[repr(C)]
pub struct BufferViewCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub buffer: Handle,
    pub format: u32,
    pub offset: u64,
    pub range: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Extent3d {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[repr(C)]
pub struct ImageCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub image_type: u32,
    pub format: u32,
    pub extent: Extent3d,
    pub mip_levels: u32,
    pub array_layers: u32,
    pub samples: u32,
    pub tiling: u32,
    pub usage: u32,
    pub sharing_mode: u32,
    pub family_count: u32,
    pub families: *const u32,
    pub initial_layout: u32,
}

impl ImageCreateInfo {
    /// A 2D image (array) with one mip level, one sample, optimal tiling.
    pub fn new_2d(format: u32, (width, height): (u32, u32), layers: u32, usage: u32) -> Self {
        ImageCreateInfo {
            s_type: ST_IMAGE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            image_type: IMAGE_TYPE_2D,
            format,
            extent: Extent3d { width, height, depth: 1 },
            mip_levels: 1,
            array_layers: layers,
            samples: SAMPLES_1,
            tiling: TILING_OPTIMAL,
            usage,
            sharing_mode: 0,
            family_count: 0,
            families: std::ptr::null(),
            initial_layout: LAYOUT_UNDEFINED,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SubresourceRange {
    pub aspect: u32,
    pub base_mip: u32,
    pub mip_count: u32,
    pub base_layer: u32,
    pub layer_count: u32,
}

impl SubresourceRange {
    /// Every mip level and layer of one aspect.
    pub fn all(aspect: u32) -> Self {
        SubresourceRange {
            aspect,
            base_mip: 0,
            mip_count: super::REMAINING,
            base_layer: 0,
            layer_count: super::REMAINING,
        }
    }
}

#[repr(C)]
pub struct ImageViewCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub image: Handle,
    pub view_type: u32,
    pub format: u32,
    /// r, g, b, a swizzles; 0 is identity.
    pub components: [u32; 4],
    pub range: SubresourceRange,
}

#[repr(C)]
pub struct SamplerCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub mag_filter: u32,
    pub min_filter: u32,
    pub mipmap_mode: u32,
    pub address: [u32; 3],
    pub mip_lod_bias: f32,
    pub anisotropy_enable: Bool,
    pub max_anisotropy: f32,
    pub compare_enable: Bool,
    pub compare_op: u32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub border_color: u32,
    pub unnormalized: Bool,
}

#[repr(C)]
pub struct DescriptorSetLayoutBinding {
    pub binding: u32,
    pub descriptor_type: u32,
    pub count: u32,
    pub stages: u32,
    pub immutable_samplers: *const Handle,
}

#[repr(C)]
pub struct DescriptorSetLayoutCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub binding_count: u32,
    pub bindings: *const DescriptorSetLayoutBinding,
}

#[repr(C)]
pub struct DescriptorSetLayoutBindingFlagsCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub binding_count: u32,
    pub flags: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DescriptorPoolSize {
    pub descriptor_type: u32,
    pub count: u32,
}

#[repr(C)]
pub struct DescriptorPoolCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub max_sets: u32,
    pub size_count: u32,
    pub sizes: *const DescriptorPoolSize,
}

#[repr(C)]
pub struct DescriptorSetAllocateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub pool: Handle,
    pub count: u32,
    pub layouts: *const Handle,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct DescriptorImageInfo {
    pub sampler: Handle,
    pub view: Handle,
    pub layout: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct DescriptorBufferInfo {
    pub buffer: Handle,
    pub offset: u64,
    pub range: u64,
}

#[repr(C)]
pub struct WriteDescriptorSet {
    pub s_type: u32,
    pub next: *const c_void,
    pub set: Handle,
    pub binding: u32,
    pub array_element: u32,
    pub count: u32,
    pub descriptor_type: u32,
    pub images: *const DescriptorImageInfo,
    pub buffers: *const DescriptorBufferInfo,
    pub texel_views: *const Handle,
}

#[repr(C)]
pub struct WriteDescriptorSetAccelerationStructure {
    pub s_type: u32,
    pub next: *const c_void,
    pub count: u32,
    pub structures: *const Handle,
}

#[repr(C)]
pub struct QueryPoolCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub query_type: u32,
    pub count: u32,
    pub statistics: u32,
}
