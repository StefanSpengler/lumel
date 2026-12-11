//! Ray tracing acceleration structures (DXR, built with the device and the
//! command list alone, no shaders): one bottom-level structure (BLAS) per
//! mesh, `PREFER_FAST_TRACE`, compacted once built if the mesh is a still
//! shape. A posed mesh is built updatable and kept: each new pose refits it
//! in place (`PERFORM_UPDATE`, a fraction of a build, no new buffer), and every
//! `REBUILD_EVERY`th pose of a mesh builds it whole again in the same buffer,
//! so the tree's quality, which a refit only keeps from the pose it was
//! built in, comes back (the count is of poses, never of time, and staggered
//! by mesh index). Refits and builds share one batch, a barrier before it
//! (an earlier frame may still trace what is updated in place) and one after.
//! Measured on scenes/anim-crowd.scene at 1080p: a frame went from about 155
//! ms to 10 ms, the shadow pass from 11 ms to 0.46 ms.
//!
//! One top-level structure (TLAS) covers the scene's objects, built again
//! every frame from the instance list (or refit, when only placements
//! moved), each instance's ID the object's index, so a hit reads its row of
//! the material table (t40) directly.
//!
//! Memory: build scratch is one pooled buffer, grown by doubling, shared by
//! a batch of builds at separate 256-byte-aligned offsets; the TLAS buffer
//! grows the same way. A replaced structure, a structure of a mesh that
//! went, and an outgrown buffer are retired (released once the card is past
//! them), never dropped while a frame might trace them.
//!
//! What a Vulkan backend would reuse: the plan here (which meshes need a
//! build, which can compact, the instance list with object IDs, the scratch
//! sizing) is the same for `VK_KHR_acceleration_structure`; only the calls differ.

use super::frames::Frames;
use super::meshes::Meshes;
use super::ring::Ring;
use super::D3d12Renderer;
use crate::gpu::constants::placement;
use crate::scene::Scene;
use crate::sys::com::Com;
use crate::sys::d3d12::rt::{self, BuildDesc, Inputs, InstanceDesc, List4, TrianglesDesc};
use crate::sys::d3d12::*;
use crate::sys::dxgi::{FORMAT_R32G32B32_FLOAT, FORMAT_R32_UINT};

/// The state a structure's buffer lives in, and its flags.
const AS_STATE: u32 = STATE_RAYTRACING_ACCELERATION_STRUCTURE;
const UAV: u32 = RESOURCE_ALLOW_UNORDERED_ACCESS;

struct Blas {
    buffer: Resource,
    /// The mesh's (shape, vertices) revision it was built from (`Scene::revisions`, unique numbers).
    revision: [u64; 2],
    bytes: u64,
    /// Built with `ALLOW_UPDATE` (a posed mesh): a new pose refits it instead of building anew.
    updatable: bool,
    /// Poses taken up since it was made; every `REBUILD_EVERY`th is a full build.
    poses: u32,
}

/// What a bottom-level structure needs this call.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fresh,
    Update,
    Rebuild,
}

/// Poses between full builds of a posed mesh's structure. A refit keeps the tree's shape from the
/// pose it was built in, so traversal slows as limbs move away from it; a full build resets that.
/// Counted in poses, never in time, so the same run rebuilds on the same frames.
const REBUILD_EVERY: u32 = 32;

/// A still mesh: best trace, compacted. A posed one: best trace too, and updatable.
fn blas_flags(still: bool) -> u32 {
    rt::PREFER_FAST_TRACE | if still { rt::ALLOW_COMPACTION } else { rt::ALLOW_UPDATE }
}

/// A buffer that grows by doubling; the old one retires.
#[derive(Default)]
struct Pool {
    buffer: Option<Resource>,
    bytes: u64,
}

impl Pool {
    fn at_least(&mut self, device: &Device, frames: &mut Frames, bytes: u64, state: u32) -> Result<u64, String> {
        if self.bytes < bytes {
            let size = bytes.next_power_of_two().max(1 << 16);
            let fresh = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(size, UAV), state, None)?;
            if let Some(old) = self.buffer.replace(fresh) {
                frames.retire(old.0);
            }
            self.bytes = size;
        }
        Ok(self.buffer.as_ref().expect("made above").address())
    }
}

