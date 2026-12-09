//! The owned logical device: its function tables, and thin calls that make
//! and destroy its objects while counting the ones alive per [`Kind`]. One
//! `destroy` serves every kind, so an owner keeps `(Kind, Handle)` pairs and
//! a retire list needs no per-type code. Waits for the card and is destroyed
//! on drop; counts the devices alive in this process.

use super::library::VoidFn;
use super::*;
use std::cell::Cell;
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

static DEVICES: AtomicIsize = AtomicIsize::new(0);

/// How many devices are alive in this process.
pub fn live_devices() -> isize {
    DEVICES.load(Relaxed)
}

/// What kind of object a handle is (for `destroy` and the live counts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Memory,
    Buffer,
    BufferView,
    Image,
    ImageView,
    Sampler,
    Semaphore,
    CommandPool,
    DescriptorPool,
    SetLayout,
    PipelineLayout,
    Pipeline,
    ShaderModule,
    QueryPool,
    Swapchain,
    Structure,
}

pub const KINDS: usize = 16;

pub struct Device {
    pub handle: VkDevice,
    pub physical: VkPhysicalDevice,
    pub fns: DeviceFns,
    pub swapchain: Option<SwapchainFns>,
    pub accel: Option<AccelFns>,
    live: [Cell<isize>; KINDS],
}

// The device's calls may come from any thread; the counts are only touched by its owner's.
unsafe impl Send for Device {}

