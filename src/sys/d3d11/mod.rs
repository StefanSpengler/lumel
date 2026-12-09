//! Direct3D 11: constants and structs (values from the Windows 10 SDK's
//! `d3d11.h`, `d3dcommon.h` and `dxgiformat.h`), device creation, and typed
//! handles for what a device makes. The device's calls are in `device.rs`,
//! the drawing calls in `context.rs`, compute shaders and the views they
//! write in `compute.rs`.

mod compute;
mod context;
mod device;

pub use context::{Context, Mapped};
pub use device::{create_device, Device, DriverType};

use super::com::{Com, Guid};
use std::ffi::{c_char, c_void};

// Formats (DXGI_FORMAT).
pub const FORMAT_UNKNOWN: u32 = 0;
pub const FORMAT_R32G32B32A32_FLOAT: u32 = 2;
pub const FORMAT_R32G32B32_FLOAT: u32 = 6;
pub const FORMAT_R32G32_FLOAT: u32 = 16;
/// Four float16 channels: the scene's light, before the tone map.
pub const FORMAT_R16G16B16A16_FLOAT: u32 = 10;
/// Four bytes a texel with no meaning yet: views read them as sRGB colors or as numbers.
pub const FORMAT_R8G8B8A8_TYPELESS: u32 = 27;
pub const FORMAT_R8G8B8A8_UNORM: u32 = 28;
/// The same bytes, read as sRGB: shaders get linear light, converted before filtering.
pub const FORMAT_R8G8B8A8_UNORM_SRGB: u32 = 29;
pub const FORMAT_B8G8R8A8_UNORM: u32 = 87;
pub const FORMAT_R32_TYPELESS: u32 = 39;
pub const FORMAT_D32_FLOAT: u32 = 40;
pub const FORMAT_R32_FLOAT: u32 = 41;
pub const FORMAT_R32_UINT: u32 = 42;
pub const FORMAT_R32_SINT: u32 = 43;
pub const FORMAT_R32G32B32A32_UINT: u32 = 3;
pub const FORMAT_R8G8B8A8_UINT: u32 = 30;
pub const FORMAT_R32G32_UINT: u32 = 17;
pub const FORMAT_R32G32_SINT: u32 = 18;
pub const FORMAT_R8_UINT: u32 = 62;
/// One byte a texel read as 0 to 1: the sun's shadow mask.
pub const FORMAT_R8_UNORM: u32 = 61;
/// 10 + 10 + 10 + 2 bits read as 0 to 1: the per-pixel normal and roughness.
pub const FORMAT_R10G10B10A2_UNORM: u32 = 24;
/// Two float16 channels: the per-pixel motion.
pub const FORMAT_R16G16_FLOAT: u32 = 34;

pub const USAGE_DEFAULT: u32 = 0;
pub const USAGE_IMMUTABLE: u32 = 1;
pub const USAGE_DYNAMIC: u32 = 2;
pub const USAGE_STAGING: u32 = 3;

pub const BIND_VERTEX_BUFFER: u32 = 0x1;
pub const BIND_INDEX_BUFFER: u32 = 0x2;
pub const BIND_CONSTANT_BUFFER: u32 = 0x4;
pub const BIND_SHADER_RESOURCE: u32 = 0x8;
pub const BIND_RENDER_TARGET: u32 = 0x20;
pub const BIND_DEPTH_STENCIL: u32 = 0x40;
pub const BIND_UNORDERED_ACCESS: u32 = 0x80;
/// `D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS`: a buffer of indirect draw arguments.
pub const MISC_DRAWINDIRECT_ARGS: u32 = 0x10;

pub const CPU_ACCESS_WRITE: u32 = 0x10000;
pub const CPU_ACCESS_READ: u32 = 0x20000;
pub const MAP_READ: u32 = 1;
pub const MAP_WRITE_DISCARD: u32 = 4;

/// `InputElementDesc::input_slot_class`: per vertex, or per instance (D3D11_INPUT_CLASSIFICATION).
pub const INPUT_PER_VERTEX: u32 = 0;
pub const INPUT_PER_INSTANCE: u32 = 1;

pub const TOPOLOGY_LINELIST: u32 = 2;
pub const TOPOLOGY_TRIANGLELIST: u32 = 4;

pub const FILL_SOLID: u32 = 3;
pub const CULL_NONE: u32 = 1;
pub const CULL_FRONT: u32 = 2;
pub const CULL_BACK: u32 = 3;

pub const COMPARISON_LESS: u32 = 2;
pub const COMPARISON_EQUAL: u32 = 3;
pub const COMPARISON_LESS_EQUAL: u32 = 4;
pub const COMPARISON_ALWAYS: u32 = 8;
pub const DEPTH_WRITE_ZERO: u32 = 0;
pub const DEPTH_WRITE_ALL: u32 = 1;
pub const STENCIL_OP_KEEP: u32 = 1;

pub const FILTER_POINT: u32 = 0;
/// Linear between texels and between mip levels (D3D11_FILTER_MIN_MAG_MIP_LINEAR).
pub const FILTER_TRILINEAR: u32 = 0x15;
pub const ADDRESS_WRAP: u32 = 1;
pub const ADDRESS_CLAMP: u32 = 3;
pub const COMPARISON_NEVER: u32 = 1;