/// What a build of the structures cost on the card.
#[derive(Clone, Copy, Debug, Default)]
pub struct AccelTimes {
    /// Bottom-level builds (and compaction copies) this call, milliseconds; 0 when none were needed.
    pub blas_ms: f64,
    pub tlas_ms: f64,
    pub instances: usize,
    /// Bottom-level structures built this call, and how many of them were compacted.
    pub blas_count: usize,
    pub compacted: usize,
    /// Bytes of every bottom-level structure alive and of the top-level buffer.
    pub bytes: u64,
    /// Bytes the top level itself takes (its buffer is rounded up to a power of two).
    pub tlas_bytes: u64,
}

/// The acceleration structures on the card.
pub struct Accel {
    device5: Com,
    blas: Vec<Option<Blas>>,
    tlas: Pool,
    scratch: Pool,
    /// The compacted sizes come back through these (8 bytes per build).
    sizes: Pool,
    sizes_back: Option<(Resource, u64)>,
    timer: (QueryHeap, Resource),
    /// The instance list (kept, so a frame allocates nothing).
    instances: Vec<InstanceDesc>,
    /// The last top-level build's instance count, for a refit.
    built: Option<usize>,
    refit_last: bool,
    /// Posed meshes' structures refit in place, and built whole again in place, so far.
    posed: (u64, u64),
}

impl Accel {
    /// How many posed structures were refit and how many rebuilt in place so far.
    pub fn posed_builds(&self) -> (u64, u64) {
        self.posed
    }

    pub fn new(device: &Device) -> Result<Accel, String> {
        let device5 = device.com.query(&IID_DEVICE5)?;
        let timer = (
            device.query_heap(QUERY_HEAP_TIMESTAMP, 4)?,
            device.resource(HEAP_READBACK, &ResourceDesc::buffer(32, 0), STATE_COPY_DEST, None)?,
        );
        Ok(Accel {
            device5,
            blas: Vec::new(),
            tlas: Pool::default(),
            scratch: Pool::default(),
            sizes: Pool::default(),
            sizes_back: None,
            timer,
            instances: Vec::new(),
            built: None,
            refit_last: false,
            posed: (0, 0),
        })
    }

    /// Structures alive: bottom-level ones and the top-level one.
    pub fn count(&self) -> usize {
        self.blas.iter().flatten().count() + self.tlas.buffer.is_some() as usize
    }

    /// The top-level structure's address (for a shader view), once built.
    pub fn tlas(&self) -> Option<u64> {
        self.tlas.buffer.as_ref().map(Resource::address)
    }
}

fn triangles(m: &super::meshes::GpuMesh) -> TrianglesDesc {
    TrianglesDesc {
        kind: 0,
        flags: rt::GEOMETRY_OPAQUE,
        transform: 0,
        index_format: FORMAT_R32_UINT,
        vertex_format: FORMAT_R32G32B32_FLOAT,
        index_count: m.index_count,
        vertex_count: m.vertex_count,
        indices: m.indices.address,
        vertices: m.vertices.address,
        vertex_stride: super::meshes::VERTEX_STRIDE as u64,
    }
}

/// The instance mask bit the sun's shadow rays look for (`ray_shadows.hlsl`).
pub const SHADOW_RAYS: u8 = 1;

/// True when `object` blocks the sun's rays: only objects with a full shadow. One that casts
/// none is skipped, and so is a see-through one's lighter shadow (a hit is all or nothing);
/// both stay in the structure, so the instance count holds still for a refit.
pub fn casts_traced_shadow(object: &crate::scene::Object) -> bool {
    object.shadow_cells() == crate::scene::SHADOW_CELLS
}

fn uav_barrier() -> Barrier {
    // A UAV barrier on no resource: every structure build before finishes before any after.
    Barrier { kind: BARRIER_UAV, flags: 0, resource: std::ptr::null_mut(), subresource: 0, before: 0, after: 0 }
}

