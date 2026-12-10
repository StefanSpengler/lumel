//! The Vulkan device everything else draws with ([`Gpu`]): the instance,
//! the card the probe picked, the device with what the renderer needs (and
//! ray queries when the card has them), one queue, the memory allocator and
//! the frames in flight. Buffers and images ([`Buffer`], [`Image`]) are made
//! here and handed back with `free` (at once) or `retire` (once the card is
//! past them). Dropping a `Gpu` waits for the card and destroys what is left.

use super::frames::{Frames, Retired};
use super::memory::{Allocation, Allocator, Usage};
use super::probe::{pick, Probe};
use crate::sys::vulkan::*;
use std::ffi::{c_char, c_void, CStr};

#[derive(Clone, Copy, Debug, Default)]
pub struct GpuOptions {
    /// The validation layer, when installed (`LUMEL_GPU_DEBUG`).
    pub validation: bool,
}

/// A buffer and its memory.
pub struct Buffer {
    pub handle: Handle,
    pub size: u64,
    /// Where it is for shaders and acceleration structure builds.
    pub address: u64,
    pub memory: Allocation,
}

impl Buffer {
    /// The processor's view of its bytes (upload and readback buffers only).
    pub fn mapped(&self) -> *mut u8 {
        self.memory.mapped
    }
}

/// A 2D image (array) with one view of all of it.
pub struct Image {
    pub handle: Handle,
    pub view: Handle,
    pub format: u32,
    pub size: (u32, u32),
    pub layers: u32,
    pub memory: Allocation,
}

pub struct Gpu {
    // Dropped in this order: the device before the instance.
    pub device: Device,
    pub instance: Instance,
    pub memory: Allocator,
    pub frames: Frames,
    pub queue: VkQueue,
    pub family: u32,
    pub probe: Probe,
    pub limits: PhysicalDeviceLimits,
    /// Acceleration structures and ray queries are on.
    pub ray_tracing: bool,
    /// Scratch buffers for structure builds start on this many bytes.
    pub scratch_align: u64,
    /// Whether 32-bit float images (bounce light's distance tiles) can be sampled with the
    /// linear filter: optional in Vulkan. Without it the shaders blend the four texels by hand.
    pub filters_float32: bool,
}

