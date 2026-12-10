//! Making a Direct3D 12 device (on the graphics card, or on WARP), reading
//! what it supports ([`Features`]), and the `ID3D12Device` calls that make
//! things (slots from `d3d12.h`; the header lists struct-returning methods
//! twice, once per calling convention, and only one of each counts).

use super::Message;
use super::*;
use crate::sys::com::{beside, check, create, Com, HResult};
use std::ffi::{c_void, CStr};
use std::ptr::null;

#[link(name = "d3d12")]
extern "system" {
    fn D3D12CreateDevice(adapter: *mut c_void, level: u32, iid: *const Guid, device: *mut *mut c_void) -> HResult;
    fn D3D12GetDebugInterface(iid: *const Guid, debug: *mut *mut c_void) -> HResult;
}

#[link(name = "dxgi")]
extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const Guid, factory: *mut *mut c_void) -> HResult;
}

const FEATURE_LEVEL_11_0: u32 = 0xb000;
const FEATURE_OPTIONS: u32 = 0;
const FEATURE_SHADER_MODEL: u32 = 7;
const FEATURE_OPTIONS5: u32 = 27;

/// What the device can do, as the driver reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Features {
    /// `D3D12_RESOURCE_BINDING_TIER`: 1 to 3 (3: every descriptor in a table may go unused or null).
    pub binding_tier: u32,
    /// The highest shader model, as 0x51 for 5.1 or 0x66 for 6.6.
    pub shader_model: u32,
    /// `D3D12_RAYTRACING_TIER`: 0 none, 10 for DXR 1.0, 11 for DXR 1.1 (inline ray queries).
    pub raytracing_tier: u32,
}

impl Features {
    /// "6.6" for 0x66.
    pub fn shader_model_name(&self) -> String {
        format!("{}.{}", self.shader_model >> 4, self.shader_model & 0xf)
    }

    /// "1.1" for tier 11, "none" for 0.
    pub fn raytracing_name(&self) -> String {
        match self.raytracing_tier {
            0 => "none".into(),
            t => format!("{}.{}", t / 10, t % 10),
        }
    }
}

/// A Direct3D 12 device and, with the debug layer, its message queue.
#[derive(Clone)]
pub struct Device {
    pub com: Com,
    info: Option<Com>,
    /// The DXGI factory the adapter came from (swap chains are made with it).
    pub factory: Com,
    /// The adapter's name ("Microsoft Basic Render Driver" for WARP).
    pub adapter: String,
}

