//! Acceleration structures (`VK_KHR_acceleration_structure`): creation,
//! build inputs (triangles, instances), sizes, compaction copies, and the
//! instance record, which has the same 64-byte layout as Direct3D 12's.

use super::Handle;
use std::ffi::c_void;

pub const ST_ACCELERATION_STRUCTURE_BUILD_GEOMETRY_INFO: u32 = 1_000_150_000;
pub const ST_ACCELERATION_STRUCTURE_DEVICE_ADDRESS_INFO: u32 = 1_000_150_002;
pub const ST_ACCELERATION_STRUCTURE_GEOMETRY_INSTANCES_DATA: u32 = 1_000_150_004;
pub const ST_ACCELERATION_STRUCTURE_GEOMETRY_TRIANGLES_DATA: u32 = 1_000_150_005;
pub const ST_ACCELERATION_STRUCTURE_GEOMETRY: u32 = 1_000_150_006;
pub const ST_COPY_ACCELERATION_STRUCTURE_INFO: u32 = 1_000_150_010;
pub const ST_ACCELERATION_STRUCTURE_CREATE_INFO: u32 = 1_000_150_017;
pub const ST_ACCELERATION_STRUCTURE_BUILD_SIZES_INFO: u32 = 1_000_150_020;

// VkAccelerationStructureTypeKHR.
pub const AS_TOP_LEVEL: u32 = 0;
pub const AS_BOTTOM_LEVEL: u32 = 1;
// VkGeometryTypeKHR.
pub const GEOMETRY_TRIANGLES: u32 = 0;
pub const GEOMETRY_INSTANCES: u32 = 2;
/// `VK_GEOMETRY_OPAQUE_BIT_KHR`.
pub const GEOMETRY_OPAQUE: u32 = 0x1;
// VkBuildAccelerationStructureFlagsKHR.
pub const BUILD_ALLOW_UPDATE: u32 = 0x1;
pub const BUILD_ALLOW_COMPACTION: u32 = 0x2;
pub const BUILD_PREFER_FAST_TRACE: u32 = 0x4;
pub const BUILD_PREFER_FAST_BUILD: u32 = 0x8;
// VkBuildAccelerationStructureModeKHR.
pub const MODE_BUILD: u32 = 0;
pub const MODE_UPDATE: u32 = 1;
/// `VK_ACCELERATION_STRUCTURE_BUILD_TYPE_DEVICE_KHR`.
pub const BUILD_ON_DEVICE: u32 = 1;
/// `VK_COPY_ACCELERATION_STRUCTURE_MODE_COMPACT_KHR`.
pub const COPY_COMPACT: u32 = 1;
/// `VK_INDEX_TYPE_UINT32`, again for geometry.
pub const AS_INDEX_UINT32: u32 = 1;
/// Acceleration structure memory must start on 256 bytes.
pub const AS_ALIGNMENT: u64 = 256;

