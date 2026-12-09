//! Ray tracing acceleration structures (`VK_KHR_acceleration_structure`),
//! the same plan as `gpu12/accel.rs`: one bottom-level structure per mesh
//! (fast trace, compacted once built if the mesh is a still shape), one
//! top-level structure over the scene's objects built again every frame from
//! the instance list (or refit when only placements moved), each instance's
//! custom index the object's index, its mask the shadow rays' bit for full
//! shadow casters (`gpu12::accel::casts_traced_shadow`).
//!
//! Memory: build scratch is one pooled buffer, grown by doubling, shared by
//! a batch of builds at separate aligned offsets; the top level's buffer
//! grows the same way (its structure made again with it). A replaced
//! structure, a structure of a mesh that went and an outgrown buffer are
//! retired (destroyed once the card is past them), never while a frame might
//! trace them. Compacted sizes come back through a query pool.

use super::context::{Buffer, Gpu};
use super::memory::Usage;
use super::meshes::Meshes;
use super::pipelines::VERTEX_STRIDE;
use super::ring::Ring;
use crate::gpu::constants::placement;
use crate::gpu12::accel::{casts_traced_shadow, AccelTimes, SHADOW_RAYS};
use crate::gpu12::ray_cutout::CutPlan;
use crate::scene::Scene;
use crate::sys::vulkan::*;

const AS_USAGE: u32 = BUFFER_ACCELERATION_STRUCTURE_STORAGE;
const BUILD: (u64, u64) = (STAGE2_ACCELERATION_STRUCTURE_BUILD, ACCESS2_ACCELERATION_STRUCTURE_WRITE);
const BUILT: (u64, u64) = (
    STAGE2_ACCELERATION_STRUCTURE_BUILD | STAGE2_COMPUTE_SHADER,
    ACCESS2_ACCELERATION_STRUCTURE_READ | ACCESS2_ACCELERATION_STRUCTURE_WRITE,
);

/// A structure and the buffer it lives in.
struct Structure {
    handle: Handle,
    buffer: Buffer,
    address: u64,
}

struct Blas {
    s: Structure,
    revision: [u64; 2],
    bytes: u64,
}

/// A buffer that grows by doubling; the old one retires.
#[derive(Default)]
struct Pool {
    buffer: Option<Buffer>,
    bytes: u64,
    /// Where its usable bytes start on the card: the buffer's address rounded up to this.
    align: u64,
}

impl Pool {
    fn aligned(align: u64) -> Pool {
        Pool { align, ..Pool::default() }
    }

    /// At least `bytes` from [`Pool::address`], with `usage`; true when the buffer is new.
    fn at_least(&mut self, gpu: &mut Gpu, bytes: u64, usage: u32) -> Result<bool, String> {
        if self.bytes >= bytes {
            return Ok(false);
        }
        let size = bytes.next_power_of_two().max(1 << 16);
        // A buffer's memory is placed at its own alignment (64 bytes for a storage buffer on
        // NVIDIA), which can be less than the structures' scratch needs: room to round up.
        let fresh = gpu.buffer(size + self.align, usage, Usage::Device)?;
        if let Some(old) = self.buffer.replace(fresh) {
            gpu.retire_buffer(old);
        }
        self.bytes = size;
        Ok(true)
    }

    fn address(&self) -> u64 {
        self.buffer.as_ref().map_or(0, |b| b.address.next_multiple_of(self.align.max(1)))
    }
}

pub struct Accel {
    blas: Vec<Option<Blas>>,
    tlas_pool: Pool,
    tlas: Option<Handle>,
    scratch: Pool,
    /// Compacted sizes (one query per build) and timestamps (4).
    sizes: Handle,
    sizes_count: u32,
    timer: Handle,
    instances: Vec<AccelerationStructureInstance>,
    built: Option<usize>,
}

fn structure(gpu: &mut Gpu, buffer: Buffer, size: u64, kind: u32) -> Result<Structure, String> {
    let a = gpu.device.accel.as_ref().ok_or("no acceleration structures on this device")?;
    let info = AccelerationStructureCreateInfo {
        s_type: ST_ACCELERATION_STRUCTURE_CREATE_INFO,
        next: std::ptr::null(),
        create_flags: 0,
        buffer: buffer.handle,
        offset: 0,
        size,
        kind,
        device_address: 0,
    };
    let d = &gpu.device;
    // SAFETY: the buffer holds `size` bytes with structure storage usage.
    let handle = d.create(Kind::Structure, "vkCreateAccelerationStructureKHR", |h| unsafe {
        (a.vkCreateAccelerationStructureKHR)(d.handle, &info, std::ptr::null(), h)
    });
    let handle = match handle {
        Ok(h) => h,
        Err(e) => {
            gpu.free_buffer(buffer);
            return Err(e);
        }
    };
    let info = AccelerationStructureDeviceAddressInfo {
        s_type: ST_ACCELERATION_STRUCTURE_DEVICE_ADDRESS_INFO,
        next: std::ptr::null(),
        structure: handle,
    };
    // SAFETY: a live structure.
    let address = unsafe { (a.vkGetAccelerationStructureDeviceAddressKHR)(d.handle, &info) };
    Ok(Structure { handle, buffer, address })
}

