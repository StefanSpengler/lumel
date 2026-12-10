//! Direct3D 12: constants and structs (values and layouts from the Windows
//! SDK's `d3d12.h`, checked against 10.0.26100.0), and the typed handles a
//! device makes. Device creation, the feature probe and the calls that make
//! things are in `device.rs`; the command list's calls in `list.rs`; the
//! queue, fences and allocators in `queue.rs`; pipeline states and root
//! signatures in `pso.rs`; acceleration structures in `rt.rs`.
//!
//! Formats are DXGI's (`super::dxgi::FORMAT_*`). The blend, comparison,
//! cull, filter and stencil values below are the ones Direct3D 12 kept from 11.
//!
//! COM methods that return a struct (a descriptor heap's start, a
//! resource's description) take a hidden out pointer on Windows: the SDK's
//! C headers spell them `(This, RetVal)`, and so do these bindings.

mod device;
mod list;
mod pso;
mod queue;
pub mod rt;

pub use device::{create_device, Device, Features};
pub use list::CommandList;
pub use pso::*;
pub use queue::{Allocator, Fence, Queue};

use super::com::{Com, Guid};
use std::ffi::{c_char, c_void};

/// `InputElementDesc::input_slot_class`: per vertex, or per instance.
pub const INPUT_PER_VERTEX: u32 = 0;
pub const INPUT_PER_INSTANCE: u32 = 1;

pub const FILL_SOLID: u32 = 3;
pub const CULL_NONE: u32 = 1;
pub const CULL_FRONT: u32 = 2;
pub const CULL_BACK: u32 = 3;

pub const COMPARISON_NEVER: u32 = 1;
pub const COMPARISON_LESS: u32 = 2;
pub const COMPARISON_EQUAL: u32 = 3;
pub const COMPARISON_LESS_EQUAL: u32 = 4;
pub const COMPARISON_ALWAYS: u32 = 8;
pub const STENCIL_OP_KEEP: u32 = 1;

/// Linear between texels and between mip levels (`D3D12_FILTER_MIN_MAG_MIP_LINEAR`).
pub const FILTER_TRILINEAR: u32 = 0x15;
pub const ADDRESS_WRAP: u32 = 1;

pub const BLEND_ZERO: u32 = 1;
pub const BLEND_ONE: u32 = 2;
pub const BLEND_SRC_COLOR: u32 = 3;
pub const BLEND_SRC_ALPHA: u32 = 5;
pub const BLEND_INV_SRC_ALPHA: u32 = 6;
pub const BLEND_OP_ADD: u32 = 1;
pub const COLOR_WRITE_ALL: u8 = 0xF;

/// One vertex input (`D3D12_INPUT_ELEMENT_DESC`).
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

/// One message from the debug layer (`D3D12_MESSAGE`).
#[repr(C)]
pub struct Message {
    pub category: u32,
    pub severity: u32,
    pub id: u32,
    pub description: *const c_char,
    pub description_byte_length: usize,
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid { data1, data2, data3, data4 }
}

pub const IID_DEVICE: Guid = guid(0x189819f1, 0x1db6, 0x4b57, [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7]);
pub const IID_DEVICE5: Guid = guid(0x8b4f173b, 0x2fea, 0x4b80, [0x8f, 0x58, 0x43, 0x07, 0x19, 0x1a, 0xb9, 0x5d]);
pub const IID_QUEUE: Guid = guid(0x0ec870a6, 0x5d7e, 0x4c22, [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed]);
pub const IID_ALLOCATOR: Guid = guid(0x6102dee4, 0xaf59, 0x4b09, [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24]);
pub const IID_LIST: Guid = guid(0x5b160d0f, 0xac1b, 0x4185, [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55]);
pub const IID_LIST4: Guid = guid(0x8754318e, 0xd3a9, 0x4541, [0x98, 0xcf, 0x64, 0x5b, 0x50, 0xdc, 0x48, 0x74]);
pub const IID_FENCE: Guid = guid(0x0a753dcf, 0xc4d8, 0x4b91, [0xad, 0xf6, 0xbe, 0x5a, 0x60, 0xd9, 0x5a, 0x76]);
pub const IID_RESOURCE: Guid = guid(0x696442be, 0xa72e, 0x4059, [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad]);
pub const IID_DESCRIPTOR_HEAP: Guid =
    guid(0x8efb471d, 0x616c, 0x4f49, [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51]);