impl Gpu {
    pub fn new(options: GpuOptions) -> Result<Gpu, String> {
        let instance = Instance::new(InstanceOptions { validation: options.validation })?;
        let (mut probes, best) = pick(&instance)?;
        let (pd, probe) = probes.swap_remove(best);
        let family = probe.family.expect("pick checks the queue");
        let ray_tracing = probe.ray_tracing();
        let swapchain = probe.swapchain && instance.surface.is_some();
        let mut extensions: Vec<&CStr> = vec![c"VK_EXT_robustness2"];
        if swapchain {
            extensions.push(c"VK_KHR_swapchain");
        }
        if ray_tracing {
            extensions.extend([
                c"VK_KHR_acceleration_structure",
                c"VK_KHR_deferred_host_operations",
                c"VK_KHR_ray_query",
            ]);
        }
        let names: Vec<*const c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
        // What the renderer turns on: only what the probe saw, so creation can't fail on a feature.
        let mut rq = PhysicalDeviceRayQueryFeatures {
            s_type: ST_PHYSICAL_DEVICE_RAY_QUERY_FEATURES,
            next: std::ptr::null_mut(),
            ray_query: TRUE,
        };
        let mut acc = PhysicalDeviceAccelerationStructureFeatures {
            s_type: ST_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES,
            next: if ray_tracing { &mut rq as *mut _ as *mut c_void } else { std::ptr::null_mut() },
            acceleration_structure: TRUE,
            capture_replay: FALSE,
            indirect_build: FALSE,
            host_commands: FALSE,
            update_after_bind: FALSE,
        };
        let mut robust = PhysicalDeviceRobustness2Features {
            s_type: ST_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES,
            next: if ray_tracing { &mut acc as *mut _ as *mut c_void } else { std::ptr::null_mut() },
            robust_buffer_access2: FALSE,
            robust_image_access2: FALSE,
            null_descriptor: TRUE,
        };
        let mut v13 = PhysicalDeviceVulkan13Features {
            s_type: ST_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES,
            next: &mut robust as *mut _ as *mut c_void,
            f: [FALSE; 15],
        };
        v13.f[V13_SYNCHRONIZATION2] = TRUE;
        v13.f[V13_DYNAMIC_RENDERING] = TRUE;
        let mut v12 = PhysicalDeviceVulkan12Features {
            s_type: ST_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
            next: &mut v13 as *mut _ as *mut c_void,
            f: [FALSE; 47],
        };
        for i in [
            V12_DESCRIPTOR_INDEXING,
            V12_RUNTIME_DESCRIPTOR_ARRAY,
            V12_PARTIALLY_BOUND,
            V12_SAMPLED_IMAGE_ARRAY_NON_UNIFORM_INDEXING,
            V12_SAMPLED_IMAGE_UPDATE_AFTER_BIND,
            V12_STORAGE_BUFFER_UPDATE_AFTER_BIND,
            V12_TIMELINE_SEMAPHORE,
            V12_BUFFER_DEVICE_ADDRESS,
            V12_HOST_QUERY_RESET,
        ] {
            v12.f[i] = TRUE;
        }
        let mut core = PhysicalDeviceFeatures::default();
        for i in [
            F_IMAGE_CUBE_ARRAY,
            F_INDEPENDENT_BLEND,
            F_MULTI_DRAW_INDIRECT,
            F_DRAW_INDIRECT_FIRST_INSTANCE,
            F_DEPTH_CLAMP,
            F_SAMPLER_ANISOTROPY,
            F_FRAGMENT_STORES_AND_ATOMICS,
            F_SHADER_STORAGE_IMAGE_WRITE_WITHOUT_FORMAT,
        ] {
            core.0[i] = probe.core.0[i];
        }
        let features = PhysicalDeviceFeatures2 {
            s_type: ST_PHYSICAL_DEVICE_FEATURES_2,
            next: &mut v12 as *mut _ as *mut c_void,
            features: core,
        };
        let priority = 1.0f32;
        let queue_info = DeviceQueueCreateInfo {
            s_type: ST_DEVICE_QUEUE_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            family,
            count: 1,
            priorities: &priority,
        };
        let info = DeviceCreateInfo {
            s_type: ST_DEVICE_CREATE_INFO,
            next: &features as *const _ as *const c_void,
            flags: 0,
            queue_info_count: 1,
            queue_infos: &queue_info,
            layer_count: 0,
            layers: std::ptr::null(),
            extension_count: names.len() as u32,
            extensions: names.as_ptr(),
            enabled_features: std::ptr::null(),
        };
        let device = Device::new(&instance, pd, &info, (swapchain, ray_tracing))?;
        let (props, accel) = instance.properties(pd, ray_tracing);
        let wanted =
            FORMAT_FEATURE_SAMPLED_IMAGE | FORMAT_FEATURE_STORAGE_IMAGE | FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR;
        let filters_float32 = instance.format_features(pd, FORMAT_R32G32_SFLOAT) & wanted == wanted;
        let queue = device.queue(family, 0);
        // On an error the device drops before the instance (locals drop in reverse).
        let frames = Frames::new(&device, queue, family)?;
        Ok(Gpu {
            memory: Allocator::new(instance.memory(pd), true),
            frames,
            queue,
            family,
            probe,
            limits: props.limits,
            ray_tracing,
            scratch_align: (accel.min_scratch_offset_alignment as u64).max(1),
            filters_float32,
            device,
            instance,
        })
    }

    /// Whether this device can present to a window.
    pub fn can_present(&self) -> bool {
        self.device.swapchain.is_some()
    }

