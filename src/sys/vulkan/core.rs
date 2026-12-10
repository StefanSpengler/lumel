//! Instance, physical device and device structs: creation infos, the
//! feature structs a device is probed and made with (1.0, 1.2, 1.3, ray
//! query, acceleration structures), properties and limits, queue families,
//! and the debug messenger's. Layouts from `vulkan_core.h`, in order.

use super::{Bool, Handle};
use std::ffi::{c_char, c_void};

// VkStructureType values for the structs here.
pub const ST_APPLICATION_INFO: u32 = 0;
pub const ST_INSTANCE_CREATE_INFO: u32 = 1;
pub const ST_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
pub const ST_DEVICE_CREATE_INFO: u32 = 3;
pub const ST_PHYSICAL_DEVICE_FEATURES_2: u32 = 1_000_059_000;
pub const ST_PHYSICAL_DEVICE_PROPERTIES_2: u32 = 1_000_059_001;
pub const ST_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES: u32 = 51;
pub const ST_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES: u32 = 53;
pub const ST_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES: u32 = 1_000_150_013;
pub const ST_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_PROPERTIES: u32 = 1_000_150_014;
pub const ST_PHYSICAL_DEVICE_RAY_QUERY_FEATURES: u32 = 1_000_348_013;
pub const ST_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES: u32 = 1_000_286_000;
pub const ST_DEBUG_UTILS_MESSENGER_CREATE_INFO: u32 = 1_000_128_004;

// VkPhysicalDeviceType.
pub const DEVICE_TYPE_INTEGRATED: u32 = 1;
pub const DEVICE_TYPE_DISCRETE: u32 = 2;
pub const DEVICE_TYPE_VIRTUAL: u32 = 3;
pub const DEVICE_TYPE_CPU: u32 = 4;

// VkQueueFlags.
pub const QUEUE_GRAPHICS: u32 = 0x1;
pub const QUEUE_COMPUTE: u32 = 0x2;
pub const QUEUE_TRANSFER: u32 = 0x4;

#[repr(C)]
pub struct ApplicationInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub application_name: *const c_char,
    pub application_version: u32,
    pub engine_name: *const c_char,
    pub engine_version: u32,
    pub api_version: u32,
}

#[repr(C)]
pub struct InstanceCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub application_info: *const ApplicationInfo,
    pub layer_count: u32,
    pub layers: *const *const c_char,
    pub extension_count: u32,
    pub extensions: *const *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LayerProperties {
    pub layer_name: [c_char; 256],
    pub spec_version: u32,
    pub implementation_version: u32,
    pub description: [c_char; 256],
}

impl Default for LayerProperties {
    fn default() -> Self {
        LayerProperties { layer_name: [0; 256], spec_version: 0, implementation_version: 0, description: [0; 256] }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ExtensionProperties {
    pub extension_name: [c_char; 256],
    pub spec_version: u32,
}

impl Default for ExtensionProperties {
    fn default() -> Self {
        ExtensionProperties { extension_name: [0; 256], spec_version: 0 }
    }
}

#[repr(C)]
pub struct DeviceQueueCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub family: u32,
    pub count: u32,
    pub priorities: *const f32,
}

#[repr(C)]
pub struct DeviceCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub queue_info_count: u32,
    pub queue_infos: *const DeviceQueueCreateInfo,
    pub layer_count: u32,
    pub layers: *const *const c_char,
    pub extension_count: u32,
    pub extensions: *const *const c_char,
    /// Null: the 1.0 features go in a `PhysicalDeviceFeatures2` on `next`.
    pub enabled_features: *const PhysicalDeviceFeatures,
}

/// `VkPhysicalDeviceFeatures`: 55 booleans, read and set by index (`F_*`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalDeviceFeatures(pub [Bool; 55]);

impl Default for PhysicalDeviceFeatures {
    fn default() -> Self {
        PhysicalDeviceFeatures([0; 55])
    }
}

// Indexes into `PhysicalDeviceFeatures`, in the header's order.
pub const F_IMAGE_CUBE_ARRAY: usize = 2;
pub const F_INDEPENDENT_BLEND: usize = 3;
pub const F_MULTI_DRAW_INDIRECT: usize = 9;
pub const F_DRAW_INDIRECT_FIRST_INSTANCE: usize = 10;
pub const F_DEPTH_CLAMP: usize = 11;
pub const F_SAMPLER_ANISOTROPY: usize = 19;
pub const F_FRAGMENT_STORES_AND_ATOMICS: usize = 26;
pub const F_SHADER_STORAGE_IMAGE_WRITE_WITHOUT_FORMAT: usize = 32;
pub const F_SHADER_INT64: usize = 40;

