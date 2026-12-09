//! Opening the Vulkan loader (`vulkan-1.dll`, from System32 only, so a DLL
//! of that name beside the game can't stand in for it) once per process,
//! and the global functions it exports: `vkGetInstanceProcAddr`, and through
//! it instance creation and the layer and extension lists.

use super::{check, enumerate, fixed_name, ExtensionProperties, InstanceCreateInfo, LayerProperties, VkInstance};
use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}
/// `LOAD_LIBRARY_SEARCH_SYSTEM32`.
const SEARCH_SYSTEM32: u32 = 0x800;

pub type VoidFn = unsafe extern "system" fn();
pub type GetInstanceProcAddr = unsafe extern "system" fn(VkInstance, *const c_char) -> Option<VoidFn>;
type CreateInstance = unsafe extern "system" fn(*const InstanceCreateInfo, *const c_void, *mut VkInstance) -> i32;
type EnumerateLayers = unsafe extern "system" fn(*mut u32, *mut LayerProperties) -> i32;
type EnumerateExtensions = unsafe extern "system" fn(*const c_char, *mut u32, *mut ExtensionProperties) -> i32;
type EnumerateVersion = unsafe extern "system" fn(*mut u32) -> i32;

/// The loader's global functions.
pub struct Library {
    pub get_instance_proc_addr: GetInstanceProcAddr,
    pub create_instance: CreateInstance,
    enumerate_layers: EnumerateLayers,
    pub enumerate_extensions: EnumerateExtensions,
    enumerate_version: Option<EnumerateVersion>,
}

// Function pointers only: the loader's globals may be called from any thread.
unsafe impl Send for Library {}
unsafe impl Sync for Library {}

/// The loader, opened on first use; an error where Vulkan isn't installed.
pub fn library() -> Result<&'static Library, String> {
    static LIBRARY: OnceLock<Result<Library, String>> = OnceLock::new();
    LIBRARY.get_or_init(open).as_ref().map_err(Clone::clone)
}

fn open() -> Result<Library, String> {
    let name: Vec<u16> = "vulkan-1.dll".encode_utf16().chain([0]).collect();
    // SAFETY: a NUL-terminated name; the module stays loaded for the life of the process.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err("Vulkan isn't installed (no vulkan-1.dll in System32)".into());
    }
    // SAFETY: GetProcAddress on a loaded module with a NUL-terminated name.
    let gipa = unsafe { GetProcAddress(module, c"vkGetInstanceProcAddr".as_ptr()) };
    if gipa.is_null() {
        return Err("vulkan-1.dll has no vkGetInstanceProcAddr".into());
    }
    // SAFETY: the loader exports it with this signature.
    let gipa: GetInstanceProcAddr = unsafe { std::mem::transmute(gipa) };
    let global = |name: &CStr| unsafe { gipa(std::ptr::null_mut(), name.as_ptr()) };
    let need = |name: &CStr| global(name).ok_or_else(|| format!("the Vulkan loader has no {name:?}"));
    // SAFETY: each pointer is the named global command, whose signature the types spell.
    unsafe {
        Ok(Library {
            get_instance_proc_addr: gipa,
            create_instance: std::mem::transmute::<VoidFn, CreateInstance>(need(c"vkCreateInstance")?),
            enumerate_layers: std::mem::transmute::<VoidFn, EnumerateLayers>(need(
                c"vkEnumerateInstanceLayerProperties",
            )?),
            enumerate_extensions: std::mem::transmute::<VoidFn, EnumerateExtensions>(need(
                c"vkEnumerateInstanceExtensionProperties",
            )?),
            // Missing on a 1.0 loader, which is then 1.0.
            enumerate_version: global(c"vkEnumerateInstanceVersion")
                .map(|f| std::mem::transmute::<VoidFn, EnumerateVersion>(f)),
        })
    }
}

/// The highest Vulkan version the loader offers for instances.
pub fn instance_version() -> Result<u32, String> {
    let lib = library()?;
    let Some(f) = lib.enumerate_version else { return Ok(super::api_version(1, 0)) };
    let mut v = 0;
    // SAFETY: one out value.
    check(unsafe { f(&mut v) }, "vkEnumerateInstanceVersion")?;
    Ok(v)
}

/// The names of the instance layers installed (the validation layer is `VK_LAYER_KHRONOS_validation`).
pub fn layers() -> Result<Vec<String>, String> {
    let lib = library()?;
    // SAFETY: the count-then-fill protocol `enumerate` runs.
    let all = enumerate(LayerProperties::default(), |n, p| unsafe { (lib.enumerate_layers)(n, p) })?;
    Ok(all.iter().map(|l| fixed_name(&l.layer_name)).collect())
}

/// The names of the instance extensions the loader and drivers offer.
pub fn instance_extensions() -> Result<Vec<String>, String> {
    let lib = library()?;
    // SAFETY: the count-then-fill protocol; no layer named.
    let all = enumerate(ExtensionProperties::default(), |n, p| unsafe {
        (lib.enumerate_extensions)(std::ptr::null(), n, p)
    })?;
    Ok(all.iter().map(|e| fixed_name(&e.extension_name)).collect())
}

/// Turns a loaded command's pointer into its typed function.
///
/// # Safety
/// `F` must be the command's real signature.
pub unsafe fn cast<F: Copy>(f: VoidFn) -> F {
    debug_assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<VoidFn>());
    std::mem::transmute_copy(&f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loader_answers_or_says_why_not() {
        match library() {
            Ok(_) => {
                let v = instance_version().expect("the loader reports its version");
                assert!(v >= super::super::api_version(1, 0), "{v:x}");
                let ext = instance_extensions().expect("the loader lists extensions");
                assert!(ext.iter().any(|e| e == "VK_KHR_surface"), "{ext:?}");
                layers().expect("the loader lists layers");
            }
            Err(e) => assert!(e.contains("Vulkan"), "{e}"),
        }
    }
}
