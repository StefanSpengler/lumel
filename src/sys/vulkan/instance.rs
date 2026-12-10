//! The owned Vulkan instance: made with the surface extensions (when a
//! window may be drawn into) and the validation layer with a debug
//! messenger (when asked for and installed), destroyed on drop. Reads what
//! each physical device is: properties, features, memory, queue families,
//! extensions. Counts the instances alive in this process.

use super::library::{instance_extensions, library, VoidFn};
use super::*;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::Mutex;

static INSTANCES: AtomicIsize = AtomicIsize::new(0);

/// How many instances are alive in this process (a leak check reads it).
pub fn live_instances() -> isize {
    INSTANCES.load(Relaxed)
}

/// Makes, once, a bare instance that is never destroyed (not counted in [`live_instances`]).
///
/// NVIDIA's driver (576.02) tears down its per-process state when the last instance goes,
/// and one of its own threads then sometimes calls a null function: the process crashed
/// inside `vkDestroyInstance` in about 1 of 4 runs of 50 devices made and dropped. With this
/// one alive, the last instance never goes while the program runs.
fn keep_driver_loaded(lib: &super::library::Library, app: &ApplicationInfo) {
    static ANCHOR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    ANCHOR.get_or_init(|| {
        let info = InstanceCreateInfo {
            s_type: ST_INSTANCE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            application_info: app,
            layer_count: 0,
            layers: std::ptr::null(),
            extension_count: 0,
            extensions: std::ptr::null(),
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: `info` and `app` live to the end of the call.
        if unsafe { (lib.create_instance)(&info, std::ptr::null(), &mut handle) } != SUCCESS {
            return 0;
        }
        // The driver sets up its devices when they are first listed: do it here, on the anchor.
        // SAFETY: a live instance; a count-only call.
        if let Some(f) = unsafe { (lib.get_instance_proc_addr)(handle, c"vkEnumeratePhysicalDevices".as_ptr()) } {
            let list: unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32 =
                unsafe { super::library::cast(f) };
            let mut count = 0;
            unsafe { list(handle, &mut count, std::ptr::null_mut()) };
        }
        handle as usize
    });
}

/// Debug messages kept at most; later ones are only counted.
const MAX_MESSAGES: usize = 256;

#[derive(Default)]
struct Messages {
    kept: Vec<String>,
    total: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct InstanceOptions {
    /// Turn on `VK_LAYER_KHRONOS_validation` if it is installed.
    pub validation: bool,
}

pub struct Instance {
    pub handle: VkInstance,
    pub fns: InstanceFns,
    /// Present when the loader offers `VK_KHR_win32_surface`.
    pub surface: Option<SurfaceFns>,
    debug: Option<(DebugFns, Handle)>,
    messages: Box<Mutex<Messages>>,
}

// The handle and tables may be used from any thread; the messages are behind a lock.
unsafe impl Send for Instance {}

unsafe extern "system" fn on_message(
    severity: u32,
    _types: u32,
    data: *const DebugUtilsMessengerCallbackData,
    user: *mut c_void,
) -> Bool {
    // SAFETY: `user` is the instance's boxed message list, alive until the messenger is destroyed.
    let messages = unsafe { &*(user as *const Mutex<Messages>) };
    let text = unsafe { data.as_ref().filter(|d| !d.message.is_null()).map(|d| CStr::from_ptr(d.message)) };
    let text = text.map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
    if let Ok(mut m) = messages.lock() {
        m.total += 1;
        if m.kept.len() < MAX_MESSAGES {
            let kind = if severity >= DEBUG_SEVERITY_ERROR { "error" } else { "warning" };
            m.kept.push(format!("{kind}: {text}"));
        }
    }
    FALSE
}

impl Instance {
    /// A Vulkan 1.3 instance; an error where Vulkan or 1.3 is missing.
    pub fn new(options: InstanceOptions) -> Result<Instance, String> {
        let lib = library()?;
        let version = super::instance_version()?;
        if version < API_1_3 {
            return Err(format!("the Vulkan loader is {}, and 1.3 is needed", version_name(version)));
        }
        let available = instance_extensions()?;
        let has = |name: &str| available.iter().any(|e| e == name);
        let mut extensions: Vec<&CStr> = Vec::new();
        let surface = has("VK_KHR_surface") && has("VK_KHR_win32_surface");
        if surface {
            extensions.extend([c"VK_KHR_surface", c"VK_KHR_win32_surface"]);
        }
        let validation = options.validation
            && super::layers()?.iter().any(|l| l == "VK_LAYER_KHRONOS_validation")
            && has("VK_EXT_debug_utils");
        if validation {
            extensions.push(c"VK_EXT_debug_utils");
        }
        let layers: Vec<*const c_char> =
            if validation { vec![c"VK_LAYER_KHRONOS_validation".as_ptr()] } else { vec![] };
        let extension_ptrs: Vec<*const c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
        let name = CString::new("lumel").expect("no NUL");
        let app = ApplicationInfo {
            s_type: ST_APPLICATION_INFO,
            next: std::ptr::null(),
            application_name: name.as_ptr(),
            application_version: 1,
            engine_name: name.as_ptr(),
            engine_version: 1,
            api_version: API_1_3,
        };
        let info = InstanceCreateInfo {
            s_type: ST_INSTANCE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            application_info: &app,
            layer_count: layers.len() as u32,
            layers: layers.as_ptr(),
            extension_count: extension_ptrs.len() as u32,
            extensions: extension_ptrs.as_ptr(),
        };
        keep_driver_loaded(lib, &app);
        let mut handle = std::ptr::null_mut();
        // SAFETY: every pointer in `info` lives to the end of this call.
        check(unsafe { (lib.create_instance)(&info, std::ptr::null(), &mut handle) }, "vkCreateInstance")?;
        INSTANCES.fetch_add(1, Relaxed);
        let get = |n: &CStr| -> Option<VoidFn> { unsafe { (lib.get_instance_proc_addr)(handle, n.as_ptr()) } };
        let fns = match InstanceFns::load(get) {
            Ok(f) => f,
            Err(e) => {
                // SAFETY: made above, nothing made from it yet. Its destroy is a global-level command.
                if let Some(destroy) = get(c"vkDestroyInstance") {
                    let destroy: unsafe extern "system" fn(VkInstance, *const c_void) =
                        unsafe { super::library::cast(destroy) };
                    unsafe { destroy(handle, std::ptr::null()) };
                }
                INSTANCES.fetch_sub(1, Relaxed);
                return Err(e);
            }
        };
        let mut instance = Instance {
            handle,
            surface: if surface { SurfaceFns::load(get).ok() } else { None },
            fns,
            debug: None,
            messages: Box::default(),
        };
        if validation {
            let debug = DebugFns::load(get)?;
            let info = DebugUtilsMessengerCreateInfo {
                s_type: ST_DEBUG_UTILS_MESSENGER_CREATE_INFO,
                next: std::ptr::null(),
                flags: 0,
                severity: DEBUG_SEVERITY_WARNING | DEBUG_SEVERITY_ERROR,
                types: DEBUG_TYPES_ALL,
                callback: on_message,
                user_data: &*instance.messages as *const Mutex<Messages> as *mut c_void,
            };
            let mut messenger = 0;
            // SAFETY: the user data is boxed in the instance and outlives the messenger (destroyed first in drop).
            let r = unsafe { (debug.vkCreateDebugUtilsMessengerEXT)(handle, &info, std::ptr::null(), &mut messenger) };
            check(r, "vkCreateDebugUtilsMessengerEXT")?;
            instance.debug = Some((debug, messenger));
        }
        Ok(instance)
    }

    /// True when the validation layer is on and its messages are collected.
    pub fn validation(&self) -> bool {
        self.debug.is_some()
    }

    /// Validation warnings and errors so far (at most 256 kept), and how many there were.
    pub fn messages(&self) -> (Vec<String>, usize) {
        let m = self.messages.lock().unwrap_or_else(|e| e.into_inner());
        (m.kept.clone(), m.total)
    }

    pub fn physical_devices(&self) -> Result<Vec<VkPhysicalDevice>, String> {
        // SAFETY: the count-then-fill protocol on a live instance.
        enumerate(VkPhysicalDevice(std::ptr::null_mut()), |n, p| unsafe {
            (self.fns.vkEnumeratePhysicalDevices)(self.handle, n, p)
        })
    }

    /// The device's properties and, when it has acceleration structures, their limits.
    pub fn properties(
        &self,
        pd: VkPhysicalDevice,
        accel: bool,
    ) -> (PhysicalDeviceProperties, PhysicalDeviceAccelerationStructureProperties) {
        let mut a = PhysicalDeviceAccelerationStructureProperties {
            s_type: ST_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_PROPERTIES,
            ..Default::default()
        };
        let mut p = PhysicalDeviceProperties2 {
            s_type: ST_PHYSICAL_DEVICE_PROPERTIES_2,
            next: if accel { &mut a as *mut _ as *mut c_void } else { std::ptr::null_mut() },
            properties: PhysicalDeviceProperties::default(),
        };
        // SAFETY: a valid chain of out structs.
        unsafe { (self.fns.vkGetPhysicalDeviceProperties2)(pd, &mut p) };
        (p.properties, a)
    }

    /// What `format` supports in optimal tiling (`FORMAT_FEATURE_*` bits).
    pub fn format_features(&self, pd: VkPhysicalDevice, format: u32) -> u32 {
        let mut p = FormatProperties::default();
        // SAFETY: one out struct.
        unsafe { (self.fns.vkGetPhysicalDeviceFormatProperties)(pd, format, &mut p) };
        p.optimal_tiling
    }

    pub fn memory(&self, pd: VkPhysicalDevice) -> PhysicalDeviceMemoryProperties {
        let mut m = PhysicalDeviceMemoryProperties::default();
        // SAFETY: one out struct.
        unsafe { (self.fns.vkGetPhysicalDeviceMemoryProperties)(pd, &mut m) };
        m
    }

    pub fn queue_families(&self, pd: VkPhysicalDevice) -> Vec<QueueFamilyProperties> {
        let mut n = 0;
        // SAFETY: count, then fill; this query has no result code.
        unsafe { (self.fns.vkGetPhysicalDeviceQueueFamilyProperties)(pd, &mut n, std::ptr::null_mut()) };
        let mut out = vec![QueueFamilyProperties::default(); n as usize];
        unsafe { (self.fns.vkGetPhysicalDeviceQueueFamilyProperties)(pd, &mut n, out.as_mut_ptr()) };
        out.truncate(n as usize);
        out
    }

    pub fn device_extensions(&self, pd: VkPhysicalDevice) -> Result<Vec<String>, String> {
        let f = self.fns.vkEnumerateDeviceExtensionProperties;
        // SAFETY: the count-then-fill protocol; no layer named.
        let all = enumerate(ExtensionProperties::default(), |n, p| unsafe { f(pd, std::ptr::null(), n, p) })?;
        Ok(all.iter().map(|e| fixed_name(&e.extension_name)).collect())
    }

    /// The device's features through a `PhysicalDeviceFeatures2` chain (`next` must point at
    /// structs the device's extensions know).
    pub fn features(&self, pd: VkPhysicalDevice, chain: &mut PhysicalDeviceFeatures2) {
        // SAFETY: the caller's chain is valid out structs.
        unsafe { (self.fns.vkGetPhysicalDeviceFeatures2)(pd, chain) };
    }

    /// A surface on a Win32 window; `destroy_surface` releases it.
    pub fn create_surface(&self, hinstance: *mut c_void, hwnd: *mut c_void) -> Result<Handle, String> {
        let s = self.surface.as_ref().ok_or("this Vulkan has no VK_KHR_win32_surface")?;
        let info = Win32SurfaceCreateInfo {
            s_type: ST_WIN32_SURFACE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            hinstance,
            hwnd,
        };
        let mut surface = 0;
        // SAFETY: a live window handle from the caller.
        check(
            unsafe { (s.vkCreateWin32SurfaceKHR)(self.handle, &info, std::ptr::null(), &mut surface) },
            "vkCreateWin32SurfaceKHR",
        )?;
        Ok(surface)
    }

    pub fn destroy_surface(&self, surface: Handle) {
        if let Some(s) = &self.surface {
            // SAFETY: no swap chain uses it any more (the caller destroyed them first).
            unsafe { (s.vkDestroySurfaceKHR)(self.handle, surface, std::ptr::null()) };
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: every device and surface made from it is gone (their owners drop first).
        unsafe {
            if let Some((debug, messenger)) = self.debug.take() {
                (debug.vkDestroyDebugUtilsMessengerEXT)(self.handle, messenger, std::ptr::null());
            }
            (self.fns.vkDestroyInstance)(self.handle, std::ptr::null());
        }
        INSTANCES.fetch_sub(1, Relaxed);
    }
}