impl D3d12Renderer {
    /// True when the card can build ray tracing structures (DXR).
    pub fn can_trace(&self) -> bool {
        self.features.raytracing_tier >= 10
    }

    /// Builds what changed of `scene`'s structures at `time`: a BLAS for each
    /// new or reposed mesh (compacting the still ones), then the TLAS, rebuilt
    /// (or, with `refit`, updated in place when the object count is the same).
    /// Waits for the card and returns what it cost. An error on a card without DXR.
    pub fn build_accel(&mut self, scene: &Scene, time: f32, refit: bool) -> Result<AccelTimes, String> {
        if !self.can_trace() {
            return Err(format!(
                "{} has no hardware ray tracing (DXR tier {})",
                self.adapter(),
                self.features.raytracing_tier
            ));
        }
        self.frames.begin(&self.device)?;
        self.list_state();
        self.ring.begin(self.frames.slot);
        self.descriptors.begin(self.frames.slot);
        if self.meshes.sync(&self.device, (&mut self.frames, &mut self.ring), scene)? {
            // New shapes: the batches the next frame draws are planned anew.
            self.instances = crate::gpu::instances::Instances::default();
        }
        self.structures(scene, time, refit)
    }

    /// Records both levels' builds on the open list (meshes already synced), the
    /// instances placed on the CPU at `time`; waits for the card and reads the build times.
    fn structures(&mut self, scene: &Scene, time: f32, refit: bool) -> Result<AccelTimes, String> {
        let mut accel = self.accel_made()?;
        let into = (&mut self.frames, &mut self.ring, &self.meshes);
        let result = accel.build(&self.device, into, scene, (time, refit));
        self.accel = Some(accel);
        result
    }

    /// Records this frame's bottom-level builds (meshes already synced); the top
    /// level follows once the object rows are on the card (`accel_card.rs`).
    pub(super) fn bottom_structures(&mut self, scene: &Scene) -> Result<(), String> {
        let mut accel = self.accel_made()?;
        let result = accel.bottom(&self.device, (&mut self.frames, &self.meshes), scene);
        self.accel = Some(accel);
        result.map(|_| ())
    }

    /// Posed structures refit and rebuilt in place so far (`None` before any structure).
    pub fn posed_builds(&self) -> Option<(u64, u64)> {
        self.accel.as_ref().map(Accel::posed_builds)
    }

    /// Whether the last frame's top level was refit rather than built (`None` before one).
    pub fn top_refit_last(&self) -> Option<bool> {
        self.accel.as_ref().map(Accel::refit_last)
    }

    /// The structures, taken out to build into (put back by the caller).
    fn accel_made(&mut self) -> Result<Accel, String> {
        match self.accel.take() {
            Some(a) => Ok(a),
            None => Accel::new(&self.device),
        }
    }
}

impl Accel {
    fn build(
        &mut self,
        device: &Device,
        (frames, ring, meshes): (&mut Frames, &mut Ring, &Meshes),
        scene: &Scene,
        (time, refit): (f32, bool),
    ) -> Result<AccelTimes, String> {
        let built = self.bottom(device, (frames, meshes), scene)?;
        // One instance per drawn object, its ID the object's index.
        self.instances.clear();
        for (index, o) in scene.objects.iter().enumerate() {
            let Some(blas) = self.blas.get(o.mesh.index()).and_then(Option::as_ref) else { continue };
            let rows = placement(o, time);
            let mask = casts_traced_shadow(o) as u8 * SHADOW_RAYS;
            let blas = blas.buffer.address();
            self.instances.push(InstanceDesc::new([rows[0], rows[1], rows[2]], index as u32, mask, blas));
        }
        let n = self.instances.len();
        let written = ring.write(device, frames, super::as_bytes(&self.instances), 16)?;
        self.top(device, frames, (written.address, n), (refit, true), built)
    }

