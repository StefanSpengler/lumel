//! Vulkan: hand-written bindings to `vulkan-1.dll`, the loader every
//! Vulkan driver on Windows installs into System32. Values and layouts come
//! from the Khronos headers (`vulkan_core.h`, `vulkan_win32.h`, 1.3/1.4);
//! where a struct's size is easy to get wrong a test checks it.
//!
//! The loader is opened once for the life of the process (`library.rs`) and
//! never unloaded: drivers and layers keep state of their own past
//! `vkDestroyInstance`, and unloading them in a loop is itself a classic
//! leak. Every other function comes through `vkGetInstanceProcAddr` and
//! `vkGetDeviceProcAddr` into tables (`functions.rs`), the device's straight
//! from the driver, without the loader's trampoline.
//!
//! Handles: dispatchable ones (instance, physical device, device, queue,
//! command buffer) are pointers; the rest are `u64` (`VK_NULL_HANDLE` is 0).
//! [`Device`] makes and destroys the non-dispatchable objects and counts the
//! ones alive per kind ([`Kind`]), so a test can say "nothing leaked" on its
//! own device whatever other threads do.
//!
//! Files: `library.rs` (opening the loader, the global functions),
//! `functions.rs` (the instance and device function tables), `core.rs`
//! (instance, physical device, features, properties, queues), `resources.rs`
//! (memory, buffers, images, views, samplers, descriptors), `commands.rs`
//! (command buffers, barriers, submits, rendering), `pipeline.rs` (shader
//! modules, layouts, pipelines), `present.rs` (Win32 surface, swap chain),
//! `rt.rs` (acceleration structures), `instance.rs` and `device.rs` (the
//! owned instance and device with their thin calls).

mod commands;
mod core;
mod device;
mod functions;
mod instance;
mod library;
mod pipeline;
mod present;
mod resources;
mod rt;

pub use self::core::*;
pub use commands::*;
pub use device::{live_devices, Device, Kind, KINDS};
pub use functions::*;
pub use instance::{live_instances, Instance, InstanceOptions};
pub use library::{instance_extensions, instance_version, layers, library};
pub use pipeline::*;
pub use present::*;
pub use resources::*;
pub use rt::*;

use std::ffi::c_void;

pub type VkInstance = *mut c_void;
/// A physical device: a handle the loader hands out and only the loader reads, so passing
/// one around is never a dereference.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VkPhysicalDevice(pub *mut c_void);
pub type VkDevice = *mut c_void;
pub type VkQueue = *mut c_void;
pub type VkCommandBuffer = *mut c_void;
/// Every non-dispatchable handle (buffers, images, semaphores, ...).
pub type Handle = u64;
pub type Bool = u32;
pub const NULL: Handle = 0;
pub const TRUE: Bool = 1;
pub const FALSE: Bool = 0;
pub const WHOLE_SIZE: u64 = !0;
pub const QUEUE_FAMILY_IGNORED: u32 = !0;
/// `VK_REMAINING_MIP_LEVELS` / `VK_REMAINING_ARRAY_LAYERS`.
pub const REMAINING: u32 = !0;

/// `VK_MAKE_API_VERSION(0, major, minor, 0)`.
pub const fn api_version(major: u32, minor: u32) -> u32 {
    (major << 22) | (minor << 12)
}

/// The version a renderer asks for and a device must have: 1.3 brings
/// dynamic rendering, synchronization2, timeline semaphores, descriptor
/// indexing and buffer device addresses into core.
pub const API_1_3: u32 = api_version(1, 3);

/// "major.minor.patch" of a packed version.
pub fn version_name(v: u32) -> String {
    format!("{}.{}.{}", (v >> 22) & 0x7f, (v >> 12) & 0x3ff, v & 0xfff)
}

// VkResult values used by name.
pub const SUCCESS: i32 = 0;
pub const NOT_READY: i32 = 1;
pub const TIMEOUT: i32 = 2;
pub const INCOMPLETE: i32 = 5;
pub const SUBOPTIMAL: i32 = 1_000_001_003;
pub const ERROR_OUT_OF_HOST_MEMORY: i32 = -1;
pub const ERROR_OUT_OF_DEVICE_MEMORY: i32 = -2;
pub const ERROR_DEVICE_LOST: i32 = -4;
pub const ERROR_SURFACE_LOST: i32 = -1_000_000_000;
pub const ERROR_OUT_OF_DATE: i32 = -1_000_001_004;