pub const IID_ROOT_SIGNATURE: Guid = guid(0xc54a6b66, 0x72df, 0x4ee8, [0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14]);
pub const IID_PIPELINE_STATE: Guid = guid(0x765a30f3, 0xf624, 0x4c6f, [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45]);
pub const IID_COMMAND_SIGNATURE: Guid =
    guid(0xc36a797c, 0xec80, 0x4f0a, [0x89, 0x85, 0xa7, 0xb2, 0x47, 0x50, 0x82, 0xd1]);
pub const IID_QUERY_HEAP: Guid = guid(0x0d9658ae, 0xed45, 0x469e, [0xa6, 0x1d, 0x97, 0x0e, 0xc5, 0x83, 0xca, 0xb4]);
pub const IID_DEBUG: Guid = guid(0x344488b7, 0x6846, 0x474b, [0xb9, 0x89, 0xf0, 0x27, 0x44, 0x82, 0x45, 0xe0]);
pub const IID_INFO_QUEUE: Guid = guid(0x0742a90b, 0xc387, 0x483f, [0xb9, 0x46, 0x30, 0xa7, 0xe4, 0xe6, 0x14, 0x58]);
pub const IID_FACTORY4: Guid = guid(0x1bc6ea02, 0xef36, 0x464f, [0xbf, 0x0c, 0x21, 0xca, 0x39, 0xe5, 0x16, 0x8a]);

// D3D12_RESOURCE_STATES.
pub const STATE_COMMON: u32 = 0;
pub const STATE_VERTEX_AND_CONSTANT_BUFFER: u32 = 0x1;
pub const STATE_INDEX_BUFFER: u32 = 0x2;
pub const STATE_RENDER_TARGET: u32 = 0x4;
pub const STATE_UNORDERED_ACCESS: u32 = 0x8;
pub const STATE_DEPTH_WRITE: u32 = 0x10;
pub const STATE_DEPTH_READ: u32 = 0x20;
pub const STATE_NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
pub const STATE_PIXEL_SHADER_RESOURCE: u32 = 0x80;
pub const STATE_INDIRECT_ARGUMENT: u32 = 0x200;
pub const STATE_COPY_DEST: u32 = 0x400;
pub const STATE_COPY_SOURCE: u32 = 0x800;
/// What an upload heap's resources must stay in.
pub const STATE_GENERIC_READ: u32 = 0xac3;
pub const STATE_RAYTRACING_ACCELERATION_STRUCTURE: u32 = 0x40_0000;
pub const STATE_PRESENT: u32 = 0;

// D3D12_HEAP_TYPE.
pub const HEAP_DEFAULT: u32 = 1;
pub const HEAP_UPLOAD: u32 = 2;
pub const HEAP_READBACK: u32 = 3;

pub const DIMENSION_BUFFER: u32 = 1;
pub const DIMENSION_TEXTURE2D: u32 = 3;
pub const LAYOUT_UNKNOWN: u32 = 0;
pub const LAYOUT_ROW_MAJOR: u32 = 1;

// D3D12_RESOURCE_FLAGS.
pub const RESOURCE_ALLOW_RENDER_TARGET: u32 = 0x1;
pub const RESOURCE_ALLOW_DEPTH_STENCIL: u32 = 0x2;
pub const RESOURCE_ALLOW_UNORDERED_ACCESS: u32 = 0x4;

// D3D12_DESCRIPTOR_HEAP_TYPE and flags.
pub const HEAP_CBV_SRV_UAV: u32 = 0;
pub const HEAP_RTV: u32 = 2;
pub const HEAP_DSV: u32 = 3;
pub const HEAP_SHADER_VISIBLE: u32 = 1;

// D3D12_COMMAND_LIST_TYPE.
pub const LIST_DIRECT: u32 = 0;

// View dimensions (SRV, RTV, DSV, UAV).
pub const SRV_BUFFER: u32 = 1;
pub const SRV_TEXTURE2D: u32 = 4;
pub const SRV_TEXTURE2DARRAY: u32 = 5;
pub const SRV_ACCELERATION_STRUCTURE: u32 = 11;
pub const RTV_TEXTURE2D: u32 = 4;
pub const DSV_TEXTURE2D: u32 = 3;
pub const DSV_TEXTURE2DARRAY: u32 = 4;
pub const UAV_BUFFER: u32 = 1;
pub const UAV_TEXTURE2D: u32 = 4;
/// `UavDesc` then holds the mip slice and first layer in `first` (low, high word), the layers in `count`.
pub const UAV_TEXTURE2DARRAY: u32 = 5;
/// `D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING`: r, g, b, a as they are.
pub const DEFAULT_MAPPING: u32 = 0x1688;