/// Makes a device on the default graphics card, or on WARP with `warp`.
/// `debug` turns on the debug layer (Windows' Graphics Tools); it fails where that is missing.
///
/// The layer is turned on once per process, before the first device: turning it on
/// while a device exists removes that device, so a process that made a device
/// without the layer gets no layer later either (an error, and the caller goes on without).
pub fn create_device(warp: bool, debug: bool) -> Result<Device, String> {
    // The lib's tests: on the card, only with the Vulkan tests kept away, or the driver can hang
    // (`gpuvk::tests::apart`). WARP is exempt: making its device loads none of NVIDIA's
    // driver files whose locks hang (nvwgf2umx, nvcuda64, nvoglv64; seen 2026-12-10).
    #[cfg(test)]
    assert!(
        warp || crate::gpuvk::tests::alone(),
        "a Direct3D 12 device on the card in a test without gpuvk::tests::apart(true): beside a Vulkan test it can hang"
    );
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0: no device yet; 1: the layer is on; 2: a device was made without it.
    static LAYER: AtomicU8 = AtomicU8::new(0);
    match (debug, LAYER.load(Ordering::SeqCst)) {
        (true, 0) => {
            let layer = create("D3D12GetDebugInterface", |out| unsafe { D3D12GetDebugInterface(&IID_DEBUG, out) })?;
            unsafe { com_call!(layer, 3, fn() -> ()) };
            // LUMEL_GPU_VALIDATION: the card also checks each resource's state as a shader
            // reads it (ID3D12Debug1::SetEnableGPUBasedValidation, slot 4); slow, for hunting barriers.
            if std::env::var_os("LUMEL_GPU_VALIDATION").is_some() {
                const IID_DEBUG1: Guid =
                    guid(0xaffaa4ca, 0x63fe, 0x4d8e, [0xb8, 0xad, 0x15, 0x90, 0x00, 0xaf, 0x43, 0x04]);
                let debug1 = layer.query(&IID_DEBUG1)?;
                unsafe { com_call!(debug1, 4, fn(i32) -> (), 1) };
            }
            LAYER.store(1, Ordering::SeqCst);
        }
        (true, 2) => return Err("the debug layer can only be turned on before the process's first device".into()),
        (false, 0) => LAYER.store(2, Ordering::SeqCst),
        _ => {}
    }
    let factory = create("CreateDXGIFactory2", |out| unsafe { CreateDXGIFactory2(debug as u32, &IID_FACTORY4, out) })?;
    let adapter = match warp {
        // IDXGIFactory4::EnumWarpAdapter (27); the IID asked for is IDXGIAdapter's.
        true => Some(create("EnumWarpAdapter", |out| unsafe {
            com_call!(factory, 27, fn(*const Guid, *mut *mut c_void) -> HResult, &IID_ADAPTER, out)
        })?),
        // IDXGIFactory1::EnumAdapters1 (12): adapter 0 is the one the desktop runs on.
        false => Some(create("EnumAdapters1", |out| unsafe {
            com_call!(factory, 12, fn(u32, *mut *mut c_void) -> HResult, 0, out)
        })?),
    };
    let raw = adapter.as_ref().map_or(std::ptr::null_mut(), Com::as_raw);
    let com = create(
        if warp { "making a Direct3D 12 device (WARP)" } else { "making a Direct3D 12 device" },
        |out| unsafe { D3D12CreateDevice(raw, FEATURE_LEVEL_11_0, &IID_DEVICE, out) },
    )?;
    let name = adapter.as_ref().map(adapter_name).unwrap_or_else(|| "unknown".into());
    let info = if debug { com.query(&IID_INFO_QUEUE).ok() } else { None };
    Ok(Device { com, info, factory, adapter: name })
}

const IID_ADAPTER: Guid = guid(0x2411e7e1, 0x12ac, 0x4ccf, [0xbd, 0x14, 0x97, 0x98, 0xe8, 0x53, 0x4d, 0xc0]);

/// IDXGIAdapter::GetDesc (8): the description's first 128 UTF-16 units are the name.
fn adapter_name(adapter: &Com) -> String {
    let mut desc = [0u16; 152];
    let hr = unsafe { com_call!(adapter, 8, fn(*mut u16) -> HResult, desc.as_mut_ptr()) };
    if hr < 0 {
        return "unknown".into();
    }
    let end = desc[..128].iter().position(|&c| c == 0).unwrap_or(128);
    String::from_utf16_lossy(&desc[..end])
}

impl Device {
    /// `CheckFeatureSupport` (13) for one `D3D12_FEATURE`, into `T`.
    fn feature<T>(&self, which: u32, data: &mut T) -> bool {
        let size = std::mem::size_of::<T>() as u32;
        unsafe { com_call!(self.com, 13, fn(u32, *mut T, u32) -> HResult, which, data, size) >= 0 }
    }

    /// The binding tier, highest shader model and ray tracing tier.
    pub fn features(&self) -> Features {
        let mut options = [0u32; 15];
        let binding_tier = if self.feature(FEATURE_OPTIONS, &mut options) { options[4] } else { 0 };
        // Older runtimes reject shader models they don't know: ask from the newest down;
        // the driver answers with the highest it supports up to the one asked.
        let shader_model = (0x60..=0x69u32)
            .rev()
            .find_map(|m| {
                let mut asked = m;
                self.feature(FEATURE_SHADER_MODEL, &mut asked).then_some(asked)
            })
            .unwrap_or(0x51);
        let mut options5 = [0u32; 3];
        let raytracing_tier = if self.feature(FEATURE_OPTIONS5, &mut options5) { options5[2] } else { 0 };
        Features { binding_tier, shader_model, raytracing_tier }
    }