fn retire(gpu: &mut Gpu, s: Structure) {
    gpu.retire(Kind::Structure, s.handle);
    gpu.retire_buffer(s.buffer);
}

fn sizes_of(
    gpu: &Gpu,
    info: &AccelerationStructureBuildGeometryInfo,
    primitives: u32,
) -> AccelerationStructureBuildSizesInfo {
    let mut s = AccelerationStructureBuildSizesInfo {
        s_type: ST_ACCELERATION_STRUCTURE_BUILD_SIZES_INFO,
        ..Default::default()
    };
    let a = gpu.device.accel.as_ref().expect("checked by the caller");
    // SAFETY: one geometry, one primitive count.
    unsafe {
        (a.vkGetAccelerationStructureBuildSizesKHR)(gpu.device.handle, BUILD_ON_DEVICE, info, &primitives, &mut s)
    };
    s
}

impl super::VulkanRenderer {
    /// True when the device can build ray tracing structures.
    pub fn can_trace(&self) -> bool {
        self.gpu.ray_tracing
    }

    /// Builds what changed of `scene`'s structures at `time`: a BLAS for each new or reposed
    /// mesh (compacting the still ones), then the TLAS, rebuilt (or, with `refit`, updated in
    /// place when the object count is the same). Waits for the card and returns what it cost.
    pub fn build_accel(&mut self, scene: &Scene, time: f32, refit: bool) -> Result<AccelTimes, String> {
        if !self.can_trace() {
            return Err(format!("{} has no Vulkan ray tracing (VK_KHR_acceleration_structure)", self.adapter()));
        }
        self.begin_frame()?;
        if self.meshes.sync(&mut self.gpu, scene)? {
            self.instances = crate::gpu::instances::Instances::default();
        }
        self.structures(scene, time, (refit, true))
    }

    /// Records this frame's structure builds (meshes already synced): with `measure`, waits
    /// for the card and reads the build times.
    pub(super) fn structures(
        &mut self,
        scene: &Scene,
        time: f32,
        (refit, measure): (bool, bool),
    ) -> Result<AccelTimes, String> {
        self.end_rendering();
        if self.accel.is_none() {
            self.accel = Some(Accel::new(&self.gpu)?);
        }
        self.sync_ray_cuts(scene)?;
        let mut accel = self.accel.take().expect("made above");
        let result =
            accel.build(&mut self.gpu, (&mut self.ring, &self.meshes, &self.cuts.plan), scene, (time, refit, measure));
        self.accel = Some(accel);
        result
    }

    /// Acceleration structures alive (a leak test watches it).
    pub fn structures_alive(&self) -> usize {
        self.accel.as_ref().map_or(0, Accel::count)
    }
}

impl Accel {
    pub fn new(gpu: &Gpu) -> Result<Accel, String> {
        if !gpu.ray_tracing {
            return Err(format!("{} has no Vulkan ray tracing (VK_KHR_acceleration_structure)", gpu.probe.name));
        }
        let timer = gpu.device.query_pool(QUERY_TIMESTAMP, 4)?;
        Ok(Accel {
            blas: Vec::new(),
            tlas_pool: Pool::default(),
            tlas: None,
            scratch: Pool::aligned(gpu.scratch_align.max(256)),
            sizes: NULL,
            sizes_count: 0,
            timer,
            instances: Vec::new(),
            built: None,
        })
    }

    /// Structures alive: bottom-level ones and the top-level one.
    pub fn count(&self) -> usize {
        self.blas.iter().flatten().count() + self.tlas.is_some() as usize
    }

    /// The top-level structure, once built.
    pub fn tlas(&self) -> Option<Handle> {
        self.tlas
    }

