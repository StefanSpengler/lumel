//! DXR acceleration structures: the build inputs and descriptions as
//! `d3d12.h` lays them out, `ID3D12Device5::GetRaytracingAccelerationStructurePrebuildInfo`
//! (63) and `ID3D12GraphicsCommandList4`'s build (72), post-build info (73)
//! and copy (74). Building needs no shaders.

use super::*;
use crate::sys::com::Com;

pub const TOP_LEVEL: u32 = 0;
pub const BOTTOM_LEVEL: u32 = 1;
pub const ALLOW_UPDATE: u32 = 0x1;
pub const ALLOW_COMPACTION: u32 = 0x2;
pub const PREFER_FAST_TRACE: u32 = 0x4;
pub const PREFER_FAST_BUILD: u32 = 0x8;
pub const PERFORM_UPDATE: u32 = 0x20;
pub const GEOMETRY_OPAQUE: u32 = 0x1;
/// Acceleration structures and their scratch memory start on 256-byte boundaries.
pub const ALIGNMENT: u64 = 256;
/// `D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT`.
const COPY_COMPACT: u32 = 1;

/// `D3D12_RAYTRACING_GEOMETRY_DESC` for triangles: float3 positions, 32-bit indices.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrianglesDesc {
    pub kind: u32,
    pub flags: u32,
    pub transform: u64,
    pub index_format: u32,
    pub vertex_format: u32,
    pub index_count: u32,
    pub vertex_count: u32,
    pub indices: u64,
    pub vertices: u64,
    pub vertex_stride: u64,
}

/// `D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS` with an array
/// layout: `descs` points at geometry descs (bottom) or is the address of
/// the instance descs (top).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Inputs {
    pub kind: u32,
    pub flags: u32,
    pub count: u32,
    pub layout: u32,
    pub descs: u64,
}

/// `D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Prebuild {
    pub result_bytes: u64,
    pub scratch_bytes: u64,
    pub update_scratch_bytes: u64,
}

/// `D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BuildDesc {
    pub dest: u64,
    pub inputs: Inputs,
    /// The structure being updated (`PERFORM_UPDATE`), else 0.
    pub source: u64,
    pub scratch: u64,
}

/// `D3D12_RAYTRACING_INSTANCE_DESC`: a 3x4 row-major placement, the ID
/// shaders read (24 bits) and mask (8), the hit group offset and flags,
/// and the bottom-level structure's address.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InstanceDesc {
    pub transform: [[f32; 4]; 3],
    pub id_and_mask: u32,
    pub hit_and_flags: u32,
    pub blas: u64,
}

impl InstanceDesc {
    /// An instance a ray sees when its mask shares a bit with `mask` (0: no ray sees it).
    pub fn new(transform: [[f32; 4]; 3], id: u32, mask: u8, blas: u64) -> Self {
        InstanceDesc { transform, id_and_mask: (id & 0x00ff_ffff) | (mask as u32) << 24, hit_and_flags: 0, blas }
    }
}

/// What `ID3D12Device5` needs for `inputs`. `device5` is the device's `IID_DEVICE5` interface.
pub fn prebuild(device5: &Com, inputs: &Inputs) -> Prebuild {
    let mut info = Prebuild::default();
    unsafe { com_call!(device5, 63, fn(*const Inputs, *mut Prebuild) -> (), inputs, &mut info) };
    info
}

/// The command list's ray tracing calls (`ID3D12GraphicsCommandList4`).
pub struct List4(pub Com);

impl List4 {
    pub fn of(list: &CommandList) -> Result<List4, String> {
        list.0.query(&IID_LIST4).map(List4)
    }

    /// Builds `desc`; with `compacted_size_at`, also writes the compacted size (8 bytes) there.
    pub fn build(&self, desc: &BuildDesc, compacted_size_at: Option<u64>) {
        let info = compacted_size_at.map(|at| [at, 0u64]);
        let (n, p) = match &info {
            Some(i) => (1u32, i.as_ptr()),
            None => (0, std::ptr::null()),
        };
        unsafe { com_call!(self.0, 72, fn(*const BuildDesc, u32, *const [u64; 2]) -> (), desc, n, p.cast()) }
    }

    /// Copies a built structure into a smaller one of its compacted size.
    pub fn compact(&self, dest: u64, source: u64) {
        unsafe { com_call!(self.0, 74, fn(u64, u64, u32) -> (), dest, source, COPY_COMPACT) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptions_have_the_sdk_sizes() {
        assert_eq!(std::mem::size_of::<TrianglesDesc>(), 56);
        assert_eq!(std::mem::size_of::<Inputs>(), 24);
        assert_eq!(std::mem::size_of::<BuildDesc>(), 48);
        assert_eq!(std::mem::size_of::<InstanceDesc>(), 64);
    }
}