#[repr(C)]
pub struct PhysicalDeviceFeatures2 {
    pub s_type: u32,
    pub next: *mut c_void,
    pub features: PhysicalDeviceFeatures,
}

/// `VkPhysicalDeviceVulkan12Features`: 47 booleans after the header (`V12_*` index them).
#[repr(C)]
pub struct PhysicalDeviceVulkan12Features {
    pub s_type: u32,
    pub next: *mut c_void,
    pub f: [Bool; 47],
}

pub const V12_DRAW_INDIRECT_COUNT: usize = 1;
pub const V12_DESCRIPTOR_INDEXING: usize = 9;
pub const V12_SAMPLED_IMAGE_ARRAY_NON_UNIFORM_INDEXING: usize = 14;
pub const V12_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING: usize = 15;
pub const V12_SAMPLED_IMAGE_UPDATE_AFTER_BIND: usize = 21;
pub const V12_STORAGE_IMAGE_UPDATE_AFTER_BIND: usize = 22;
pub const V12_STORAGE_BUFFER_UPDATE_AFTER_BIND: usize = 23;
pub const V12_UPDATE_UNUSED_WHILE_PENDING: usize = 26;
pub const V12_PARTIALLY_BOUND: usize = 27;
pub const V12_VARIABLE_DESCRIPTOR_COUNT: usize = 28;
pub const V12_RUNTIME_DESCRIPTOR_ARRAY: usize = 29;
pub const V12_SCALAR_BLOCK_LAYOUT: usize = 31;
pub const V12_HOST_QUERY_RESET: usize = 36;
pub const V12_TIMELINE_SEMAPHORE: usize = 37;
pub const V12_BUFFER_DEVICE_ADDRESS: usize = 38;

/// `VkPhysicalDeviceVulkan13Features`: 15 booleans (`V13_*`).
#[repr(C)]
pub struct PhysicalDeviceVulkan13Features {
    pub s_type: u32,
    pub next: *mut c_void,
    pub f: [Bool; 15],
}

pub const V13_SYNCHRONIZATION2: usize = 9;
pub const V13_DYNAMIC_RENDERING: usize = 12;
pub const V13_MAINTENANCE4: usize = 14;

#[repr(C)]
pub struct PhysicalDeviceAccelerationStructureFeatures {
    pub s_type: u32,
    pub next: *mut c_void,
    pub acceleration_structure: Bool,
    pub capture_replay: Bool,
    pub indirect_build: Bool,
    pub host_commands: Bool,
    pub update_after_bind: Bool,
}

#[repr(C)]
pub struct PhysicalDeviceRayQueryFeatures {
    pub s_type: u32,
    pub next: *mut c_void,
    pub ray_query: Bool,
}