    /// Retires every structure and buffer.
    pub fn release(&mut self, gpu: &mut Gpu) {
        for b in self.blas.drain(..).flatten() {
            retire(gpu, b.s);
        }
        if let Some(t) = self.tlas.take() {
            gpu.retire(Kind::Structure, t);
        }
        for p in [&mut self.tlas_pool, &mut self.scratch] {
            if let Some(b) = p.buffer.take() {
                gpu.retire_buffer(b);
            }
            p.bytes = 0;
        }
        gpu.retire(Kind::QueryPool, std::mem::replace(&mut self.sizes, NULL));
        gpu.retire(Kind::QueryPool, std::mem::replace(&mut self.timer, NULL));
    }

    fn stamp(&self, gpu: &mut Gpu, i: u32) -> Result<(), String> {
        let cmd = gpu.cmd()?;
        // SAFETY: a query of the timer pool, reset at the start of this build.
        unsafe { (gpu.device.fns.vkCmdWriteTimestamp2)(cmd, STAGE2_ALL_COMMANDS, self.timer, i) };
        Ok(())
    }

    /// Records the builds of what changed: a BLAS for each new or reposed mesh (the still
    /// ones compacted), then the TLAS. With `measure`, waits for the card and times them.
    pub fn build(
        &mut self,
        gpu: &mut Gpu,
        (ring, meshes, cuts): (&mut Ring, &Meshes, &CutPlan),
        scene: &Scene,
        (time, refit, measure): (f32, bool, bool),
    ) -> Result<AccelTimes, String> {
        let revisions = scene.revisions();
        for (i, b) in self.blas.iter_mut().enumerate() {
            let current = revisions.get(i).copied().filter(|_| meshes.meshes.get(i).is_some_and(Option::is_some));
            if b.as_ref().is_some_and(|b| Some(b.revision) != current) {
                retire(gpu, b.take().expect("checked above").s);
            }
        }
        for b in self.blas.drain(meshes.meshes.len().min(self.blas.len())..).flatten() {
            retire(gpu, b.s);
        }
        self.blas.resize_with(meshes.meshes.len(), || None);
        let cmd = gpu.cmd()?;
        // SAFETY: outside any rendering instance (the renderer ends it before building).
        unsafe { (gpu.device.fns.vkCmdResetQueryPool)(cmd, self.timer, 0, 4) };
        self.stamp(gpu, 0)?;
        // 1. Bottom level: every mesh whose structure is missing, in one batch.
        let mut geometries = Vec::new();
        for (i, m) in meshes.meshes.iter().enumerate() {
            let Some(m) = m.as_ref().filter(|_| self.blas[i].is_none()) else { continue };
            let still = revisions[i][0] == revisions[i][1];
            let geometry = AccelerationStructureGeometry::triangles(
                m.vertices.address,
                VERTEX_STRIDE as u64,
                m.vertex_count,
                m.indices.address,
            );
            geometries.push((i, geometry, m.index_count / 3, still));
        }
        let align = gpu.scratch_align.max(256);
        let mut infos = Vec::with_capacity(geometries.len());
        for (_, g, n, still) in &geometries {
            let flags = BUILD_PREFER_FAST_TRACE | if *still { BUILD_ALLOW_COMPACTION } else { 0 };
            let info = AccelerationStructureBuildGeometryInfo::new(AS_BOTTOM_LEVEL, flags, g);
            infos.push((info, sizes_of(gpu, &info, *n)));
        }
        let scratch_need: u64 = infos.iter().map(|i| i.1.build_scratch_size.next_multiple_of(align)).sum();
        self.scratch.at_least(gpu, scratch_need.max(1), BUFFER_STORAGE)?;
        let compacting = geometries.iter().filter(|g| g.3).count() as u32;
        if compacting > self.sizes_count {
            gpu.retire(Kind::QueryPool, self.sizes);
            self.sizes =
                gpu.device.query_pool(QUERY_ACCELERATION_STRUCTURE_COMPACTED_SIZE, compacting.next_power_of_two())?;
            self.sizes_count = compacting.next_power_of_two();
        }
        let mut fresh: Vec<(usize, Structure, bool, u64)> = Vec::with_capacity(geometries.len());
        let mut offset = 0;
        for ((i, _, n, still), (info, sizes)) in geometries.iter().zip(&infos) {
            let bytes = sizes.structure_size.next_multiple_of(AS_ALIGNMENT);
            let buffer = gpu.buffer(bytes, AS_USAGE, Usage::Device)?;
            let s = structure(gpu, buffer, bytes, AS_BOTTOM_LEVEL)?;
            let info = AccelerationStructureBuildGeometryInfo {
                dst: s.handle,
                scratch: self.scratch.address() + offset,
                ..*info
            };
            let range = AccelerationStructureBuildRangeInfo { primitive_count: *n, ..Default::default() };
            let ranges = [&range as *const AccelerationStructureBuildRangeInfo];
            let cmd = gpu.cmd()?;
            let a = gpu.device.accel.as_ref().expect("checked in new");
            // SAFETY: the geometry points at live mesh buffers; the scratch range is this build's alone.
            unsafe { (a.vkCmdBuildAccelerationStructuresKHR)(cmd, 1, &info, ranges.as_ptr()) };
            offset += sizes.build_scratch_size.next_multiple_of(align);
            fresh.push((*i, s, *still, bytes));
        }
        gpu.barrier(&[MemoryBarrier2::new(BUILD, BUILT)], &[])?;
        if compacting > 0 {
            fresh = self.compact(gpu, fresh, compacting)?;
        }
        let blas_count = fresh.len();
        let compacted = fresh.iter().filter(|f| f.2).count();
        for (i, s, _, bytes) in fresh {
            self.blas[i] = Some(Blas { s, revision: revisions[i], bytes });
        }
        if blas_count > 0 {
            self.built = None; // new bottom levels: the top level is built anew, not refit
        }
        self.stamp(gpu, 1)?;
        // 2. Top level: one instance per drawn object, its custom index the object's index.
        // Written over last frame's list, saying whether a flag or mask moved: an update may
        // change only the placements, so then the top level is built anew.
        let mut moved = false;
        let mut n = 0;
        for (index, o) in scene.objects.iter().enumerate() {
            let Some(blas) = self.blas.get(o.mesh.index()).and_then(Option::as_ref) else { continue };
            let rows = placement(o, time);
            let mask = casts_traced_shadow(o) as u8 * SHADOW_RAYS;
            let mut instance =
                AccelerationStructureInstance::new([rows[0], rows[1], rows[2]], index as u32, mask, blas.s.address);
            instance.offset_and_flags = cuts.word(o);
            match self.instances.get_mut(n) {
                Some(slot) => {
                    moved |= (slot.index_and_mask, slot.offset_and_flags)
                        != (instance.index_and_mask, instance.offset_and_flags);
                    *slot = instance;
                }
                None => self.instances.push(instance),
            }
            n += 1;
        }
        self.instances.truncate(n);
        if moved {
            self.built = None;
        }
        let written = ring.write(gpu, super::as_bytes(&self.instances), 16)?;
        let update = refit && self.built == Some(n) && self.tlas.is_some();
        let geometry = AccelerationStructureGeometry::instances(written.address);
        let flags = BUILD_PREFER_FAST_BUILD | BUILD_ALLOW_UPDATE;
        let info = AccelerationStructureBuildGeometryInfo::new(AS_TOP_LEVEL, flags, &geometry);
        let sizes = sizes_of(gpu, &info, n as u32);
        let scratch_bytes = if update { sizes.update_scratch_size } else { sizes.build_scratch_size };
        self.scratch.at_least(gpu, scratch_bytes.max(1), BUFFER_STORAGE)?;
        let grew = self.tlas_pool.at_least(gpu, sizes.structure_size.max(1), AS_USAGE)?;
        if grew || self.tlas.is_none() {
            // A new buffer: a new structure over all of it, holding nothing to update from.
            if let Some(old) = self.tlas.take() {
                gpu.retire(Kind::Structure, old);
            }
            let pool = self.tlas_pool.buffer.as_ref().expect("made above");
            let info = AccelerationStructureCreateInfo {
                s_type: ST_ACCELERATION_STRUCTURE_CREATE_INFO,
                next: std::ptr::null(),
                create_flags: 0,
                buffer: pool.handle,
                offset: 0,
                size: self.tlas_pool.bytes,
                kind: AS_TOP_LEVEL,
                device_address: 0,
            };
            let (d, a) = (&gpu.device, gpu.device.accel.as_ref().expect("checked in new"));
            // SAFETY: the pool buffer holds `bytes` with structure storage usage.
            self.tlas = Some(d.create(Kind::Structure, "vkCreateAccelerationStructureKHR", |h| unsafe {
                (a.vkCreateAccelerationStructureKHR)(d.handle, &info, std::ptr::null(), h)
            })?);
        }
        let update = update && !grew;
        let tlas = self.tlas.expect("made above");
        let info = AccelerationStructureBuildGeometryInfo {
            mode: if update { MODE_UPDATE } else { MODE_BUILD },
            src: if update { tlas } else { NULL },
            dst: tlas,
            scratch: self.scratch.address(),
            ..info
        };
        // The instances were written by the processor; the build reads them after this barrier.
        // One top level serves every frame in flight: the build also waits for the traces of
        // earlier frames (compute) still reading it, or it would rewrite it under them.
        let before = (STAGE2_HOST | STAGE2_COMPUTE_SHADER, ACCESS2_HOST_WRITE);
        gpu.barrier(&[MemoryBarrier2::new(before, BUILT)], &[])?;
        self.stamp(gpu, 2)?;
        let range = AccelerationStructureBuildRangeInfo { primitive_count: n as u32, ..Default::default() };
        let ranges = [&range as *const AccelerationStructureBuildRangeInfo];
        let cmd = gpu.cmd()?;
        let a = gpu.device.accel.as_ref().expect("checked in new");
        // SAFETY: the instances are in the ring this frame; scratch and destination are sized above.
        unsafe { (a.vkCmdBuildAccelerationStructuresKHR)(cmd, 1, &info, ranges.as_ptr()) };
        gpu.barrier(&[MemoryBarrier2::new(BUILD, BUILT)], &[])?;
        self.stamp(gpu, 3)?;
        self.built = Some(n);
        let bytes = self.blas.iter().flatten().map(|b| b.bytes).sum::<u64>() + self.tlas_pool.bytes;
        let tlas_bytes = sizes.structure_size;
        if !measure {
            return Ok(AccelTimes { instances: n, blas_count, compacted, bytes, tlas_bytes, ..AccelTimes::default() });
        }
        gpu.wait_idle()?;
        let t = gpu.device.query_results(self.timer, 0, 4, true)?.unwrap_or(vec![0; 4]);
        let period = gpu.limits.timestamp_period as f64;
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * period / 1e6;
        Ok(AccelTimes {
            blas_ms: ms(t[0], t[1]),
            tlas_ms: ms(t[2], t[3]),
            instances: n,
            blas_count,
            compacted,
            bytes,
            tlas_bytes,
        })
    }

