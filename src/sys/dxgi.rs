//! DXGI: the graphics card's name, and the swap chain that puts finished
//! frames on a window (slots from `dxgi.h`, `dxgi1_2.h` and `dxgi1_3.h`).

use super::com::{check, create, Com, Guid, HResult};
use super::d3d11::{Device, SampleDesc, Texture2d, IID_TEXTURE2D};
use super::win32::{CloseHandle, WaitForSingleObjectEx};
use std::ffi::c_void;

const IID_DXGI_DEVICE: Guid =
    Guid { data1: 0x54ec77fa, data2: 0x1377, data3: 0x44e6, data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c] };
const IID_FACTORY2: Guid =
    Guid { data1: 0x50c83a1c, data2: 0xe072, data3: 0x4c48, data4: [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0] };
const IID_SWAP_CHAIN2: Guid =
    Guid { data1: 0xa8be2ac4, data2: 0x199f, data3: 0x4946, data4: [0xb3, 0x31, 0x79, 0x59, 0x9f, 0xb9, 0x8d, 0xe7] };

const IID_SWAP_CHAIN3: Guid =
    Guid { data1: 0x94d99bdb, data2: 0xf1f8, data3: 0x4ab0, data4: [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1] };

const USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
const SWAP_EFFECT_FLIP_DISCARD: u32 = 4;
/// The swap chain gives a handle that is signaled when it can take a new frame.
const FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 64;
const MWA_NO_ALT_ENTER: u32 = 1 << 1;
/// `Present` flag: only check whether the window can show a frame.
pub const PRESENT_TEST: u32 = 1;
/// `Present` result when the window can't be seen (minimized).
pub const STATUS_OCCLUDED: HResult = 0x087A_0001;

#[repr(C)]
struct AdapterDesc {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    luid: [u32; 2],
}

#[repr(C)]
struct SwapChainDesc1 {
    width: u32,
    height: u32,
    format: u32,
    stereo: i32,
    sample_desc: SampleDesc,
    buffer_usage: u32,
    buffer_count: u32,
    scaling: u32,
    swap_effect: u32,
    alpha_mode: u32,
    flags: u32,
}

/// `DXGI_FRAME_STATISTICS`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FrameStatistics {
    present_count: u32,
    present_refresh_count: u32,
    sync_refresh_count: u32,
    sync_qpc_time: i64,
    sync_gpu_time: i64,
}

/// The adapter (graphics card) a device runs on, and the factory that made it.
fn adapter_and_factory(device: &Device) -> Result<(Com, Com), String> {
    let dxgi_device = device.com.query(&IID_DXGI_DEVICE)?;
    let adapter = create("IDXGIDevice::GetAdapter", |out| unsafe {
        com_call!(dxgi_device, 7, fn(*mut *mut c_void) -> HResult, out)
    })?;
    let factory = create("IDXGIAdapter::GetParent", |out| unsafe {
        com_call!(adapter, 6, fn(*const Guid, *mut *mut c_void) -> HResult, &IID_FACTORY2, out)
    })?;
    Ok((adapter, factory))
}

/// The graphics card's name and its own memory in MB, e.g. ("NVIDIA GeForce RTX 3060 Ti", 8031).
pub fn adapter_name(device: &Device) -> Result<(String, usize), String> {
    let (adapter, _) = adapter_and_factory(device)?;
    let mut desc: AdapterDesc = unsafe { std::mem::zeroed() };
    check(unsafe { com_call!(adapter, 8, fn(*mut AdapterDesc) -> HResult, &mut desc) }, "IDXGIAdapter::GetDesc")?;
    let end = desc.description.iter().position(|&c| c == 0).unwrap_or(desc.description.len());
    Ok((String::from_utf16_lossy(&desc.description[..end]), desc.dedicated_video_memory / (1024 * 1024)))
}

/// Frames shown on a window, flip model: the GPU draws into one buffer
/// while the window shows the other. At most one frame waits to be shown,
/// and [`SwapChain::wait`] blocks until there is room for the next, so the
/// CPU starts a frame (and reads input) as late as possible.
pub struct SwapChain {
    com: Com,
    /// Signaled when the swap chain can take another frame.
    ready: *mut c_void,
}

// The handle is a kernel object; any thread may wait on it.
unsafe impl Send for SwapChain {}

impl SwapChain {
    /// # Safety
    /// `hwnd` must be a window that stays open as long as the swap chain.
    pub unsafe fn for_window(
        device: &Device,
        hwnd: *mut c_void,
        width: u32,
        height: u32,
        format: u32,
    ) -> Result<Self, String> {
        let (_, factory) = adapter_and_factory(device)?;
        unsafe { Self::made_by(&factory, &device.com, hwnd, (width, height), format) }
    }

    /// The same on Direct3D 12: made by `factory` (an `IDXGIFactory2` or later)
    /// for the command `queue` that presents.
    ///
    /// # Safety
    /// `hwnd` must be a window that stays open as long as the swap chain.
    pub unsafe fn for_queue(
        factory: &Com,
        queue: &Com,
        hwnd: *mut c_void,
        size: (u32, u32),
        format: u32,
    ) -> Result<Self, String> {
        unsafe { Self::made_by(factory, queue, hwnd, size, format) }
    }