    /// A committed resource in a heap of `heap` type (`HEAP_*`), starting in
    /// `state`; never made while a queue is (`com::alone`).
    pub fn resource(
        &self,
        heap: u32,
        desc: &ResourceDesc,
        state: u32,
        clear: Option<&ClearValue>,
    ) -> Result<Resource, String> {
        let props = HeapProperties { kind: heap, ..Default::default() };
        let clear = clear.map_or(null(), |c| c as *const ClearValue);
        beside(|| {
            create("CreateCommittedResource", |out| unsafe {
                com_call!(
                    self.com,
                    27,
                    fn(
                        *const HeapProperties,
                        u32,
                        *const ResourceDesc,
                        u32,
                        *const ClearValue,
                        *const Guid,
                        *mut *mut c_void,
                    ) -> HResult,
                    &props,
                    0,
                    desc,
                    state,
                    clear,
                    &IID_RESOURCE,
                    out
                )
            })
        })
        .map(Resource)
    }

    /// A descriptor heap of `count` descriptors of `kind` (`HEAP_CBV_SRV_UAV`, ...).
    pub fn descriptor_heap(&self, kind: u32, count: u32, shader_visible: bool) -> Result<DescriptorHeap, String> {
        let desc = [kind, count, if shader_visible { HEAP_SHADER_VISIBLE } else { 0 }, 0];
        let com = create("CreateDescriptorHeap", |out| unsafe {
            com_call!(
                self.com,
                14,
                fn(*const u32, *const Guid, *mut *mut c_void) -> HResult,
                desc.as_ptr(),
                &IID_DESCRIPTOR_HEAP,
                out
            )
        })?;
        let step = unsafe { com_call!(self.com, 15, fn(u32) -> u32, kind) };
        let mut cpu = CpuHandle(0);
        let mut gpu = GpuHandle(0);
        unsafe {
            com_call!(com, 9, fn(*mut CpuHandle) -> *mut CpuHandle, &mut cpu);
            if shader_visible {
                com_call!(com, 10, fn(*mut GpuHandle) -> *mut GpuHandle, &mut gpu);
            }
        }
        Ok(DescriptorHeap { com, cpu, gpu, step, count })
    }

    pub fn shader_view(&self, resource: Option<&Resource>, desc: &SrvDesc, at: CpuHandle) {
        let r = resource.map_or(std::ptr::null_mut(), Resource::raw);
        unsafe { com_call!(self.com, 18, fn(*mut c_void, *const SrvDesc, CpuHandle) -> (), r, desc, at) }
    }

    /// A storage view; `None` makes a null one (reads 0, writes go nowhere).
    pub fn unordered_view(&self, resource: Option<&Resource>, desc: &UavDesc, at: CpuHandle) {
        let null_counter: *mut c_void = std::ptr::null_mut();
        let r = resource.map_or(std::ptr::null_mut(), Resource::raw);
        unsafe {
            com_call!(
                self.com,
                19,
                fn(*mut c_void, *mut c_void, *const UavDesc, CpuHandle) -> (),
                r,
                null_counter,
                desc,
                at
            )
        }
    }

    /// A render target view of a whole texture in its own format.
    pub fn render_view(&self, resource: &Resource, at: CpuHandle) {
        unsafe { com_call!(self.com, 20, fn(*mut c_void, *const c_void, CpuHandle) -> (), resource.raw(), null(), at) }
    }

    pub fn depth_view(&self, resource: &Resource, desc: &DsvDesc, at: CpuHandle) {
        unsafe { com_call!(self.com, 21, fn(*mut c_void, *const DsvDesc, CpuHandle) -> (), resource.raw(), desc, at) }
    }

    /// Copies one descriptor from each of `from` into consecutive places from `to`.
    pub fn gather_descriptors(&self, to: CpuHandle, from: &[CpuHandle], kind: u32) {
        let count = from.len() as u32;
        unsafe {
            com_call!(
                self.com,
                23,
                fn(u32, *const CpuHandle, *const u32, u32, *const CpuHandle, *const u32, u32) -> (),
                1,
                &to,
                &count,
                count,
                from.as_ptr(),
                std::ptr::null(),
                kind
            )
        }
    }

