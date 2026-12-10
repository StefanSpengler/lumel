//! The function tables: every Vulkan command the engine calls, loaded by
//! name once per instance or device. Each table is all-or-nothing (a missing
//! command is an error naming it); extension tables are loaded only when the
//! extension is on.

use super::library::VoidFn;
use super::*;
use std::ffi::{c_char, c_void, CStr};

macro_rules! table {
    ($(#[$m:meta])* $name:ident { $($f:ident: fn($($a:ty),*) $(-> $r:ty)?;)* }) => {
        $(#[$m])*
        #[allow(non_snake_case)]
        pub struct $name { $(pub $f: unsafe extern "system" fn($($a),*) $(-> $r)?,)* }

        impl $name {
            /// Loads every command through `get`; an error names the first one missing.
            pub fn load(get: impl Fn(&CStr) -> Option<VoidFn>) -> Result<Self, String> {
                Ok($name { $($f: {
                    let name = concat!(stringify!($f), "\0");
                    let c = CStr::from_bytes_with_nul(name.as_bytes()).expect("one NUL at the end");
                    let f = get(c).ok_or_else(|| format!("Vulkan has no {}", stringify!($f)))?;
                    // SAFETY: the command of this name has the signature the field spells.
                    unsafe { std::mem::transmute::<VoidFn, unsafe extern "system" fn($($a),*) $(-> $r)?>(f) }
                },)* })
            }
        }
    };
}

type Alloc = *const c_void;
type Cmd = VkCommandBuffer;

table!(
    /// Instance-level commands.
    InstanceFns {
        vkDestroyInstance: fn(VkInstance, Alloc);
        vkEnumeratePhysicalDevices: fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32;
        vkGetPhysicalDeviceProperties2: fn(VkPhysicalDevice, *mut PhysicalDeviceProperties2);
        vkGetPhysicalDeviceFeatures2: fn(VkPhysicalDevice, *mut PhysicalDeviceFeatures2);
        vkGetPhysicalDeviceFormatProperties: fn(VkPhysicalDevice, u32, *mut FormatProperties);
        vkGetPhysicalDeviceMemoryProperties: fn(VkPhysicalDevice, *mut PhysicalDeviceMemoryProperties);
        vkGetPhysicalDeviceQueueFamilyProperties: fn(VkPhysicalDevice, *mut u32, *mut QueueFamilyProperties);
        vkEnumerateDeviceExtensionProperties: fn(VkPhysicalDevice, *const c_char, *mut u32, *mut ExtensionProperties) -> i32;
        vkCreateDevice: fn(VkPhysicalDevice, *const DeviceCreateInfo, Alloc, *mut VkDevice) -> i32;
        vkGetDeviceProcAddr: fn(VkDevice, *const c_char) -> Option<VoidFn>;
    }
);

table!(
    /// `VK_KHR_surface` and `VK_KHR_win32_surface`.
    SurfaceFns {
        vkCreateWin32SurfaceKHR: fn(VkInstance, *const Win32SurfaceCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroySurfaceKHR: fn(VkInstance, Handle, Alloc);
        vkGetPhysicalDeviceSurfaceSupportKHR: fn(VkPhysicalDevice, u32, Handle, *mut Bool) -> i32;
        vkGetPhysicalDeviceSurfaceCapabilitiesKHR: fn(VkPhysicalDevice, Handle, *mut SurfaceCapabilities) -> i32;
        vkGetPhysicalDeviceSurfaceFormatsKHR: fn(VkPhysicalDevice, Handle, *mut u32, *mut SurfaceFormat) -> i32;
        vkGetPhysicalDeviceSurfacePresentModesKHR: fn(VkPhysicalDevice, Handle, *mut u32, *mut u32) -> i32;
    }
);

table!(
    /// `VK_EXT_debug_utils` (only with the validation layer).
    DebugFns {
        vkCreateDebugUtilsMessengerEXT: fn(VkInstance, *const DebugUtilsMessengerCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyDebugUtilsMessengerEXT: fn(VkInstance, Handle, Alloc);
    }
);

table!(
    /// Core device-level commands (Vulkan 1.3).
    DeviceFns {
        vkDestroyDevice: fn(VkDevice, Alloc);
        vkGetDeviceQueue: fn(VkDevice, u32, u32, *mut VkQueue);
        vkDeviceWaitIdle: fn(VkDevice) -> i32;
        vkAllocateMemory: fn(VkDevice, *const MemoryAllocateInfo, Alloc, *mut Handle) -> i32;
        vkFreeMemory: fn(VkDevice, Handle, Alloc);
        vkMapMemory: fn(VkDevice, Handle, u64, u64, u32, *mut *mut c_void) -> i32;
        vkUnmapMemory: fn(VkDevice, Handle);
        vkCreateBuffer: fn(VkDevice, *const BufferCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyBuffer: fn(VkDevice, Handle, Alloc);
        vkGetBufferMemoryRequirements: fn(VkDevice, Handle, *mut MemoryRequirements);
        vkBindBufferMemory: fn(VkDevice, Handle, Handle, u64) -> i32;
        vkGetBufferDeviceAddress: fn(VkDevice, *const BufferDeviceAddressInfo) -> u64;
        vkCreateBufferView: fn(VkDevice, *const BufferViewCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyBufferView: fn(VkDevice, Handle, Alloc);
        vkCreateImage: fn(VkDevice, *const ImageCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyImage: fn(VkDevice, Handle, Alloc);
        vkGetImageMemoryRequirements: fn(VkDevice, Handle, *mut MemoryRequirements);
        vkBindImageMemory: fn(VkDevice, Handle, Handle, u64) -> i32;
        vkCreateImageView: fn(VkDevice, *const ImageViewCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyImageView: fn(VkDevice, Handle, Alloc);
        vkCreateSampler: fn(VkDevice, *const SamplerCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroySampler: fn(VkDevice, Handle, Alloc);
        vkCreateSemaphore: fn(VkDevice, *const SemaphoreCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroySemaphore: fn(VkDevice, Handle, Alloc);
        vkWaitSemaphores: fn(VkDevice, *const SemaphoreWaitInfo, u64) -> i32;
        vkGetSemaphoreCounterValue: fn(VkDevice, Handle, *mut u64) -> i32;
        vkCreateCommandPool: fn(VkDevice, *const CommandPoolCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyCommandPool: fn(VkDevice, Handle, Alloc);
        vkResetCommandPool: fn(VkDevice, Handle, u32) -> i32;
        vkAllocateCommandBuffers: fn(VkDevice, *const CommandBufferAllocateInfo, *mut Cmd) -> i32;
        vkBeginCommandBuffer: fn(Cmd, *const CommandBufferBeginInfo) -> i32;
        vkEndCommandBuffer: fn(Cmd) -> i32;
        vkQueueSubmit2: fn(VkQueue, u32, *const SubmitInfo2, Handle) -> i32;
        vkQueueWaitIdle: fn(VkQueue) -> i32;
        vkCreateDescriptorSetLayout: fn(VkDevice, *const DescriptorSetLayoutCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyDescriptorSetLayout: fn(VkDevice, Handle, Alloc);
        vkCreateDescriptorPool: fn(VkDevice, *const DescriptorPoolCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyDescriptorPool: fn(VkDevice, Handle, Alloc);
        vkResetDescriptorPool: fn(VkDevice, Handle, u32) -> i32;
        vkAllocateDescriptorSets: fn(VkDevice, *const DescriptorSetAllocateInfo, *mut Handle) -> i32;
        vkUpdateDescriptorSets: fn(VkDevice, u32, *const WriteDescriptorSet, u32, *const c_void);
        vkCreatePipelineLayout: fn(VkDevice, *const PipelineLayoutCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyPipelineLayout: fn(VkDevice, Handle, Alloc);
        vkCreateShaderModule: fn(VkDevice, *const ShaderModuleCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyShaderModule: fn(VkDevice, Handle, Alloc);
        vkCreateComputePipelines: fn(VkDevice, Handle, u32, *const ComputePipelineCreateInfo, Alloc, *mut Handle) -> i32;
        vkCreateGraphicsPipelines: fn(VkDevice, Handle, u32, *const GraphicsPipelineCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyPipeline: fn(VkDevice, Handle, Alloc);
        vkCreateQueryPool: fn(VkDevice, *const QueryPoolCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyQueryPool: fn(VkDevice, Handle, Alloc);
        vkGetQueryPoolResults: fn(VkDevice, Handle, u32, u32, usize, *mut c_void, u64, u32) -> i32;
        vkCmdPipelineBarrier2: fn(Cmd, *const DependencyInfo);
        vkCmdCopyBuffer: fn(Cmd, Handle, Handle, u32, *const BufferCopy);
        vkCmdCopyBufferToImage: fn(Cmd, Handle, Handle, u32, u32, *const BufferImageCopy);
        vkCmdCopyImageToBuffer: fn(Cmd, Handle, u32, Handle, u32, *const BufferImageCopy);
        vkCmdBlitImage: fn(Cmd, Handle, u32, Handle, u32, u32, *const ImageBlit, u32);
        vkCmdFillBuffer: fn(Cmd, Handle, u64, u64, u32);
        vkCmdClearColorImage: fn(Cmd, Handle, u32, *const ClearColor, u32, *const SubresourceRange);
        vkCmdBeginRendering: fn(Cmd, *const RenderingInfo);
        vkCmdEndRendering: fn(Cmd);
        vkCmdBindPipeline: fn(Cmd, u32, Handle);
        vkCmdBindDescriptorSets: fn(Cmd, u32, Handle, u32, u32, *const Handle, u32, *const u32);
        vkCmdPushConstants: fn(Cmd, Handle, u32, u32, u32, *const c_void);
        vkCmdBindVertexBuffers2: fn(Cmd, u32, u32, *const Handle, *const u64, *const u64, *const u64);
        vkCmdBindIndexBuffer: fn(Cmd, Handle, u64, u32);
        vkCmdDraw: fn(Cmd, u32, u32, u32, u32);
        vkCmdDrawIndexed: fn(Cmd, u32, u32, u32, i32, u32);
        vkCmdDrawIndexedIndirect: fn(Cmd, Handle, u64, u32, u32);
        vkCmdDispatch: fn(Cmd, u32, u32, u32);
        vkCmdSetViewport: fn(Cmd, u32, u32, *const Viewport);
        vkCmdSetScissor: fn(Cmd, u32, u32, *const Rect2d);
        vkCmdSetDepthBias: fn(Cmd, f32, f32, f32);
        vkCmdWriteTimestamp2: fn(Cmd, u64, Handle, u32);
        vkCmdResetQueryPool: fn(Cmd, Handle, u32, u32);
    }
);

table!(
    /// `VK_KHR_swapchain`.
    SwapchainFns {
        vkCreateSwapchainKHR: fn(VkDevice, *const SwapchainCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroySwapchainKHR: fn(VkDevice, Handle, Alloc);
        vkGetSwapchainImagesKHR: fn(VkDevice, Handle, *mut u32, *mut Handle) -> i32;
        vkAcquireNextImageKHR: fn(VkDevice, Handle, u64, Handle, Handle, *mut u32) -> i32;
        vkQueuePresentKHR: fn(VkQueue, *const PresentInfo) -> i32;
    }
);

table!(
    /// `VK_KHR_acceleration_structure`.
    AccelFns {
        vkCreateAccelerationStructureKHR: fn(VkDevice, *const AccelerationStructureCreateInfo, Alloc, *mut Handle) -> i32;
        vkDestroyAccelerationStructureKHR: fn(VkDevice, Handle, Alloc);
        vkGetAccelerationStructureBuildSizesKHR: fn(VkDevice, u32, *const AccelerationStructureBuildGeometryInfo, *const u32, *mut AccelerationStructureBuildSizesInfo);
        vkCmdBuildAccelerationStructuresKHR: fn(Cmd, u32, *const AccelerationStructureBuildGeometryInfo, *const *const AccelerationStructureBuildRangeInfo);
        vkGetAccelerationStructureDeviceAddressKHR: fn(VkDevice, *const AccelerationStructureDeviceAddressInfo) -> u64;
        vkCmdCopyAccelerationStructureKHR: fn(Cmd, *const CopyAccelerationStructureInfo);
        vkCmdWriteAccelerationStructuresPropertiesKHR: fn(Cmd, u32, *const Handle, u32, Handle, u32);
    }
);