/// `VK_EXT_robustness2`: `null_descriptor` lets an unbound register read zeros, as on Direct3D.
#[repr(C)]
pub struct PhysicalDeviceRobustness2Features {
    pub s_type: u32,
    pub next: *mut c_void,
    pub robust_buffer_access2: Bool,
    pub robust_image_access2: Bool,
    pub null_descriptor: Bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicalDeviceLimits {
    pub max_image_dimension: [u32; 4],
    pub max_image_array_layers: u32,
    pub max_texel_buffer_elements: u32,
    pub max_uniform_buffer_range: u32,
    pub max_storage_buffer_range: u32,
    pub max_push_constants_size: u32,
    pub max_memory_allocation_count: u32,
    pub max_sampler_allocation_count: u32,
    pub buffer_image_granularity: u64,
    pub sparse_address_space_size: u64,
    pub max_bound_descriptor_sets: u32,
    /// Per stage: samplers, uniform buffers, storage buffers, sampled images, storage images, input attachments.
    pub max_per_stage_descriptors: [u32; 6],
    pub max_per_stage_resources: u32,
    /// Per set: samplers, uniform buffers (+dynamic), storage buffers (+dynamic), sampled images, storage images, input attachments.
    pub max_descriptor_set: [u32; 8],
    pub vertex_input: [u32; 5],
    pub tessellation: [u32; 8],
    pub geometry: [u32; 5],
    pub fragment: [u32; 4],
    pub max_compute_shared_memory_size: u32,
    pub max_compute_work_group_count: [u32; 3],
    pub max_compute_work_group_invocations: u32,
    pub max_compute_work_group_size: [u32; 3],
    pub precision_bits: [u32; 3],
    pub max_draw_indexed_index_value: u32,
    pub max_draw_indirect_count: u32,
    pub max_sampler_lod_bias: f32,
    pub max_sampler_anisotropy: f32,
    pub max_viewports: u32,
    pub max_viewport_dimensions: [u32; 2],
    pub viewport_bounds_range: [f32; 2],
    pub viewport_sub_pixel_bits: u32,
    pub min_memory_map_alignment: usize,
    pub min_texel_buffer_offset_alignment: u64,
    pub min_uniform_buffer_offset_alignment: u64,
    pub min_storage_buffer_offset_alignment: u64,
    pub texel_offsets: [i32; 4],
    pub interpolation_offsets: [f32; 2],
    pub sub_pixel_interpolation_offset_bits: u32,
    pub max_framebuffer: [u32; 3],
    pub framebuffer_sample_counts: [u32; 4],
    pub max_color_attachments: u32,
    pub sampled_image_sample_counts: [u32; 4],
    pub storage_image_sample_counts: u32,
    pub max_sample_mask_words: u32,
    pub timestamp_compute_and_graphics: Bool,
    /// Nanoseconds per timestamp tick.
    pub timestamp_period: f32,
    pub clip_cull: [u32; 3],
    pub discrete_queue_priorities: u32,
    pub point_line: [f32; 6],
    pub strict_lines: Bool,
    pub standard_sample_locations: Bool,
    pub optimal_buffer_copy_offset_alignment: u64,
    pub optimal_buffer_copy_row_pitch_alignment: u64,
    pub non_coherent_atom_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PhysicalDeviceProperties {
    pub api_version: u32,
    pub driver_version: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_type: u32,
    pub device_name: [c_char; 256],
    pub pipeline_cache_uuid: [u8; 16],
    pub limits: PhysicalDeviceLimits,
    pub sparse: [Bool; 5],
}

impl Default for PhysicalDeviceProperties {
    fn default() -> Self {
        // SAFETY: plain numbers and arrays; all zeros is a valid value.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
pub struct PhysicalDeviceProperties2 {
    pub s_type: u32,
    pub next: *mut c_void,
    pub properties: PhysicalDeviceProperties,
}

#[repr(C)]
#[derive(Default)]
pub struct PhysicalDeviceAccelerationStructureProperties {
    pub s_type: u32,
    pub next: usize,
    pub max_geometry_count: u64,
    pub max_instance_count: u64,
    pub max_primitive_count: u64,
    pub max_per_stage: u32,
    pub max_per_stage_update_after_bind: u32,
    pub max_per_set: u32,
    pub max_per_set_update_after_bind: u32,
    pub min_scratch_offset_alignment: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct MemoryType {
    pub property_flags: u32,
    pub heap_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct MemoryHeap {
    pub size: u64,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct PhysicalDeviceMemoryProperties {
    pub type_count: u32,
    pub types: [MemoryType; 32],
    pub heap_count: u32,
    pub heaps: [MemoryHeap; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct QueueFamilyProperties {
    pub flags: u32,
    pub count: u32,
    pub timestamp_valid_bits: u32,
    pub min_image_transfer_granularity: [u32; 3],
}

/// `VkFormatProperties`: what a format supports in each tiling and in buffers.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct FormatProperties {
    pub linear_tiling: u32,
    pub optimal_tiling: u32,
    pub buffer: u32,
}

/// `VkFormatFeatureFlagBits` the renderer asks about.
pub const FORMAT_FEATURE_SAMPLED_IMAGE: u32 = 0x1;
pub const FORMAT_FEATURE_STORAGE_IMAGE: u32 = 0x2;
pub const FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR: u32 = 0x1000;

/// Severity bits of the debug messenger: warnings and errors.
pub const DEBUG_SEVERITY_WARNING: u32 = 0x100;
pub const DEBUG_SEVERITY_ERROR: u32 = 0x1000;
/// General, validation and performance messages.
pub const DEBUG_TYPES_ALL: u32 = 0x7;

pub type DebugCallback =
    unsafe extern "system" fn(u32, u32, *const DebugUtilsMessengerCallbackData, *mut c_void) -> Bool;

#[repr(C)]
pub struct DebugUtilsMessengerCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub severity: u32,
    pub types: u32,
    pub callback: DebugCallback,
    pub user_data: *mut c_void,
}

/// The start of `VkDebugUtilsMessengerCallbackDataEXT`: only the message is read.
#[repr(C)]
pub struct DebugUtilsMessengerCallbackData {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub message_id_name: *const c_char,
    pub message_id_number: i32,
    pub message: *const c_char,
}

/// A debug messenger handle and its owner's pointer (kept with the instance).
pub type DebugMessenger = Handle;
