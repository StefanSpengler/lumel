//! Pipeline states (every fixed setting of a draw or dispatch, made once)
//! and root signatures (what a shader's registers are bound to): their
//! descriptions as `d3d12.h` lays them out, and the calls that make them.

use super::*;
use crate::sys::com::{create, Com, HResult};
use crate::sys::d3d11::InputElementDesc;
use std::ffi::c_void;

#[link(name = "d3d12")]
extern "system" {
    fn D3D12SerializeRootSignature(
        desc: *const RootSignatureDesc,
        version: u32,
        blob: *mut *mut c_void,
        errors: *mut *mut c_void,
    ) -> HResult;
}

pub const ROOT_TABLE: u32 = 0;
pub const ROOT_CBV: u32 = 2;
/// `D3D12_ROOT_PARAMETER_TYPE_SRV`: a buffer (or a ray tracing structure) bound by its address.
pub const ROOT_SRV: u32 = 3;
pub const RANGE_SRV: u32 = 0;
pub const RANGE_UAV: u32 = 1;
pub const VISIBLE_ALL: u32 = 0;
/// The root signature is used with input layouts (vertex buffers).
pub const ROOT_ALLOW_INPUT_LAYOUT: u32 = 1;
pub const TOPOLOGY_TYPE_TRIANGLE: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DescriptorRange {
    pub kind: u32,
    pub count: u32,
    pub base_register: u32,
    pub space: u32,
    pub offset: u32,
}

/// `D3D12_ROOT_PARAMETER`: a table (`a` = range count, `b` = the ranges)
/// or a root view (`a` = register | space << 32, `b` null).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RootParameter {
    pub kind: u32,
    pub a: u64,
    pub b: *const DescriptorRange,
    pub visibility: u32,
}

impl RootParameter {
    pub fn table(ranges: &[DescriptorRange]) -> Self {
        RootParameter { kind: ROOT_TABLE, a: ranges.len() as u64, b: ranges.as_ptr(), visibility: VISIBLE_ALL }
    }

    pub fn constants(register: u32) -> Self {
        RootParameter { kind: ROOT_CBV, a: register as u64, b: std::ptr::null(), visibility: VISIBLE_ALL }
    }