/// A readable name for a `VkResult`.
pub fn result_name(r: i32) -> &'static str {
    match r {
        SUCCESS => "VK_SUCCESS",
        NOT_READY => "VK_NOT_READY",
        TIMEOUT => "VK_TIMEOUT",
        INCOMPLETE => "VK_INCOMPLETE",
        SUBOPTIMAL => "VK_SUBOPTIMAL_KHR",
        ERROR_OUT_OF_HOST_MEMORY => "VK_ERROR_OUT_OF_HOST_MEMORY",
        ERROR_OUT_OF_DEVICE_MEMORY => "VK_ERROR_OUT_OF_DEVICE_MEMORY",
        -3 => "VK_ERROR_INITIALIZATION_FAILED",
        ERROR_DEVICE_LOST => "VK_ERROR_DEVICE_LOST",
        -5 => "VK_ERROR_MEMORY_MAP_FAILED",
        -6 => "VK_ERROR_LAYER_NOT_PRESENT",
        -7 => "VK_ERROR_EXTENSION_NOT_PRESENT",
        -8 => "VK_ERROR_FEATURE_NOT_PRESENT",
        -9 => "VK_ERROR_INCOMPATIBLE_DRIVER",
        -10 => "VK_ERROR_TOO_MANY_OBJECTS",
        -11 => "VK_ERROR_FORMAT_NOT_SUPPORTED",
        -1_000_069_000 => "VK_ERROR_OUT_OF_POOL_MEMORY",
        ERROR_SURFACE_LOST => "VK_ERROR_SURFACE_LOST_KHR",
        -1_000_000_001 => "VK_ERROR_NATIVE_WINDOW_IN_USE_KHR",
        ERROR_OUT_OF_DATE => "VK_ERROR_OUT_OF_DATE_KHR",
        _ => "an unknown VkResult",
    }
}

/// `Ok` for `VK_SUCCESS`, else an error naming the call and the result.
pub fn check(result: i32, what: &str) -> Result<(), String> {
    match result {
        SUCCESS => Ok(()),
        r => Err(format!("{what} failed: {} ({r})", result_name(r))),
    }
}

/// A NUL-terminated name from a fixed C array (extension, layer and device names).
pub fn fixed_name(chars: &[std::ffi::c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Calls a Vulkan "count, then fill" query (`f(count, null)`, then `f(count, data)`) until it is complete.
pub fn enumerate<T: Copy>(empty: T, mut f: impl FnMut(&mut u32, *mut T) -> i32) -> Result<Vec<T>, String> {
    loop {
        let mut count = 0;
        check(f(&mut count, std::ptr::null_mut()), "a Vulkan count query")?;
        let mut out = vec![empty; count as usize];
        match f(&mut count, out.as_mut_ptr()) {
            INCOMPLETE => continue, // more appeared between the calls
            r => check(r, "a Vulkan list query")?,
        }
        out.truncate(count as usize);
        return Ok(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_pack_as_the_header_does() {
        // VK_API_VERSION_1_3 is 0x00403000 in vulkan_core.h.
        assert_eq!(API_1_3, 0x0040_3000);
        assert_eq!(version_name(0x0040_412f), "1.4.303");
    }

    #[test]
    fn struct_sizes_match_the_headers() {
        use std::mem::size_of;
        // sizeof() of each on x64 Windows, from vulkan_core.h.
        assert_eq!(size_of::<PhysicalDeviceLimits>(), 504);
        assert_eq!(size_of::<PhysicalDeviceProperties>(), 824);
        assert_eq!(size_of::<PhysicalDeviceMemoryProperties>(), 520);
        assert_eq!(size_of::<QueueFamilyProperties>(), 24);
        assert_eq!(size_of::<PhysicalDeviceFeatures>(), 220);
        assert_eq!(size_of::<PhysicalDeviceVulkan12Features>(), 208);
        assert_eq!(size_of::<PhysicalDeviceVulkan13Features>(), 80);
        assert_eq!(size_of::<ImageMemoryBarrier2>(), 96);
        assert_eq!(size_of::<ImageBlit>(), 80);
        assert_eq!(size_of::<AccelerationStructureGeometry>(), 96);
        assert_eq!(size_of::<AccelerationStructureBuildGeometryInfo>(), 80);
        assert_eq!(size_of::<AccelerationStructureInstance>(), 64);
        assert_eq!(size_of::<SwapchainCreateInfo>(), 104);
        assert_eq!(size_of::<SurfaceCapabilities>(), 52);
        assert_eq!(size_of::<GraphicsPipelineCreateInfo>(), 144);
        assert_eq!(size_of::<RenderingAttachmentInfo>(), 72);
    }
}
