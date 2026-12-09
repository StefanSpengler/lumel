//! Which graphics card Vulkan draws on, and what it can do (`lumel gpu`
//! would print it): every physical device is read, the best one picked by
//! a fixed rule (a discrete card, then an integrated one, then the rest;
//! ties go to more video memory, then to the first listed), and its
//! features probed against what the renderer needs and what ray tracing
//! needs. Picking reads no clock and nothing random, so the same PC always
//! picks the same card.

use crate::sys::vulkan::*;
use std::ffi::c_void;

/// What one physical device is and supports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub name: String,
    /// The device's Vulkan version (packed; `version_name` spells it).
    pub api: u32,
    pub driver: u32,
    pub vendor: u32,
    pub device_type: u32,
    /// Bytes of the biggest device-local heap.
    pub video_memory: u64,
    /// The queue family that does graphics and compute (and timestamps).
    pub family: Option<u32>,
    pub timestamp_bits: u32,
    pub descriptor_indexing: bool,
    pub timeline_semaphores: bool,
    pub buffer_device_address: bool,
    pub dynamic_rendering: bool,
    pub synchronization2: bool,
    pub host_query_reset: bool,
    /// `VK_EXT_robustness2`'s null descriptors: an unbound register reads zeros.
    pub null_descriptor: bool,
    pub swapchain: bool,
    pub acceleration_structures: bool,
    pub ray_query: bool,
    /// Core 1.0 features the renderer turns on when present.
    pub core: PhysicalDeviceFeatures,
}

impl Probe {
    /// Everything the renderer can't draw without.
    pub fn missing(&self) -> Vec<&'static str> {
        let needs = [
            (self.api >= API_1_3, "Vulkan 1.3"),
            (self.family.is_some(), "a graphics and compute queue"),
            (self.descriptor_indexing, "descriptor indexing"),
            (self.timeline_semaphores, "timeline semaphores"),
            (self.buffer_device_address, "buffer device addresses"),
            (self.dynamic_rendering, "dynamic rendering"),
            (self.synchronization2, "synchronization2"),
            (self.host_query_reset, "host query reset"),
            (self.null_descriptor, "null descriptors (VK_EXT_robustness2)"),
        ];
        needs.iter().filter(|n| !n.0).map(|n| n.1).collect()
    }

    /// Inline ray queries from any shader, over acceleration structures.
    pub fn ray_tracing(&self) -> bool {
        self.acceleration_structures && self.ray_query && self.buffer_device_address
    }

    /// How much the fixed rule likes this device: higher is better.
    fn rank(&self) -> (bool, u32, u64) {
        let kind = match self.device_type {
            DEVICE_TYPE_DISCRETE => 4,
            DEVICE_TYPE_INTEGRATED => 3,
            DEVICE_TYPE_VIRTUAL => 2,
            DEVICE_TYPE_CPU => 1,
            _ => 0,
        };
        (self.missing().is_empty(), kind, self.video_memory)
    }
}

