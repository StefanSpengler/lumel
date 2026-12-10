//! DXGI: the texel formats (`dxgiformat.h`), and the swap chain that puts
//! finished frames on a window (slots from `dxgi.h`, `dxgi1_2.h` and `dxgi1_3.h`).

use super::com::{beside, check, create, Com, Guid, HResult};
use super::win32::{CloseHandle, WaitForSingleObjectEx};
use std::ffi::c_void;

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

/// `DXGI_SAMPLE_DESC`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SampleDesc {
    pub count: u32,
    pub quality: u32,
}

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
    /// Made by `factory` (an `IDXGIFactory2` or later) for the Direct3D 12
    /// command `queue` that presents.
    ///
    /// # Safety
    /// `hwnd` must be a window that stays open as long as the swap chain.
    pub unsafe fn for_queue(
        factory: &Com,
        queue: &Com,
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
        // It makes the back buffers, Direct3D 12 resources: never while a queue is made or let go of.
        let chain = beside(|| {
            create("CreateSwapChainForHwnd", |out| unsafe {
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
                    queue.as_raw(),
                    hwnd,
                    &desc,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    out
                )
            })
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
        // It lets go of the old buffers and makes new ones: never while a queue is made or let go of.
        let resized = beside(|| unsafe {
            com_call!(self.com, 13, fn(u32, u32, u32, u32, u32) -> HResult, 0, width, height, 0, flags)
        });
        check(resized, "IDXGISwapChain::ResizeBuffers")
    }
}

impl Drop for SwapChain {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.ready) };
    }
}