impl Device {
    /// Makes the device `info` describes on `pd`; `swapchain` and `accel` load those extensions' commands.
    pub fn new(
        instance: &Instance,
        pd: VkPhysicalDevice,
        info: &DeviceCreateInfo,
        (swapchain, accel): (bool, bool),
    ) -> Result<Device, String> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the caller's info and its chain are valid for this call.
        check(unsafe { (instance.fns.vkCreateDevice)(pd, info, std::ptr::null(), &mut handle) }, "vkCreateDevice")?;
        DEVICES.fetch_add(1, Relaxed);
        let gdpa = instance.fns.vkGetDeviceProcAddr;
        let get = |n: &CStr| -> Option<VoidFn> { unsafe { gdpa(handle, n.as_ptr()) } };
        let tables = (|| {
            let fns = DeviceFns::load(get)?;
            let s = if swapchain { Some(SwapchainFns::load(get)?) } else { None };
            let a = if accel { Some(AccelFns::load(get)?) } else { None };
            Ok::<_, String>((fns, s, a))
        })();
        let (fns, swapchain, accel) = match tables {
            Ok(t) => t,
            Err(e) => {
                if let Some(destroy) = get(c"vkDestroyDevice") {
                    // SAFETY: just made; nothing made from it.
                    let destroy: unsafe extern "system" fn(VkDevice, *const c_void) =
                        unsafe { super::library::cast(destroy) };
                    unsafe { destroy(handle, std::ptr::null()) };
                }
                DEVICES.fetch_sub(1, Relaxed);
                return Err(e);
            }
        };
        Ok(Device { handle, physical: pd, fns, swapchain, accel, live: Default::default() })
    }

    /// Objects alive per kind (in [`Kind`]'s order).
    pub fn live(&self) -> [isize; KINDS] {
        std::array::from_fn(|i| self.live[i].get())
    }

    fn count(&self, kind: Kind, n: isize) {
        let c = &self.live[kind as usize];
        c.set(c.get() + n);
    }

    /// Runs a `vkCreate*` call that writes one handle, and counts it.
    pub fn create(&self, kind: Kind, what: &str, f: impl FnOnce(*mut Handle) -> i32) -> Result<Handle, String> {
        let mut h = NULL;
        check(f(&mut h), what)?;
        self.count(kind, 1);
        Ok(h)
    }

    /// Destroys (or frees) one object; null handles are skipped.
    pub fn destroy(&self, kind: Kind, h: Handle) {
        if h == NULL {
            return;
        }
        let (d, f, n) = (self.handle, &self.fns, std::ptr::null());
        // SAFETY: the owner says the card no longer uses it (frames retire objects until it doesn't).
        unsafe {
            match kind {
                Kind::Memory => (f.vkFreeMemory)(d, h, n),
                Kind::Buffer => (f.vkDestroyBuffer)(d, h, n),
                Kind::BufferView => (f.vkDestroyBufferView)(d, h, n),
                Kind::Image => (f.vkDestroyImage)(d, h, n),
                Kind::ImageView => (f.vkDestroyImageView)(d, h, n),
                Kind::Sampler => (f.vkDestroySampler)(d, h, n),
                Kind::Semaphore => (f.vkDestroySemaphore)(d, h, n),
                Kind::CommandPool => (f.vkDestroyCommandPool)(d, h, n),
                Kind::DescriptorPool => (f.vkDestroyDescriptorPool)(d, h, n),
                Kind::SetLayout => (f.vkDestroyDescriptorSetLayout)(d, h, n),
                Kind::PipelineLayout => (f.vkDestroyPipelineLayout)(d, h, n),
                Kind::Pipeline => (f.vkDestroyPipeline)(d, h, n),
                Kind::ShaderModule => (f.vkDestroyShaderModule)(d, h, n),
                Kind::QueryPool => (f.vkDestroyQueryPool)(d, h, n),
                Kind::Swapchain => match &self.swapchain {
                    Some(s) => (s.vkDestroySwapchainKHR)(d, h, n),
                    None => return,
                },
                Kind::Structure => match &self.accel {
                    Some(a) => (a.vkDestroyAccelerationStructureKHR)(d, h, n),
                    None => return,
                },
            }
        }
        self.count(kind, -1);
    }

    pub fn queue(&self, family: u32, index: u32) -> VkQueue {
        let mut q = std::ptr::null_mut();
        // SAFETY: the family and index were asked for at creation.
        unsafe { (self.fns.vkGetDeviceQueue)(self.handle, family, index, &mut q) };
        q
    }

    pub fn wait_idle(&self) -> Result<(), String> {
        // SAFETY: a live device.
        check(unsafe { (self.fns.vkDeviceWaitIdle)(self.handle) }, "vkDeviceWaitIdle")
    }

    /// Device memory of `size` bytes from memory type `type_index` (with device addresses when `address`).
    pub fn allocate(&self, size: u64, type_index: u32, address: bool) -> Result<Handle, String> {
        let flags = MemoryAllocateFlagsInfo {
            s_type: ST_MEMORY_ALLOCATE_FLAGS_INFO,
            next: std::ptr::null(),
            flags: MEMORY_ALLOCATE_DEVICE_ADDRESS,
            device_mask: 0,
        };
        let info = MemoryAllocateInfo {
            s_type: ST_MEMORY_ALLOCATE_INFO,
            next: if address { &flags as *const _ as *const c_void } else { std::ptr::null() },
            size,
            type_index,
        };
        // SAFETY: a valid info chain.
        self.create(Kind::Memory, "vkAllocateMemory", |h| unsafe {
            (self.fns.vkAllocateMemory)(self.handle, &info, std::ptr::null(), h)
        })
    }

    /// Maps the whole of `memory` for good (unmapped when freed).
    pub fn map(&self, memory: Handle) -> Result<*mut u8, String> {
        let mut p = std::ptr::null_mut();
        // SAFETY: host-visible memory, mapped once.
        check(unsafe { (self.fns.vkMapMemory)(self.handle, memory, 0, WHOLE_SIZE, 0, &mut p) }, "vkMapMemory")?;
        Ok(p.cast())
    }

    pub fn buffer(&self, info: &BufferCreateInfo) -> Result<Handle, String> {
        // SAFETY: a valid info.
        self.create(Kind::Buffer, "vkCreateBuffer", |h| unsafe {
            (self.fns.vkCreateBuffer)(self.handle, info, std::ptr::null(), h)
        })
    }

    pub fn buffer_requirements(&self, buffer: Handle) -> MemoryRequirements {
        let mut r = MemoryRequirements::default();
        // SAFETY: a live buffer.
        unsafe { (self.fns.vkGetBufferMemoryRequirements)(self.handle, buffer, &mut r) };
        r
    }

    pub fn bind_buffer(&self, buffer: Handle, memory: Handle, offset: u64) -> Result<(), String> {
        // SAFETY: offset and size come from the buffer's requirements.
        check(unsafe { (self.fns.vkBindBufferMemory)(self.handle, buffer, memory, offset) }, "vkBindBufferMemory")
    }

    pub fn buffer_address(&self, buffer: Handle) -> u64 {
        let info = BufferDeviceAddressInfo { s_type: ST_BUFFER_DEVICE_ADDRESS_INFO, next: std::ptr::null(), buffer };
        // SAFETY: a buffer made with the device address usage, bound to memory.
        unsafe { (self.fns.vkGetBufferDeviceAddress)(self.handle, &info) }
    }

    pub fn image(&self, info: &ImageCreateInfo) -> Result<Handle, String> {
        // SAFETY: a valid info.
        self.create(Kind::Image, "vkCreateImage", |h| unsafe {
            (self.fns.vkCreateImage)(self.handle, info, std::ptr::null(), h)
        })
    }

    pub fn image_requirements(&self, image: Handle) -> MemoryRequirements {
        let mut r = MemoryRequirements::default();
        // SAFETY: a live image.
        unsafe { (self.fns.vkGetImageMemoryRequirements)(self.handle, image, &mut r) };
        r
    }

    pub fn bind_image(&self, image: Handle, memory: Handle, offset: u64) -> Result<(), String> {
        // SAFETY: offset and size come from the image's requirements.
        check(unsafe { (self.fns.vkBindImageMemory)(self.handle, image, memory, offset) }, "vkBindImageMemory")
    }

    /// A view of every mip and layer of `image`.
    pub fn image_view(&self, image: Handle, view_type: u32, format: u32, aspect: u32) -> Result<Handle, String> {
        let info = ImageViewCreateInfo {
            s_type: ST_IMAGE_VIEW_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            image,
            view_type,
            format,
            components: [0; 4],
            range: SubresourceRange::all(aspect),
        };
        // SAFETY: a valid info on a live image.
        self.create(Kind::ImageView, "vkCreateImageView", |h| unsafe {
            (self.fns.vkCreateImageView)(self.handle, &info, std::ptr::null(), h)
        })
    }

    /// A typed view of `range` bytes of `buffer` from `offset`.
    pub fn buffer_view(&self, buffer: Handle, format: u32, offset: u64, range: u64) -> Result<Handle, String> {
        let info = BufferViewCreateInfo {
            s_type: ST_BUFFER_VIEW_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            buffer,
            format,
            offset,
            range,
        };
        // SAFETY: a valid info on a live buffer.
        self.create(Kind::BufferView, "vkCreateBufferView", |h| unsafe {
            (self.fns.vkCreateBufferView)(self.handle, &info, std::ptr::null(), h)
        })
    }

    pub fn sampler(&self, info: &SamplerCreateInfo) -> Result<Handle, String> {
        // SAFETY: a valid info.
        self.create(Kind::Sampler, "vkCreateSampler", |h| unsafe {
            (self.fns.vkCreateSampler)(self.handle, info, std::ptr::null(), h)
        })
    }

    /// A binary semaphore, or a timeline one starting at `timeline`.
    pub fn semaphore(&self, timeline: Option<u64>) -> Result<Handle, String> {
        let kind = SemaphoreTypeCreateInfo {
            s_type: ST_SEMAPHORE_TYPE_CREATE_INFO,
            next: std::ptr::null(),
            semaphore_type: SEMAPHORE_TIMELINE,
            initial_value: timeline.unwrap_or(0),
        };
        let next = if timeline.is_some() { &kind as *const _ as *const c_void } else { std::ptr::null() };
        let info = SemaphoreCreateInfo { s_type: ST_SEMAPHORE_CREATE_INFO, next, flags: 0 };
        // SAFETY: a valid info chain.
        self.create(Kind::Semaphore, "vkCreateSemaphore", |h| unsafe {
            (self.fns.vkCreateSemaphore)(self.handle, &info, std::ptr::null(), h)
        })
    }

    /// The timeline semaphore's value now.
    pub fn semaphore_value(&self, semaphore: Handle) -> Result<u64, String> {
        let mut v = 0;
        // SAFETY: a live timeline semaphore.
        check(
            unsafe { (self.fns.vkGetSemaphoreCounterValue)(self.handle, semaphore, &mut v) },
            "vkGetSemaphoreCounterValue",
        )?;
        Ok(v)
    }

    /// Waits up to `timeout_ns` for the timeline to reach `value`: false on a timeout.
    pub fn wait_semaphore(&self, semaphore: Handle, value: u64, timeout_ns: u64) -> Result<bool, String> {
        let info = SemaphoreWaitInfo {
            s_type: ST_SEMAPHORE_WAIT_INFO,
            next: std::ptr::null(),
            flags: 0,
            count: 1,
            semaphores: &semaphore,
            values: &value,
        };
        // SAFETY: a live timeline semaphore.
        match unsafe { (self.fns.vkWaitSemaphores)(self.handle, &info, timeout_ns) } {
            TIMEOUT => Ok(false),
            r => check(r, "vkWaitSemaphores").map(|_| true),
        }
    }

    pub fn command_pool(&self, family: u32, flags: u32) -> Result<Handle, String> {
        let info = CommandPoolCreateInfo { s_type: ST_COMMAND_POOL_CREATE_INFO, next: std::ptr::null(), flags, family };
        // SAFETY: a valid info.
        self.create(Kind::CommandPool, "vkCreateCommandPool", |h| unsafe {
            (self.fns.vkCreateCommandPool)(self.handle, &info, std::ptr::null(), h)
        })
    }

    /// One primary command buffer from `pool` (freed with the pool).
    pub fn command_buffer(&self, pool: Handle) -> Result<VkCommandBuffer, String> {
        let info = CommandBufferAllocateInfo {
            s_type: ST_COMMAND_BUFFER_ALLOCATE_INFO,
            next: std::ptr::null(),
            pool,
            level: BUFFER_LEVEL_PRIMARY,
            count: 1,
        };
        let mut cb = std::ptr::null_mut();
        // SAFETY: a valid info; one buffer out.
        check(unsafe { (self.fns.vkAllocateCommandBuffers)(self.handle, &info, &mut cb) }, "vkAllocateCommandBuffers")?;
        Ok(cb)
    }

    pub fn query_pool(&self, query_type: u32, count: u32) -> Result<Handle, String> {
        let info = QueryPoolCreateInfo {
            s_type: ST_QUERY_POOL_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            query_type,
            count,
            statistics: 0,
        };
        // SAFETY: a valid info.
        self.create(Kind::QueryPool, "vkCreateQueryPool", |h| unsafe {
            (self.fns.vkCreateQueryPool)(self.handle, &info, std::ptr::null(), h)
        })
    }

    /// `count` 64-bit results from `first`; `Ok(None)` while not all are ready.
    pub fn query_results(&self, pool: Handle, first: u32, count: u32, wait: bool) -> Result<Option<Vec<u64>>, String> {
        let mut out = vec![0u64; count as usize];
        let flags = QUERY_RESULT_64 | if wait { QUERY_RESULT_WAIT } else { 0 };
        let bytes = out.len() * 8;
        // SAFETY: room for `count` u64 values, 8 bytes apart.
        let r = unsafe {
            (self.fns.vkGetQueryPoolResults)(self.handle, pool, first, count, bytes, out.as_mut_ptr().cast(), 8, flags)
        };
        match r {
            NOT_READY => Ok(None),
            r => check(r, "vkGetQueryPoolResults").map(|_| Some(out)),
        }
    }

    pub fn shader_module(&self, words: &[u32]) -> Result<Handle, String> {
        let info = ShaderModuleCreateInfo {
            s_type: ST_SHADER_MODULE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            code_size: words.len() * 4,
            code: words.as_ptr(),
        };
        // SAFETY: the words live for the call.
        self.create(Kind::ShaderModule, "vkCreateShaderModule", |h| unsafe {
            (self.fns.vkCreateShaderModule)(self.handle, &info, std::ptr::null(), h)
        })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the owner destroyed every child first; the card finishes before the device goes.
        unsafe {
            (self.fns.vkDeviceWaitIdle)(self.handle);
            (self.fns.vkDestroyDevice)(self.handle, std::ptr::null());
        }
        DEVICES.fetch_sub(1, Relaxed);
    }
}