/// Reads one physical device.
pub fn probe_device(instance: &Instance, pd: VkPhysicalDevice) -> Result<Probe, String> {
    let extensions = instance.device_extensions(pd)?;
    let has = |n: &str| extensions.iter().any(|e| e == n);
    let accel_ext = has("VK_KHR_acceleration_structure") && has("VK_KHR_deferred_host_operations");
    let query_ext = has("VK_KHR_ray_query");
    let robust_ext = has("VK_EXT_robustness2");
    let (props, _) = instance.properties(pd, false);
    let memory = instance.memory(pd);
    let heaps = &memory.heaps[..memory.heap_count as usize];
    let video_memory = heaps.iter().filter(|h| h.flags & HEAP_DEVICE_LOCAL != 0).map(|h| h.size).max().unwrap_or(0);
    let families = instance.queue_families(pd);
    let both = QUEUE_GRAPHICS | QUEUE_COMPUTE;
    let family = families.iter().position(|f| f.flags & both == both && f.count > 0);
    // The feature chain: only structs of extensions the device has.
    let mut rq = PhysicalDeviceRayQueryFeatures {
        s_type: ST_PHYSICAL_DEVICE_RAY_QUERY_FEATURES,
        next: std::ptr::null_mut(),
        ray_query: 0,
    };
    let mut acc = PhysicalDeviceAccelerationStructureFeatures {
        s_type: ST_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES,
        next: std::ptr::null_mut(),
        acceleration_structure: 0,
        capture_replay: 0,
        indirect_build: 0,
        host_commands: 0,
        update_after_bind: 0,
    };
    let mut robust = PhysicalDeviceRobustness2Features {
        s_type: ST_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES,
        next: std::ptr::null_mut(),
        robust_buffer_access2: 0,
        robust_image_access2: 0,
        null_descriptor: 0,
    };
    let mut v13 = PhysicalDeviceVulkan13Features {
        s_type: ST_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES,
        next: std::ptr::null_mut(),
        f: [0; 15],
    };
    let mut v12 = PhysicalDeviceVulkan12Features {
        s_type: ST_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
        next: std::ptr::null_mut(),
        f: [0; 47],
    };
    let device_13 = props.api_version >= API_1_3;
    let mut head: *mut c_void = std::ptr::null_mut();
    if query_ext {
        rq.next = head;
        head = &mut rq as *mut _ as *mut c_void;
    }
    if accel_ext {
        acc.next = head;
        head = &mut acc as *mut _ as *mut c_void;
    }
    if robust_ext {
        robust.next = head;
        head = &mut robust as *mut _ as *mut c_void;
    }
    if device_13 {
        v13.next = head;
        v12.next = &mut v13 as *mut _ as *mut c_void;
        head = &mut v12 as *mut _ as *mut c_void;
    }
    let mut f2 = PhysicalDeviceFeatures2 {
        s_type: ST_PHYSICAL_DEVICE_FEATURES_2,
        next: head,
        features: PhysicalDeviceFeatures::default(),
    };
    instance.features(pd, &mut f2);
    let on = |b: Bool| b == TRUE;
    let v = &v12.f;
    Ok(Probe {
        name: fixed_name(&props.device_name),
        api: props.api_version,
        driver: props.driver_version,
        vendor: props.vendor_id,
        device_type: props.device_type,
        video_memory,
        family: family.map(|f| f as u32),
        timestamp_bits: family.map_or(0, |f| families[f].timestamp_valid_bits),
        descriptor_indexing: [
            V12_DESCRIPTOR_INDEXING,
            V12_RUNTIME_DESCRIPTOR_ARRAY,
            V12_PARTIALLY_BOUND,
            V12_SAMPLED_IMAGE_ARRAY_NON_UNIFORM_INDEXING,
            V12_SAMPLED_IMAGE_UPDATE_AFTER_BIND,
            V12_STORAGE_BUFFER_UPDATE_AFTER_BIND,
        ]
        .iter()
        .all(|&i| on(v[i])),
        timeline_semaphores: on(v[V12_TIMELINE_SEMAPHORE]),
        buffer_device_address: on(v[V12_BUFFER_DEVICE_ADDRESS]),
        host_query_reset: on(v[V12_HOST_QUERY_RESET]),
        dynamic_rendering: on(v13.f[V13_DYNAMIC_RENDERING]),
        synchronization2: on(v13.f[V13_SYNCHRONIZATION2]),
        null_descriptor: on(robust.null_descriptor),
        swapchain: has("VK_KHR_swapchain"),
        acceleration_structures: accel_ext && on(acc.acceleration_structure),
        ray_query: query_ext && on(rq.ray_query),
        core: f2.features,
    })
}

/// Every device on `instance`, read, with the index of the one the fixed rule picks.
pub fn pick(instance: &Instance) -> Result<(Vec<(VkPhysicalDevice, Probe)>, usize), String> {
    let all = instance.physical_devices()?;
    let probes = all.into_iter().map(|pd| Ok((pd, probe_device(instance, pd)?))).collect::<Result<Vec<_>, String>>()?;
    let best = (0..probes.len()).rev().max_by_key(|&i| probes[i].1.rank()); // ties: the first listed
    let best = best.ok_or("Vulkan lists no graphics card")?;
    let p = &probes[best].1;
    if !p.missing().is_empty() {
        return Err(format!("{} can't draw with Vulkan here: no {}", p.name, p.missing().join(", no ")));
    }
    Ok((probes, best))
}

/// Makes an instance and reads the card Vulkan would draw on.
pub fn probe() -> Result<Probe, String> {
    let instance = Instance::new(InstanceOptions::default())?;
    let (mut all, best) = pick(&instance)?;
    Ok(all.swap_remove(best).1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reads_a_real_card_or_says_why_not() {
        let _apart = super::super::tests::apart(false);
        let p = match probe() {
            Ok(p) => p,
            Err(e) => {
                // No Vulkan, or a card too old: an answer naming the reason, never a crash.
                assert!(e.contains("Vulkan") || e.contains("no "), "{e}");
                return;
            }
        };
        assert!(!p.name.is_empty(), "{p:?}");
        assert!(p.api >= API_1_3, "{}", version_name(p.api));
        assert!(p.video_memory > 0 && p.family.is_some(), "{p:?}");
        assert!(p.missing().is_empty(), "{:?}", p.missing());
        assert!(p.timestamp_bits > 0, "{p:?}");
        // The same PC picks the same card every time.
        assert_eq!(probe().expect("probed once already").name, p.name);
        eprintln!("vulkan: {} ({}), ray queries: {}", p.name, version_name(p.api), p.ray_tracing());
    }
}