pub const BARRIER_TRANSITION: u32 = 0;
pub const BARRIER_UAV: u32 = 2;
pub const ALL_SUBRESOURCES: u32 = 0xffff_ffff;

/// `D3D12_QUERY_HEAP_TYPE_TIMESTAMP` and `D3D12_QUERY_TYPE_TIMESTAMP`.
pub const QUERY_HEAP_TIMESTAMP: u32 = 1;
pub const QUERY_TIMESTAMP: u32 = 2;

/// A place on the CPU side of a descriptor heap.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuHandle(pub usize);

/// A place in a shader-visible descriptor heap, as the card sees it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuHandle(pub u64);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HeapProperties {
    pub kind: u32,
    pub cpu_page_property: u32,
    pub memory_pool_preference: u32,
    pub creation_node_mask: u32,
    pub visible_node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ResourceDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
}

impl ResourceDesc {
    /// A buffer of `bytes` bytes.
    pub fn buffer(bytes: u64, flags: u32) -> Self {
        ResourceDesc {
            dimension: DIMENSION_BUFFER,
            width: bytes,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            sample_count: 1,
            layout: LAYOUT_ROW_MAJOR,
            flags,
            ..Default::default()
        }
    }

    /// A 2D texture (array) of `layers` slices and `mips` levels.
    pub fn texture(width: u32, height: u32, layers: u16, mips: u16, format: u32, flags: u32) -> Self {
        ResourceDesc {
            dimension: DIMENSION_TEXTURE2D,
            width: width as u64,
            height,
            depth_or_array_size: layers,
            mip_levels: mips,
            format,
            sample_count: 1,
            layout: LAYOUT_UNKNOWN,
            flags,
            ..Default::default()
        }
    }
}

/// `D3D12_CLEAR_VALUE`: a color, or depth in `color[0]` (stencil 0).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClearValue {
    pub format: u32,
    pub color: [f32; 4],
}

/// `D3D12_RESOURCE_BARRIER` with its transition member (a UAV barrier uses `resource` only).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Barrier {
    pub kind: u32,
    pub flags: u32,
    pub resource: *mut c_void,
    pub subresource: u32,
    pub before: u32,
    pub after: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VertexBufferView {
    pub location: u64,
    pub size: u32,
    pub stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IndexBufferView {
    pub location: u64,
    pub size: u32,
    pub format: u32,
}

/// `D3D12_SHADER_RESOURCE_VIEW_DESC`; `union` holds the dimension's fields
/// as 32-bit words (a buffer: first element in 0-1, count in 2, stride in 3).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SrvDesc {
    pub format: u32,
    pub dimension: u32,
    pub mapping: u32,
    pub union: [u32; 7],
}

impl SrvDesc {
    /// A typed buffer view of `count` elements from `first`.
    pub fn buffer(format: u32, first: u64, count: u32) -> Self {
        let mut u = [0; 7];
        // The union starts 8-byte aligned: word 0 is padding.
        [u[1], u[2], u[3]] = [first as u32, (first >> 32) as u32, count];
        SrvDesc { format, dimension: SRV_BUFFER, mapping: DEFAULT_MAPPING, union: u }
    }

    /// Every level of a 2D texture array of `layers` slices.
    pub fn array(format: u32, layers: u32) -> Self {
        // Word 0 is padding; then the most detailed mip, the level count (all), first slice, slices.
        let u = [0, 0, u32::MAX, 0, layers, 0, 0];
        SrvDesc { format, dimension: SRV_TEXTURE2DARRAY, mapping: DEFAULT_MAPPING, union: u }
    }

    /// Every level of a 2D texture.
    pub fn texture(format: u32) -> Self {
        let u = [0, 0, u32::MAX, 0, 0, 0, 0];
        SrvDesc { format, dimension: SRV_TEXTURE2D, mapping: DEFAULT_MAPPING, union: u }
    }
}

/// `D3D12_DEPTH_STENCIL_VIEW_DESC`: one slice of a texture array (or a plain texture).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DsvDesc {
    pub format: u32,
    pub dimension: u32,
    pub flags: u32,
    pub union: [u32; 3],
}

