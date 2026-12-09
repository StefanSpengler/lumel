//! The window side: a Win32 surface (`VK_KHR_win32_surface`), what it
//! supports (`VK_KHR_surface`), and swap chains (`VK_KHR_swapchain`).

use super::{Bool, Handle};
use std::ffi::c_void;

pub const ST_WIN32_SURFACE_CREATE_INFO: u32 = 1_000_009_000;
pub const ST_SWAPCHAIN_CREATE_INFO: u32 = 1_000_001_000;
pub const ST_PRESENT_INFO: u32 = 1_000_001_001;

// VkPresentModeKHR.
pub const PRESENT_IMMEDIATE: u32 = 0;
pub const PRESENT_MAILBOX: u32 = 1;
pub const PRESENT_FIFO: u32 = 2;
/// `VK_COLOR_SPACE_SRGB_NONLINEAR_KHR`.
pub const COLOR_SPACE_SRGB: u32 = 0;
/// `VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR`.
pub const COMPOSITE_OPAQUE: u32 = 0x1;
/// `VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR`.
pub const TRANSFORM_IDENTITY: u32 = 0x1;

#[repr(C)]
pub struct Win32SurfaceCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub hinstance: *mut c_void,
    pub hwnd: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Extent2d {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SurfaceCapabilities {
    pub min_image_count: u32,
    /// 0: no limit.
    pub max_image_count: u32,
    /// `u32::MAX` both ways: the swap chain decides.
    pub current_extent: Extent2d,
    pub min_extent: Extent2d,
    pub max_extent: Extent2d,
    pub max_array_layers: u32,
    pub supported_transforms: u32,
    pub current_transform: u32,
    pub supported_composite_alpha: u32,
    pub supported_usage: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SurfaceFormat {
    pub format: u32,
    pub color_space: u32,
}

#[repr(C)]
pub struct SwapchainCreateInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub flags: u32,
    pub surface: Handle,
    pub min_image_count: u32,
    pub format: u32,
    pub color_space: u32,
    pub extent: Extent2d,
    pub array_layers: u32,
    pub usage: u32,
    pub sharing_mode: u32,
    pub family_count: u32,
    pub families: *const u32,
    pub transform: u32,
    pub composite_alpha: u32,
    pub present_mode: u32,
    pub clipped: Bool,
    pub old_swapchain: Handle,
}

#[repr(C)]
pub struct PresentInfo {
    pub s_type: u32,
    pub next: *const c_void,
    pub wait_count: u32,
    pub waits: *const Handle,
    pub swapchain_count: u32,
    pub swapchains: *const Handle,
    pub image_indices: *const u32,
    pub results: *mut i32,
}