    /// `owner` is the Direct3D 11 device or the Direct3D 12 queue.
    unsafe fn made_by(
        factory: &Com,
        owner: &Com,
        hwnd: *mut c_void,
        (width, height): (u32, u32),
        format: u32,
    ) -> Result<Self, String> {
        let desc = SwapChainDesc1 {
            width,
            height,
            format,
            stereo: 0,
            sample_desc: SampleDesc { count: 1, quality: 0 },
            buffer_usage: USAGE_RENDER_TARGET_OUTPUT,
            buffer_count: 2,
            scaling: 0,
            swap_effect: SWAP_EFFECT_FLIP_DISCARD,
            alpha_mode: 0,
            flags: FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
        };
        let chain = create("CreateSwapChainForHwnd", |out| unsafe {
            com_call!(
                factory,
                15,
                fn(
                    *mut c_void,
                    *mut c_void,
                    *const SwapChainDesc1,
                    *const c_void,
                    *mut c_void,
                    *mut *mut c_void,
                ) -> HResult,
                owner.as_raw(),
                hwnd,
                &desc,
                std::ptr::null(),
                std::ptr::null_mut(),
                out
            )
        })?;
        // Alt+Enter would switch to exclusive fullscreen, which this engine doesn't handle.
        unsafe { com_call!(factory, 8, fn(*mut c_void, u32) -> HResult, hwnd, MWA_NO_ALT_ENTER) };
        // IDXGISwapChain2: SetMaximumFrameLatency (31), GetFrameLatencyWaitableObject (33).
        let chain2 = chain.query(&IID_SWAP_CHAIN2)?;
        check(unsafe { com_call!(chain2, 31, fn(u32) -> HResult, 1) }, "IDXGISwapChain2::SetMaximumFrameLatency")?;
        let ready = unsafe { com_call!(chain2, 33, fn() -> *mut c_void) };
        if ready.is_null() {
            return Err("IDXGISwapChain2::GetFrameLatencyWaitableObject gave no handle".into());
        }
        Ok(SwapChain { com: chain, ready })
    }

    /// The newest frame the monitor has shown: its present number (counting
    /// every `present`) and the [`super::win32::qpc_now`] time of the refresh
    /// that showed it. `None` until the first one is shown.
    pub fn last_shown(&self) -> Option<(u32, i64)> {
        let mut s = FrameStatistics::default();
        // IDXGISwapChain::GetFrameStatistics (slot 16).
        let hr = unsafe { com_call!(self.com, 16, fn(*mut FrameStatistics) -> HResult, &mut s) };
        (hr == 0 && s.present_count > 0).then_some((s.present_count, s.sync_qpc_time))
    }

    /// How many frames have been presented so far (the newest one's number).
    pub fn present_count(&self) -> Option<u32> {
        let mut n = 0u32;
        // IDXGISwapChain::GetLastPresentCount (slot 17).
        let hr = unsafe { com_call!(self.com, 17, fn(*mut u32) -> HResult, &mut n) };
        (hr == 0).then_some(n)
    }

    /// Waits until the swap chain can take another frame, at most `timeout_ms`
    /// (it may never signal while the window can't be seen).
    pub fn wait(&self, timeout_ms: u32) {
        unsafe { WaitForSingleObjectEx(self.ready, timeout_ms, 1) };
    }

    /// Buffer `index` as the interface `iid` (Direct3D 12 draws into each by index).
    pub fn buffer(&self, index: u32, iid: &Guid) -> Result<Com, String> {
        create("IDXGISwapChain::GetBuffer", |out| unsafe {
            com_call!(self.com, 9, fn(u32, *const Guid, *mut *mut c_void) -> HResult, index, iid, out)
        })
    }

    /// The buffer the next `present` shows (`IDXGISwapChain3::GetCurrentBackBufferIndex`).
    pub fn current_buffer(&self) -> Result<u32, String> {
        let chain3 = self.com.query(&IID_SWAP_CHAIN3)?;
        Ok(unsafe { com_call!(chain3, 36, fn() -> u32) })
    }

    /// The buffer to draw the next frame into.
    pub fn back_buffer(&self) -> Result<Texture2d, String> {
        create("IDXGISwapChain::GetBuffer", |out| unsafe {
            com_call!(self.com, 9, fn(u32, *const Guid, *mut *mut c_void) -> HResult, 0, &IID_TEXTURE2D, out)
        })
        .map(Texture2d)
    }

    /// Shows the frame. `sync_interval` 1 waits for the monitor's next refresh
    /// (vsync), 0 shows it at once. Returns the raw result: `STATUS_OCCLUDED`
    /// when the window can't be seen.
    pub fn present(&self, sync_interval: u32, flags: u32) -> HResult {
        unsafe { com_call!(self.com, 8, fn(u32, u32) -> HResult, sync_interval, flags) }
    }

    /// Resizes the buffers after the window changed size. Every view of the
    /// old back buffer must be released first.
    pub fn resize(&self, width: u32, height: u32) -> Result<(), String> {
        // The flags must match the ones the swap chain was made with.
        let flags = FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
        check(
            unsafe { com_call!(self.com, 13, fn(u32, u32, u32, u32, u32) -> HResult, 0, width, height, 0, flags) },
            "IDXGISwapChain::ResizeBuffers",
        )
    }
}

impl Drop for SwapChain {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.ready) };
    }
}