    /// Copies `count` descriptors of `kind` from `from` to `to`.
    pub fn copy_descriptors(&self, count: u32, to: CpuHandle, from: CpuHandle, kind: u32) {
        unsafe { com_call!(self.com, 24, fn(u32, CpuHandle, CpuHandle, u32) -> (), count, to, from, kind) }
    }

    /// Where each level of a texture sits when copied through a buffer, and the bytes in all.
    pub fn footprints(&self, desc: &ResourceDesc, first: u32, out: &mut [Footprint]) -> u64 {
        let mut total = 0u64;
        unsafe {
            com_call!(
                self.com,
                38,
                fn(*const ResourceDesc, u32, u32, u64, *mut Footprint, *mut u32, *mut u64, *mut u64) -> (),
                desc,
                first,
                out.len() as u32,
                0,
                out.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut total
            )
        };
        total
    }

    pub fn query_heap(&self, kind: u32, count: u32) -> Result<QueryHeap, String> {
        let desc = [kind, count, 0];
        create("CreateQueryHeap", |out| unsafe {
            com_call!(
                self.com,
                39,
                fn(*const u32, *const Guid, *mut *mut c_void) -> HResult,
                desc.as_ptr(),
                &IID_QUERY_HEAP,
                out
            )
        })
        .map(QueryHeap)
    }

    /// A command signature for indirect indexed draws, `stride` bytes apart
    /// (`CreateCommandSignature`, slot 41; no root signature: draws only).
    pub fn draw_indexed_signature(&self, stride: u32) -> Result<CommandSignature, String> {
        let argument = IndirectArgument { kind: INDIRECT_DRAW_INDEXED, params: [0; 3] };
        let desc = CommandSignatureDesc { stride, count: 1, arguments: &argument, node_mask: 0 };
        create("CreateCommandSignature", |out| unsafe {
            com_call!(
                self.com,
                41,
                fn(*const CommandSignatureDesc, *mut c_void, *const Guid, *mut *mut c_void) -> HResult,
                &desc,
                std::ptr::null_mut(),
                &IID_COMMAND_SIGNATURE,
                out
            )
        })
        .map(CommandSignature)
    }

    /// Why the device stopped working (0 if it didn't), for error messages.
    pub fn removed_reason(&self) -> HResult {
        unsafe { com_call!(self.com, 37, fn() -> HResult) }
    }

    /// Fails with the removed reason when the device is gone.
    pub fn check_alive(&self) -> Result<(), String> {
        match self.removed_reason() {
            0 => Ok(()),
            hr => check(hr, "the graphics card stopped drawing (device removed)"),
        }
    }

    /// True when the debug layer's message queue is there.
    pub fn has_messages(&self) -> bool {
        self.info.is_some()
    }

    /// Takes the debug layer's stored errors and warnings, oldest first. Empty without it.
    pub fn messages(&self) -> Vec<String> {
        let Some(info) = &self.info else { return Vec::new() };
        let mut out = Vec::new();
        unsafe {
            let count = com_call!(info, 8, fn() -> u64);
            for i in 0..count {
                let mut len = 0usize;
                let get = |m: *mut Message, len: &mut usize| {
                    com_call!(info, 5, fn(u64, *mut Message, *mut usize) -> HResult, i, m, len)
                };
                if get(std::ptr::null_mut(), &mut len) < 0 {
                    continue;
                }
                let mut storage = vec![0u64; len.div_ceil(8)];
                let msg = storage.as_mut_ptr() as *mut Message;
                if get(msg, &mut len) < 0 {
                    continue;
                }
                let kind = match (*msg).severity {
                    0 | 1 => "error",
                    2 => "warning",
                    _ => continue,
                };
                out.push(format!("{kind}: {}", CStr::from_ptr((*msg).description).to_string_lossy()));
            }
            com_call!(info, 4, fn() -> ());
        }
        out
    }
}