#[repr(C)]
pub struct AccelerationStructureCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub create_flags: u32,
    pub buffer: Handle,
    pub offset: u64,
    pub size: u64,
    pub kind: u32,
    pub device_address: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeometryTrianglesData {
    pub s_type: u32,
    pub next: *const c_void,
    pub vertex_format: u32,
    pub vertex_data: u64,
    pub vertex_stride: u64,
    pub max_vertex: u32,
    pub index_type: u32,
    pub index_data: u64,
    pub transform_data: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeometryInstancesData {
    pub s_type: u32,
    pub next: *const c_void,
    pub array_of_pointers: u32,
    pub data: u64,
}

/// `VkAccelerationStructureGeometryDataKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union GeometryData {
    pub triangles: GeometryTrianglesData,
    pub instances: GeometryInstancesData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AccelerationStructureGeometry {
    pub s_type: u32,
    pub next: *const c_void,
    pub geometry_type: u32,
    pub geometry: GeometryData,
    pub flags: u32,
}

impl AccelerationStructureGeometry {
    /// Opaque triangles: float3 positions (`stride` bytes apart, `vertices` of them), u32 indices.
    pub fn triangles(positions: u64, stride: u64, vertices: u32, indices: u64) -> Self {
        AccelerationStructureGeometry {
            s_type: ST_ACCELERATION_STRUCTURE_GEOMETRY,
            next: std::ptr::null(),
            geometry_type: GEOMETRY_TRIANGLES,
            geometry: GeometryData {
                triangles: GeometryTrianglesData {
                    s_type: ST_ACCELERATION_STRUCTURE_GEOMETRY_TRIANGLES_DATA,
                    next: std::ptr::null(),
                    vertex_format: super::FORMAT_R32G32B32_SFLOAT,
                    vertex_data: positions,
                    vertex_stride: stride,
                    max_vertex: vertices.saturating_sub(1),
                    index_type: AS_INDEX_UINT32,
                    index_data: indices,
                    transform_data: 0,
                },
            },
            flags: GEOMETRY_OPAQUE,
        }
    }

    /// The instance records at device address `data`.
    pub fn instances(data: u64) -> Self {
        AccelerationStructureGeometry {
            s_type: ST_ACCELERATION_STRUCTURE_GEOMETRY,
            next: std::ptr::null(),
            geometry_type: GEOMETRY_INSTANCES,
            geometry: GeometryData {
                instances: GeometryInstancesData {
                    s_type: ST_ACCELERATION_STRUCTURE_GEOMETRY_INSTANCES_DATA,
                    next: std::ptr::null(),
                    array_of_pointers: 0,
                    data,
                },
            },
            flags: GEOMETRY_OPAQUE,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AccelerationStructureBuildGeometryInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub kind: u32,
    pub flags: u32,
    pub mode: u32,
    pub src: Handle,
    pub dst: Handle,
    pub geometry_count: u32,
    pub geometries: *const AccelerationStructureGeometry,
    pub geometry_pointers: *const *const AccelerationStructureGeometry,
    pub scratch: u64,
}

impl AccelerationStructureBuildGeometryInfo {
    pub fn new(kind: u32, flags: u32, geometry: &AccelerationStructureGeometry) -> Self {
        AccelerationStructureBuildGeometryInfo {
            s_type: ST_ACCELERATION_STRUCTURE_BUILD_GEOMETRY_INFO,
            next: std::ptr::null(),
            kind,
            flags,
            mode: MODE_BUILD,
            src: 0,
            dst: 0,
            geometry_count: 1,
            geometries: geometry,
            geometry_pointers: std::ptr::null(),
            scratch: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AccelerationStructureBuildRangeInfo {
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct AccelerationStructureBuildSizesInfo {
    pub s_type: u32,
    pub next: usize,
    pub structure_size: u64,
    pub update_scratch_size: u64,
    pub build_scratch_size: u64,
}

#[repr(C)]
pub struct AccelerationStructureDeviceAddressInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub structure: Handle,
}

#[repr(C)]
pub struct CopyAccelerationStructureInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub src: Handle,
    pub dst: Handle,
    pub mode: u32,
}

/// `VkAccelerationStructureInstanceKHR`: a 3x4 row-major transform, the
/// custom index (24 bits) and mask (8), the hit group offset (24) and flags
/// (8), and the bottom level's device address.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct AccelerationStructureInstance {
    pub transform: [[f32; 4]; 3],
    pub index_and_mask: u32,
    pub offset_and_flags: u32,
    pub structure: u64,
}

impl AccelerationStructureInstance {
    /// An instance a ray sees when its mask shares a bit with `mask` (no flags, as on Direct3D 12).
    pub fn new(transform: [[f32; 4]; 3], index: u32, mask: u8, structure: u64) -> Self {
        AccelerationStructureInstance {
            transform,
            index_and_mask: (index & 0xff_ffff) | (mask as u32) << 24,
            offset_and_flags: 0,
            structure,
        }
    }
}