/// A typed buffer: the union holds (first element, element count).
pub const SRV_DIMENSION_BUFFER: u32 = 1;
pub const SRV_DIMENSION_TEXTURE2D: u32 = 4;
/// The union then holds (most detailed mip, mip levels, first layer, layers).
pub const SRV_DIMENSION_TEXTURE2DARRAY: u32 = 5;
/// A typed buffer written by a compute shader: the union holds (first element, element count, flags).
pub const UAV_DIMENSION_BUFFER: u32 = 1;
/// A 2D texture written by a compute shader: the union holds the mip slice.
pub const UAV_DIMENSION_TEXTURE2D: u32 = 4;
/// The union then holds (mip slice, first layer, layers).
pub const UAV_DIMENSION_TEXTURE2DARRAY: u32 = 5;
pub const DSV_DIMENSION_TEXTURE2D: u32 = 3;
/// The union then holds (mip slice, first layer, layers).
pub const DSV_DIMENSION_TEXTURE2DARRAY: u32 = 4;
pub const CLEAR_DEPTH: u32 = 0x1;

pub const BLEND_ZERO: u32 = 1;
pub const BLEND_ONE: u32 = 2;
pub const BLEND_SRC_ALPHA: u32 = 5;
pub const BLEND_INV_SRC_ALPHA: u32 = 6;
pub const BLEND_SRC_COLOR: u32 = 3;
pub const BLEND_OP_ADD: u32 = 1;
pub const COLOR_WRITE_ALL: u8 = 0xF;

pub const QUERY_EVENT: u32 = 0;
pub const QUERY_TIMESTAMP: u32 = 2;
pub const QUERY_TIMESTAMP_DISJOINT: u32 = 3;

pub const IID_TEXTURE2D: Guid =
    Guid { data1: 0x6f15aaf2, data2: 0xd208, data3: 0x4e89, data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c] };
pub const IID_INFO_QUEUE: Guid =
    Guid { data1: 0x6543dbb6, data2: 0x1b48, data3: 0x42f5, data4: [0xab, 0x82, 0xe9, 0x7e, 0xc7, 0x43, 0x26, 0xf6] };

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferDesc {
    pub byte_width: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub structure_byte_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SubresourceData {
    pub sys_mem: *const c_void,
    pub sys_mem_pitch: u32,
    pub sys_mem_slice_pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SampleDesc {
    pub count: u32,
    pub quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Texture2dDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample_desc: SampleDesc,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}

/// `D3D11_SHADER_RESOURCE_VIEW_DESC`; for a 2D texture the union holds
/// (most detailed mip, mip levels).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ShaderViewDesc {
    pub format: u32,
    pub view_dimension: u32,
    pub union: [u32; 4],
}

/// `D3D11_UNORDERED_ACCESS_VIEW_DESC`; for a buffer the union holds
/// (first element, element count, flags).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UnorderedViewDesc {
    pub format: u32,
    pub view_dimension: u32,
    pub union: [u32; 3],
}

/// `D3D11_DEPTH_STENCIL_VIEW_DESC`; for a 2D texture the union holds the mip slice.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DepthViewDesc {
    pub format: u32,
    pub view_dimension: u32,
    pub flags: u32,
    pub union: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InputElementDesc {
    pub semantic_name: *const c_char,
    pub semantic_index: u32,
    pub format: u32,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub input_slot_class: u32,
    pub instance_data_step_rate: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RasterizerDesc {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: i32,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: i32,
    pub scissor_enable: i32,
    pub multisample_enable: i32,
    pub antialiased_line_enable: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StencilOpDesc {
    pub fail_op: u32,
    pub depth_fail_op: u32,
    pub pass_op: u32,
    pub func: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DepthStencilDesc {
    pub depth_enable: i32,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: i32,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: StencilOpDesc,
    pub back_face: StencilOpDesc,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RenderTargetBlendDesc {
    pub blend_enable: i32,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub render_target_write_mask: u8,
}

/// A box of texels (D3D11_BOX): left/top/front inclusive, right/bottom/back exclusive.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TexelBox {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BlendDesc {
    pub alpha_to_coverage_enable: i32,
    pub independent_blend_enable: i32,
    pub render_target: [RenderTargetBlendDesc; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Viewport {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TimestampDisjoint {
    pub frequency: u64,
    pub disjoint: i32,
}

/// What a query's answer is copied into, byte by byte ([`Context::query_data`]).
///
/// # Safety
/// Every bit pattern must be a valid value: plain numbers only, no
/// references, enums or `bool`s.
pub unsafe trait QueryAnswer: Default + Copy {}
unsafe impl QueryAnswer for u64 {}
unsafe impl QueryAnswer for TimestampDisjoint {}

/// One message from the debug layer (`D3D11_MESSAGE`).
#[repr(C)]
pub struct Message {
    pub category: u32,
    pub severity: u32,
    pub id: u32,
    pub description: *const c_char,
    pub description_byte_length: usize,
}

/// Typed handles for what a device makes, so a buffer can't be passed
/// where a texture is expected. `.0` is the interface for calls that take any resource.
macro_rules! handles {
    ($($name:ident),*) => {$(
        #[derive(Clone)]
        pub struct $name(pub Com);
    )*};
}
handles!(
    Buffer,
    Texture2d,
    ShaderView,
    RenderView,
    DepthView,
    InputLayout,
    VertexShader,
    PixelShader,
    BlendState,
    DepthState,
    RasterizerState,
    Sampler,
    Query,
    ComputeShader,
    UnorderedView
);