/// `D3D12_UNORDERED_ACCESS_VIEW_DESC`, a buffer's: first element, count, stride, counter offset, flags.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UavDesc {
    pub format: u32,
    pub dimension: u32,
    pub first: u64,
    pub count: u32,
    pub stride: u32,
    pub counter_offset: u64,
    pub flags: u32,
}

/// `D3D12_PLACED_SUBRESOURCE_FOOTPRINT`: where a texture level sits in a buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Footprint {
    pub offset: u64,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub row_pitch: u32,
}

/// `D3D12_TEXTURE_COPY_LOCATION`: a texture level (`kind` 0, `subresource`)
/// or a footprint in a buffer (`kind` 1).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CopyLocation {
    pub resource: *mut c_void,
    pub kind: u32,
    pub footprint: Footprint,
}

impl CopyLocation {
    pub fn level(resource: &Resource, subresource: u32) -> Self {
        // For kind 0 the union's first 4 bytes are the subresource index (little-endian: `offset`'s low half).
        let footprint = Footprint { offset: subresource as u64, ..Default::default() };
        CopyLocation { resource: resource.0.as_raw(), kind: 0, footprint }
    }

    pub fn placed(resource: &Resource, footprint: Footprint) -> Self {
        CopyLocation { resource: resource.0.as_raw(), kind: 1, footprint }
    }
}

/// A buffer or texture on the card (`ID3D12Resource`).
#[derive(Clone)]
pub struct Resource(pub Com);

impl Resource {
    /// Where the buffer starts, as the card addresses it.
    pub fn address(&self) -> u64 {
        unsafe { com_call!(self.0, 11, fn() -> u64) }
    }

    /// Maps subresource 0 for the CPU; `read` says whether the CPU reads it.
    pub fn map(&self, read: bool) -> Result<*mut u8, String> {
        let mut data = std::ptr::null_mut();
        let none = [0usize, 0];
        let range = if read { std::ptr::null() } else { none.as_ptr() };
        super::com::check(
            unsafe { com_call!(self.0, 8, fn(u32, *const usize, *mut *mut c_void) -> i32, 0, range, &mut data) },
            "ID3D12Resource::Map",
        )?;
        Ok(data.cast())
    }

    /// Unmaps subresource 0; the CPU wrote nothing the card must see.
    pub fn unmap(&self) {
        let none = [0usize, 0];
        unsafe { com_call!(self.0, 9, fn(u32, *const usize) -> (), 0, none.as_ptr()) }
    }

    pub fn raw(&self) -> *mut c_void {
        self.0.as_raw()
    }
}

/// A descriptor heap (`ID3D12DescriptorHeap`) and where it starts.
pub struct DescriptorHeap {
    pub com: Com,
    pub cpu: CpuHandle,
    /// Zero for a heap shaders can't see.
    pub gpu: GpuHandle,
    /// Bytes from one descriptor to the next.
    pub step: u32,
    pub count: u32,
}

impl DescriptorHeap {
    pub fn cpu_at(&self, i: u32) -> CpuHandle {
        assert!(i < self.count, "descriptor {i} is past the heap's {}", self.count);
        CpuHandle(self.cpu.0 + (i * self.step) as usize)
    }

    pub fn gpu_at(&self, i: u32) -> GpuHandle {
        assert!(i < self.count, "descriptor {i} is past the heap's {}", self.count);
        GpuHandle(self.gpu.0 + (i * self.step) as u64)
    }
}

pub struct RootSignature(pub Com);
pub struct PipelineState(pub Com);
pub struct QueryHeap(pub Com);
/// How `ExecuteIndirect` reads its argument buffer (`ID3D12CommandSignature`).
pub struct CommandSignature(pub Com);

/// `D3D12_INDIRECT_ARGUMENT_DESC`: the type, then its parameters (unused for draws).
#[repr(C)]
pub struct IndirectArgument {
    pub kind: u32,
    pub params: [u32; 3],
}

/// `D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED`: five whole numbers, as `DrawIndexedInstanced` takes them.
pub const INDIRECT_DRAW_INDEXED: u32 = 1;

/// `D3D12_COMMAND_SIGNATURE_DESC`.
#[repr(C)]
pub struct CommandSignatureDesc {
    pub stride: u32,
    pub count: u32,
    pub arguments: *const IndirectArgument,
    pub node_mask: u32,
}