    /// Copies each still structure into one of its compacted size (waits for the sizes).
    fn compact(
        &mut self,
        gpu: &mut Gpu,
        fresh: Vec<(usize, Structure, bool, u64)>,
        count: u32,
    ) -> Result<Vec<(usize, Structure, bool, u64)>, String> {
        let cmd = gpu.cmd()?;
        let still: Vec<Handle> = fresh.iter().filter(|f| f.2).map(|f| f.1.handle).collect();
        let (d, a) = (&gpu.device, gpu.device.accel.as_ref().expect("checked in new"));
        // SAFETY: the pool has `count` queries; the structures were built before the barrier above.
        unsafe {
            (d.fns.vkCmdResetQueryPool)(cmd, self.sizes, 0, count);
            (a.vkCmdWriteAccelerationStructuresPropertiesKHR)(
                cmd,
                count,
                still.as_ptr(),
                QUERY_ACCELERATION_STRUCTURE_COMPACTED_SIZE,
                self.sizes,
                0,
            )
        };
        gpu.wait_idle()?;
        let sizes =
            gpu.device.query_results(self.sizes, 0, count, true)?.ok_or("the compacted sizes didn't come back")?;
        let mut out = Vec::with_capacity(fresh.len());
        let mut k = 0;
        for (i, s, is_still, bytes) in fresh {
            if !is_still {
                out.push((i, s, false, bytes));
                continue;
            }
            let small_bytes = sizes[k].next_multiple_of(AS_ALIGNMENT).max(AS_ALIGNMENT);
            k += 1;
            if sizes[k - 1] == 0 || small_bytes > bytes {
                // A size no build gives (a misplaced scratch once gave 4e18): keep the full one.
                out.push((i, s, false, bytes));
                continue;
            }
            let buffer = gpu.buffer(small_bytes, AS_USAGE, Usage::Device)?;
            let small = structure(gpu, buffer, small_bytes, AS_BOTTOM_LEVEL)?;
            let copy = CopyAccelerationStructureInfo {
                s_type: ST_COPY_ACCELERATION_STRUCTURE_INFO,
                next: std::ptr::null(),
                src: s.handle,
                dst: small.handle,
                mode: COPY_COMPACT,
            };
            let cmd = gpu.cmd()?;
            let a = gpu.device.accel.as_ref().expect("checked in new");
            // SAFETY: both structures are alive; the source was built and its size read.
            unsafe { (a.vkCmdCopyAccelerationStructureKHR)(cmd, &copy) };
            retire(gpu, s);
            out.push((i, small, true, small_bytes));
        }
        gpu.barrier(&[MemoryBarrier2::new(BUILD, BUILT)], &[])?;
        Ok(out)
    }
}