    /// A shader resource (`t` register) bound by its address.
    pub fn resource(register: u32) -> Self {
        RootParameter { kind: ROOT_SRV, a: register as u64, b: std::ptr::null(), visibility: VISIBLE_ALL }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StaticSampler {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub border_color: u32,
    pub min_lod: f32,
    pub max_lod: f32,
    pub register: u32,
    pub space: u32,
    pub visibility: u32,
}

#[repr(C)]
pub struct RootSignatureDesc {
    pub parameter_count: u32,
    pub parameters: *const RootParameter,
    pub sampler_count: u32,
    pub samplers: *const StaticSampler,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytecode {
    pub code: *const u8,
    pub length: usize,
}

impl Bytecode {
    pub const NONE: Bytecode = Bytecode { code: std::ptr::null(), length: 0 };

    pub fn of(code: &[u8]) -> Self {
        Bytecode { code: code.as_ptr(), length: code.len() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TargetBlend {
    pub blend_enable: i32,
    pub logic_op_enable: i32,
    pub src: u32,
    pub dest: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dest_alpha: u32,
    pub op_alpha: u32,
    pub logic_op: u32,
    pub write_mask: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rasterizer {
    pub fill: u32,
    pub cull: u32,
    pub front_counter_clockwise: i32,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip: i32,
    pub multisample: i32,
    pub antialiased_line: i32,
    pub forced_sample_count: u32,
    pub conservative: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DepthStencil {
    pub depth_enable: i32,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: i32,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    /// Front then back face: fail, depth fail, pass, function.
    pub faces: [u32; 8],
}

/// `D3D12_GRAPHICS_PIPELINE_STATE_DESC` (656 bytes on 64-bit Windows).
#[repr(C)]
pub struct GraphicsDesc {
    pub root: *mut c_void,
    pub vs: Bytecode,
    pub ps: Bytecode,
    pub ds: Bytecode,
    pub hs: Bytecode,
    pub gs: Bytecode,
    pub stream_output: [u64; 4],
    pub alpha_to_coverage: i32,
    pub independent_blend: i32,
    pub blend: [TargetBlend; 8],
    pub sample_mask: u32,
    pub rasterizer: Rasterizer,
    pub depth: DepthStencil,
    pub input: *const InputElementDesc,
    pub input_count: u32,
    pub input_pad: u32,
    pub strip_cut: u32,
    pub topology: u32,
    pub target_count: u32,
    pub target_formats: [u32; 8],
    pub depth_format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub node_mask: u32,
    pub cached: [u64; 2],
    pub flags: u32,
}

/// `D3D12_COMPUTE_PIPELINE_STATE_DESC`.
#[repr(C)]
struct ComputeDesc {
    root: *mut c_void,
    cs: Bytecode,
    node_mask: u32,
    cached: [u64; 2],
    flags: u32,
}

/// The bytes of an `ID3DBlob` (slots 3 and 4), as text for an error.
fn blob_bytes(blob: &Com) -> &[u8] {
    unsafe {
        let ptr = com_call!(blob, 3, fn() -> *const u8);
        let len = com_call!(blob, 4, fn() -> usize);
        std::slice::from_raw_parts(ptr, len)
    }
}

impl Device {
    /// Serializes and makes a root signature (version 1.0).
    pub fn root_signature(&self, desc: &RootSignatureDesc) -> Result<RootSignature, String> {
        let (mut blob, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
        let hr = unsafe { D3D12SerializeRootSignature(desc, 1, &mut blob, &mut errors) };
        let (blob, errors) = unsafe { (Com::from_raw(blob), Com::from_raw(errors)) };
        let Some(blob) = blob.filter(|_| hr >= 0) else {
            let text = errors.map(|e| String::from_utf8_lossy(blob_bytes(&e)).into_owned()).unwrap_or_default();
            return Err(format!("D3D12SerializeRootSignature failed (0x{:08X}): {text}", hr as u32));
        };
        let bytes = blob_bytes(&blob);
        create("CreateRootSignature", |out| unsafe {
            com_call!(
                self.com,
                16,
                fn(u32, *const u8, usize, *const Guid, *mut *mut c_void) -> HResult,
                0,
                bytes.as_ptr(),
                bytes.len(),
                &IID_ROOT_SIGNATURE,
                out
            )
        })
        .map(RootSignature)
    }

    pub fn graphics_pipeline(&self, desc: &GraphicsDesc) -> Result<PipelineState, String> {
        create("CreateGraphicsPipelineState", |out| unsafe {
            com_call!(
                self.com,
                10,
                fn(*const GraphicsDesc, *const Guid, *mut *mut c_void) -> HResult,
                desc,
                &IID_PIPELINE_STATE,
                out
            )
        })
        .map(PipelineState)
    }

    pub fn compute_pipeline(&self, root: &RootSignature, cs: &[u8]) -> Result<PipelineState, String> {
        let desc = ComputeDesc { root: root.0.as_raw(), cs: Bytecode::of(cs), node_mask: 0, cached: [0; 2], flags: 0 };
        create("CreateComputePipelineState", |out| unsafe {
            com_call!(
                self.com,
                11,
                fn(*const ComputeDesc, *const Guid, *mut *mut c_void) -> HResult,
                &desc,
                &IID_PIPELINE_STATE,
                out
            )
        })
        .map(PipelineState)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptions_have_the_sdk_sizes() {
        // Sizes on 64-bit Windows, from d3d12.h's layouts.
        assert_eq!(std::mem::size_of::<GraphicsDesc>(), 656);
        assert_eq!(std::mem::size_of::<RootParameter>(), 32);
        assert_eq!(std::mem::size_of::<StaticSampler>(), 52);
        assert_eq!(std::mem::size_of::<TargetBlend>(), 40);
        assert_eq!(std::mem::size_of::<Rasterizer>(), 44);
        assert_eq!(std::mem::size_of::<DepthStencil>(), 52);
        assert_eq!(std::mem::size_of::<ResourceDesc>(), 56);
        assert_eq!(std::mem::size_of::<Barrier>(), 32);
        assert_eq!(std::mem::size_of::<SrvDesc>(), 40);
        assert_eq!(std::mem::size_of::<UavDesc>(), 40);
        assert_eq!(std::mem::size_of::<DsvDesc>(), 24);
        assert_eq!(std::mem::size_of::<CopyLocation>(), 48);
        assert_eq!(std::mem::size_of::<IndirectArgument>(), 16);
        assert_eq!(std::mem::size_of::<CommandSignatureDesc>(), 24);
        assert_eq!(std::mem::offset_of!(GraphicsDesc, blend), 128);
        assert_eq!(std::mem::offset_of!(GraphicsDesc, input), 552);
        assert_eq!(std::mem::offset_of!(GraphicsDesc, cached), 632);
    }
}