    /// The bottom level of `scene`: a structure for every mesh missing one (or whose
    /// mesh changed), compacted if still. Says how many were built and compacted.
    pub(super) fn bottom(
        &mut self,
        device: &Device,
        (frames, meshes): (&mut Frames, &Meshes),
        scene: &Scene,
    ) -> Result<(usize, usize), String> {
        let list4 = List4::of(&frames.list)?;
        // A structure is kept while its mesh's revision is the same: revisions are unique
        // across scenes, so a pose rebuilds only the posed mesh and a scene switch the rest.
        let revisions = scene.revisions();
        let mut retired = false;
        // Posed meshes whose structure is kept and brought up to the new pose.
        let mut reposed: Vec<usize> = Vec::new();
        for (i, b) in self.blas.iter_mut().enumerate() {
            let current = revisions.get(i).copied().filter(|_| meshes.meshes.get(i).is_some_and(Option::is_some));
            let Some(old) = b.as_ref().filter(|b| Some(b.revision) != current) else { continue };
            // Same shape, new vertices, built updatable: the structure stays (same size, same address).
            if old.updatable && current.is_some_and(|c| c[0] == old.revision[0]) {
                reposed.push(i);
            } else {
                frames.retire(b.take().expect("checked above").buffer.0);
                retired = true;
            }
        }
        for b in self.blas.drain(meshes.meshes.len().min(self.blas.len())..).flatten() {
            frames.retire(b.buffer.0);
            retired = true;
        }
        if retired {
            // An instance may have pointed at a structure that went: a refit can't follow that.
            self.built = None;
        }
        self.blas.resize_with(meshes.meshes.len(), || None);
        // 1. Bottom level: every mesh whose structure is missing (or went above), in one batch.
        let mut builds: Vec<(usize, TrianglesDesc, rt::Prebuild, bool)> = Vec::new();
        let mut modes: Vec<Mode> = Vec::new();
        for (i, m) in meshes.meshes.iter().enumerate() {
            let Some(m) = m else { continue };
            let mode = match &mut self.blas[i] {
                None => Mode::Fresh,
                Some(b) if reposed.binary_search(&i).is_ok() => {
                    // Refit while the pose is near the one built from; a full build in the same
                    // buffer every `REBUILD_EVERY` poses (staggered by mesh, so they don't land together).
                    b.poses += 1;
                    if (b.poses + i as u32) % REBUILD_EVERY == 0 {
                        Mode::Rebuild
                    } else {
                        Mode::Update
                    }
                }
                Some(_) => continue,
            };
            // A posed mesh changes again soon: no compaction, but updatable.
            let still = revisions[i][0] == revisions[i][1];
            let geometry = triangles(m);
            let inputs = Inputs {
                kind: rt::BOTTOM_LEVEL,
                flags: blas_flags(still) | if mode == Mode::Update { rt::PERFORM_UPDATE } else { 0 },
                count: 1,
                layout: 0,
                descs: &geometry as *const _ as u64,
            };
            let mut pre = rt::prebuild(&self.device5, &inputs);
            if mode == Mode::Update {
                pre.scratch_bytes = pre.update_scratch_bytes;
            }
            builds.push((i, geometry, pre, still));
            modes.push(mode);
        }
        let align = |b: u64| b.next_multiple_of(rt::ALIGNMENT);
        let scratch_need: u64 = builds.iter().map(|b| align(b.2.scratch_bytes)).sum();
        let scratch = self.scratch.at_least(device, frames, scratch_need.max(1), STATE_UNORDERED_ACCESS)?;
        let sizes = self.sizes.at_least(device, frames, (builds.len() as u64 * 8).max(8), STATE_UNORDERED_ACCESS)?;
        frames.list.end_query(&self.timer.0, QUERY_TIMESTAMP, 0);
        if modes.iter().any(|m| *m != Mode::Fresh) {
            // An earlier frame's list may still trace a structure about to be updated in place,
            // and still use the shared scratch: nothing orders them without this.
            frames.list.barriers(&[uav_barrier()]);
        }
        self.posed.0 += modes.iter().filter(|m| **m == Mode::Update).count() as u64;
        self.posed.1 += modes.iter().filter(|m| **m == Mode::Rebuild).count() as u64;
        let mut offset = 0;
        let mut fresh: Vec<(usize, Resource, bool, u64)> = Vec::with_capacity(builds.len());
        for (k, (i, geometry, pre, still)) in builds.iter().enumerate() {
            let mode = modes[k];
            let buffer = match &self.blas[*i] {
                // Refit or rebuilt where it is: the same size, so the same buffer and address.
                Some(b) => b.buffer.clone(),
                None => {
                    let b = device.resource(
                        HEAP_DEFAULT,
                        &ResourceDesc::buffer(align(pre.result_bytes), UAV),
                        AS_STATE,
                        None,
                    )?;
                    // Also held until the card is past this list: should a later step fail, the
                    // recorded build still has its buffer when the list is sent.
                    frames.retire(b.0.clone());
                    b
                }
            };
            let update = mode == Mode::Update;
            let flags = blas_flags(*still) | if update { rt::PERFORM_UPDATE } else { 0 };
            let inputs =
                Inputs { kind: rt::BOTTOM_LEVEL, flags, count: 1, layout: 0, descs: geometry as *const _ as u64 };
            let source = if update { buffer.address() } else { 0 };
            let desc = BuildDesc { dest: buffer.address(), inputs, source, scratch: scratch + offset };
            list4.build(&desc, still.then_some(sizes + k as u64 * 8));
            offset += align(pre.scratch_bytes);
            fresh.push((*i, buffer, *still, align(pre.result_bytes)));
        }
        frames.list.barriers(&[uav_barrier()]);
        // The compacted sizes, read back after the builds.
        let compacting = fresh.iter().any(|f| f.2);
        if compacting {
            if self.sizes_back.as_ref().map_or(0, |b| b.1) < self.sizes.bytes {
                let bytes = self.sizes.bytes;
                let b = device.resource(HEAP_READBACK, &ResourceDesc::buffer(bytes, 0), STATE_COPY_DEST, None)?;
                if let Some(old) = self.sizes_back.replace((b, bytes)) {
                    frames.retire(old.0 .0);
                }
            }
            let back = self.sizes_back.as_ref().expect("made above").0.clone();
            let sizes_buffer = self.sizes.buffer.as_ref().expect("made above");
            let to_copy = super::meshes::transition(sizes_buffer, STATE_UNORDERED_ACCESS, STATE_COPY_SOURCE);
            frames.list.barriers(&[to_copy]);
            frames.list.copy_buffer(&back, 0, sizes_buffer, 0, fresh.len() as u64 * 8);
            let back_to_uav = super::meshes::transition(sizes_buffer, STATE_COPY_SOURCE, STATE_UNORDERED_ACCESS);
            frames.list.barriers(&[back_to_uav]);
            frames.wait_idle(device)?;
            frames.open(device)?;
            // 1b. Compaction: each still structure copied into one of its compacted size.
            let data = back.map(true)?;
            let mut compacted = Vec::with_capacity(fresh.len());
            for (k, (i, buffer, still, full)) in fresh.drain(..).enumerate() {
                if !still {
                    compacted.push((i, buffer, false, full));
                    continue;
                }
                let bytes = align(unsafe { *data.cast::<u64>().add(k) });
                let small = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes, UAV), AS_STATE, None)?;
                frames.retire(small.0.clone());
                list4.compact(small.address(), buffer.address());
                frames.retire(buffer.0);
                compacted.push((i, small, true, bytes));
            }
            back.unmap();
            fresh = compacted;
            frames.list.barriers(&[uav_barrier()]);
        }
        let blas_count = fresh.len();
        let compacted = fresh.iter().filter(|f| f.2).count();
        let mut new = false;
        for (i, buffer, still, bytes) in fresh {
            match &mut self.blas[i] {
                Some(b) => b.revision = revisions[i],
                slot => {
                    *slot = Some(Blas { buffer, revision: revisions[i], bytes, updatable: !still, poses: 0 });
                    new = true;
                }
            }
        }
        if new {
            // New bottom-level structures: the top level is built anew, not refit. (A refit one
            // keeps its address, and the top level's refit takes up its new bounds.)
            self.built = None;
        }
        frames.list.end_query(&self.timer.0, QUERY_TIMESTAMP, 1);
        Ok((blas_count, compacted))
    }

    /// The next top level is built anew, not refit: an update may change placements and masks,
    /// never which structure an instance points at or whether it is active (DXR's rule).
    pub(super) fn rebuild_top(&mut self) {
        self.built = None;
    }

    /// Whether the last top level was refit (updated in place) rather than built.
    pub fn refit_last(&self) -> bool {
        self.refit_last
    }

    /// The bottom-level structure of mesh `index`, by address (0: none, the instance is inactive).
    pub(super) fn blas_address(&self, index: usize) -> u64 {
        self.blas.get(index).and_then(Option::as_ref).map_or(0, |b| b.buffer.address())
    }

    /// The top level over the `n` instance descriptions at `descs` (built, or with
    /// `refit` updated in place when the count is the same); with `measure`, waits for
    /// the card and reads both levels' build times.
    pub(super) fn top(
        &mut self,
        device: &Device,
        frames: &mut Frames,
        (descs, n): (u64, usize),
        (refit, measure): (bool, bool),
        (blas_count, compacted): (usize, usize),
    ) -> Result<AccelTimes, String> {
        let list4 = List4::of(&frames.list)?;
        let update = refit && self.built == Some(n);
        // Fast build: the top level takes 186 bytes an object instead of 346 (9.3 MB instead of
        // 17.3 at 50k objects, so a 16 MiB buffer instead of 32); the traced shadow pass measured
        // no slower (median 1.12 ms against 1.38 at 50k, ranges overlapping).
        let flags = rt::PREFER_FAST_BUILD | rt::ALLOW_UPDATE | if update { rt::PERFORM_UPDATE } else { 0 };
        let inputs = Inputs { kind: rt::TOP_LEVEL, flags, count: n as u32, layout: 0, descs };
        let pre = rt::prebuild(&self.device5, &inputs);
        let scratch_bytes = if update { pre.update_scratch_bytes } else { pre.scratch_bytes };
        let scratch = self.scratch.at_least(device, frames, scratch_bytes.max(1), STATE_UNORDERED_ACCESS)?;
        let had = self.tlas.bytes;
        let dest = self.tlas.at_least(device, frames, pre.result_bytes.max(1), AS_STATE)?;
        // A new buffer holds nothing to update from.
        let update = update && self.tlas.bytes == had;
        let inputs = Inputs { flags: flags & !(if update { 0 } else { rt::PERFORM_UPDATE }), ..inputs };
        let source = if update { dest } else { 0 };
        self.refit_last = update;
        let list = &frames.list;
        list.end_query(&self.timer.0, QUERY_TIMESTAMP, 2);
        list4.build(&BuildDesc { dest, inputs, source, scratch }, None);
        list.barriers(&[uav_barrier()]);
        list.end_query(&self.timer.0, QUERY_TIMESTAMP, 3);
        self.built = Some(n);
        let bytes = self.blas.iter().flatten().map(|b| b.bytes).sum::<u64>() + self.tlas.bytes;
        if !measure {
            // In a frame: the trace after it reads the structure; nothing waits.
            let tlas_bytes = pre.result_bytes;
            return Ok(AccelTimes { instances: n, blas_count, compacted, bytes, tlas_bytes, ..AccelTimes::default() });
        }
        list.resolve_queries(&self.timer.0, QUERY_TIMESTAMP, 0, 4, &self.timer.1, 0);
        frames.wait_idle(device)?;
        let ticks = self.timer.1.map(true)?;
        let t: [u64; 4] = unsafe { *ticks.cast::<[u64; 4]>() };
        self.timer.1.unmap();
        let frequency = frames.queue.timestamp_frequency().max(1) as f64;
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * 1000.0 / frequency;
        let (blas_ms, tlas_ms) = (ms(t[0], t[1]), ms(t[2], t[3]));
        Ok(AccelTimes { blas_ms, tlas_ms, instances: n, blas_count, compacted, bytes, tlas_bytes: pre.result_bytes })
    }
}