    /// A buffer of `size` bytes in `usage` memory (with a device address).
    pub fn buffer(&mut self, size: u64, usage: u32, memory: Usage) -> Result<Buffer, String> {
        let size = size.max(4);
        let info = BufferCreateInfo::new(size, usage | BUFFER_DEVICE_ADDRESS);
        let handle = self.device.buffer(&info).map_err(|e| format!("{e} ({size} bytes, usage 0x{usage:x})"))?;
        let req = self.device.buffer_requirements(handle);
        let piece = self.memory.allocate(&self.device, req, memory, true);
        let piece = piece.inspect_err(|_| self.device.destroy(Kind::Buffer, handle))?;
        if let Err(e) = self.device.bind_buffer(handle, piece.memory, piece.offset) {
            self.device.destroy(Kind::Buffer, handle);
            self.memory.free(&self.device, piece);
            return Err(e);
        }
        let address = self.device.buffer_address(handle);
        Ok(Buffer { handle, size, address, memory: piece })
    }

    /// An image in video memory, with one view of all its layers.
    pub fn image(&mut self, info: &ImageCreateInfo, view_type: u32, aspect: u32) -> Result<Image, String> {
        let handle = self.device.image(info)?;
        let req = self.device.image_requirements(handle);
        let piece = self.memory.allocate(&self.device, req, Usage::Device, false);
        let piece = piece.inspect_err(|_| self.device.destroy(Kind::Image, handle))?;
        let view = self
            .device
            .bind_image(handle, piece.memory, piece.offset)
            .and_then(|_| self.device.image_view(handle, view_type, info.format, aspect));
        match view {
            Ok(view) => Ok(Image {
                handle,
                view,
                format: info.format,
                size: (info.extent.width, info.extent.height),
                layers: info.array_layers,
                memory: piece,
            }),
            Err(e) => {
                self.device.destroy(Kind::Image, handle);
                self.memory.free(&self.device, piece);
                Err(e)
            }
        }
    }

    /// Destroys a buffer the card no longer uses.
    pub fn free_buffer(&mut self, b: Buffer) {
        self.device.destroy(Kind::Buffer, b.handle);
        self.memory.free(&self.device, b.memory);
    }

    /// Hands a buffer to the frames: destroyed once the card is past the work recorded so far.
    pub fn retire_buffer(&mut self, b: Buffer) {
        self.frames.retire(Retired::Object(Kind::Buffer, b.handle));
        self.frames.retire(Retired::Memory(b.memory));
    }

    pub fn retire_image(&mut self, i: Image) {
        self.frames.retire(Retired::Object(Kind::ImageView, i.view));
        self.frames.retire(Retired::Object(Kind::Image, i.handle));
        self.frames.retire(Retired::Memory(i.memory));
    }

    pub fn retire(&mut self, kind: Kind, h: Handle) {
        self.frames.retire(Retired::Object(kind, h));
    }

    /// Starts a frame (see `frames.rs`); the command buffer to record into.
    pub fn begin(&mut self) -> Result<VkCommandBuffer, String> {
        self.frames.begin(&self.device, &mut self.memory)
    }

    /// The open command buffer, opening one if none is.
    pub fn cmd(&mut self) -> Result<VkCommandBuffer, String> {
        self.frames.open(&self.device)
    }

    /// Sends what is recorded.
    pub fn submit(&mut self) -> Result<(), String> {
        self.frames.submit(&self.device, &mut self.memory, &[], &[])
    }

    /// Sends what is recorded and waits for the card to finish it.
    pub fn wait_idle(&mut self) -> Result<(), String> {
        self.frames.wait_idle(&self.device, &mut self.memory)
    }

    /// Records one barrier set into the open command buffer.
    pub fn barrier(&mut self, memory: &[MemoryBarrier2], images: &[ImageMemoryBarrier2]) -> Result<(), String> {
        let cmd = self.cmd()?;
        let info = DependencyInfo::new(memory, images);
        // SAFETY: the barriers live to the end of the call.
        unsafe { (self.device.fns.vkCmdPipelineBarrier2)(cmd, &info) };
        Ok(())
    }

    /// Validation messages so far (none without the layer).
    pub fn messages(&self) -> Vec<String> {
        self.instance.messages().0
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // Nothing is destroyed while the card may still use it.
        self.frames.release(&self.device, &mut self.memory);
        self.memory.release(&self.device);
    }
}
