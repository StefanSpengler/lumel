//! The scene's meshes in the card's own memory: per mesh a range of vertices
//! (position and normal), one of indices and, with UVs, one of UVs, all cut
//! from a few big buffers (`pool.rs`), so a new mesh makes no Direct3D object;
//! a mesh without UVs reads one shared pair of zeros (stride 0). It follows the
//! scene's mesh revisions: a new shape is uploaded whole, a new pose rewrites
//! the vertices. Poses go through the upload ring (`ring.rs`), every frame; new
//! shapes too when they fit in what the frame's part has left, else through one
//! staging buffer of their own (released when the copy is done), so a scene's
//! load doesn't size the ring for good.
//!
//! After the copy every range stays readable as vertices, indices and by
//! the ray tracing builds (`accel.rs` reads positions and indices).

use super::as_bytes;
use super::frames::Frames;
use super::pool::{slot, Pool, Range};
use super::ring::Ring;
use crate::gpu::instances::{MeshInfo, MeshShape};
use crate::mesh::Mesh;
use crate::scene::Scene;
use crate::sys::d3d12::*;

/// The state the mesh buffers stay in once uploaded.
pub const MESH_STATE: u32 = STATE_VERTEX_AND_CONSTANT_BUFFER | STATE_INDEX_BUFFER | STATE_NON_PIXEL_SHADER_RESOURCE;
/// Bytes per vertex (position, normal) and per UV.
pub const VERTEX_STRIDE: u32 = 24;
pub const UV_STRIDE: u32 = 8;

pub struct GpuMesh {
    pub vertices: Range,
    pub indices: Range,
    pub uvs: Option<Range>,
    pub vertex_count: u32,
    pub index_count: u32,
    pub radius: f32,
    /// A posed mesh's vertices before its last pose, kept while the motion view wants them.
    before: Option<Range>,
    /// The frame ([`Meshes::frame`]) of its last pose, and whether the vertices it
    /// replaced were a pose too (its first pose has none before it).
    posed_at: u64,
    posed: bool,
    posed_before: bool,
}

impl GpuMesh {
    /// Its vertices as they were the frame before frame `frame`.
    pub fn before(&self, frame: u64) -> &Range {
        match &self.before {
            Some(old) if self.posed_at == frame && self.posed_before => old,
            _ => &self.vertices,
        }
    }
}

#[derive(Default)]
pub struct Meshes {
    pub meshes: Vec<Option<GpuMesh>>,
    pub no_uvs: Option<Range>,
    /// Where vertices, indices and UVs live; and the posed vertices kept for the motion view
    /// (apart: a copy between them reads one pool and writes the other).
    pool: Pool,
    befores: Pool,
    id: u64,
    revisions: Vec<[u64; 2]>,
    /// Counts the calls to [`Meshes::sync`]: one a frame.
    pub frame: u64,
    /// A pose first copies the vertices it replaces (the motion view's frame before).
    pub keep_before: bool,
}

impl MeshInfo for Meshes {
    fn count(&self) -> usize {
        self.meshes.len()
    }

    fn shape(&self, i: usize) -> Option<MeshShape> {
        let m = self.meshes[i].as_ref()?;
        Some(MeshShape { index_count: m.index_count, radius: m.radius, uvs: m.uvs.is_some() })
    }
}

/// Copies queued for one sync: their bytes, and (where in them, target range).
#[derive(Default)]
struct Uploads {
    bytes: Vec<u8>,
    copies: Vec<(u64, Range)>,
}

impl Uploads {
    /// Queues the bytes `write` adds to be copied into `target` (16-byte aligned in the staging buffer).
    fn add(&mut self, target: Range, write: impl FnOnce(&mut Vec<u8>)) {
        self.copies.push((self.bytes.len() as u64, target));
        write(&mut self.bytes);
        debug_assert_eq!(self.bytes.len() as u64 - self.copies.last().expect("just pushed").0, target.bytes);
        self.bytes.resize(self.bytes.len().next_multiple_of(16), 0);
    }
}

fn write_vertices(out: &mut Vec<u8>, mesh: &Mesh) {
    out.reserve(mesh.vertices.len() * VERTEX_STRIDE as usize);
    for v in &mesh.vertices {
        out.extend_from_slice(as_bytes(&[v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z]));
    }
}

fn radius(mesh: &Mesh) -> f32 {
    mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max)
}

/// A mesh's bytes: vertices, indices and UVs (none without).
fn sizes(mesh: &Mesh) -> [u64; 3] {
    let uvs = if mesh.has_uvs() { mesh.uvs.len() as u64 * UV_STRIDE as u64 } else { 0 };
    [mesh.vertices.len() as u64 * VERTEX_STRIDE as u64, mesh.triangles.len() as u64 * 12, uvs]
}

impl Meshes {
    /// Brings the card's meshes up to the scene's, recording the copies on
    /// `frames`' list. True if a shape changed, one came or one went.
    pub fn sync(
        &mut self,
        device: &Device,
        (frames, ring): (&mut Frames, &mut Ring),
        scene: &Scene,
    ) -> Result<bool, String> {
        self.frame += 1;
        // Every frame, changed or not: a scene whose meshes stay still must not hold the ranges
        // (and blocks) of the scene before it for good.
        self.pool.reclaim(frames);
        self.befores.reclaim(frames);
        if scene.meshes_id() == self.id {
            return Ok(false);
        }
        let mut fresh: Vec<(usize, [u64; 2])> = Vec::new();
        let mut posed: Vec<usize> = Vec::new();
        let shrunk = scene.meshes().len() < self.meshes.len();
        if shrunk {
            for m in self.meshes.drain(..).flatten() {
                retire((&mut self.pool, &mut self.befores), frames, m);
            }
            self.revisions.clear();
        }
        let mut reshaped = shrunk;
        for (i, (mesh, &revision)) in scene.meshes().iter().zip(scene.revisions()).enumerate() {
            match self.revisions.get(i).copied() {
                Some(old) if old == revision => continue,
                Some(old) if old[0] == revision[0] && self.meshes[i].is_some() => posed.push(i),
                _ => {
                    reshaped = true;
                    if !mesh.triangles.is_empty() {
                        fresh.push((i, revision));
                    } else if let Some(old) = self.meshes.get_mut(i).and_then(Option::take) {
                        retire((&mut self.pool, &mut self.befores), frames, old);
                    }
                }
            }
            if i < self.revisions.len() {
                self.revisions[i] = revision;
            } else {
                self.revisions.push(revision);
            }
        }
        if self.meshes.len() < scene.meshes().len() {
            self.meshes.resize_with(scene.meshes().len(), || None);
        }
        // What the new shapes take in all: a block made for them holds them all.
        let mut need: u64 = fresh.iter().flat_map(|&(i, _)| sizes(&scene.meshes()[i])).map(slot).sum();
        let mut shapes = Uploads { bytes: Vec::with_capacity(need as usize), copies: Vec::new() };
        if self.no_uvs.is_none() {
            need += slot(8);
            let zeros = self.pool.take(device, 8, need)?;
            shapes.add(zeros, |out| out.extend_from_slice(&[0; 8]));
            self.no_uvs = Some(zeros);
        }
        for (i, revision) in fresh {
            let made = self.make(device, &scene.meshes()[i], revision, need, &mut shapes)?;
            if let Some(old) = self.meshes[i].replace(made) {
                retire((&mut self.pool, &mut self.befores), frames, old);
            }
        }
        let mut poses = Uploads::default();
        // (vertices a pose replaces, the range they are kept in)
        let mut keeps: Vec<(Range, Range)> = Vec::new();
        for i in posed {
            let (frame, mesh) = (self.frame, &scene.meshes()[i]);
            let m = self.meshes[i].as_mut().expect("posed meshes exist");
            m.radius = radius(mesh);
            (m.posed_before, m.posed, m.posed_at) = (m.posed, true, frame);
            if self.keep_before {
                let before = match m.before {
                    Some(b) => b,
                    None => *m.before.insert(self.befores.take(device, m.vertices.bytes, 0)?),
                };
                keeps.push((m.vertices, before));
            }
            poses.add(m.vertices, |out| write_vertices(out, mesh));
        }
        self.record(device, (frames, ring), &keeps, [shapes, poses])?;
        self.id = scene.meshes_id();
        Ok(reshaped)
    }

    /// Blocks of card memory held for meshes (a leak test checks they stop growing).
    pub fn blocks(&self) -> usize {
        self.pool.blocks() + self.befores.blocks()
    }

    /// A new shape's ranges, its bytes queued in `up`.
    fn make(
        &mut self,
        device: &Device,
        mesh: &Mesh,
        revision: [u64; 2],
        need: u64,
        up: &mut Uploads,
    ) -> Result<GpuMesh, String> {
        let [v, ix, uv] = sizes(mesh);
        let vertices = self.pool.take(device, v, need)?;
        let indices = self.pool.take(device, ix, need)?;
        let uvs = if uv > 0 { Some(self.pool.take(device, uv, need)?) } else { None };
        up.add(vertices, |out| write_vertices(out, mesh));
        up.add(indices, |out| out.extend_from_slice(as_bytes(&mesh.triangles)));
        if let Some(uvs) = uvs {
            up.add(uvs, |out| out.extend_from_slice(as_bytes(&mesh.uvs)));
        }
        Ok(GpuMesh {
            vertices,
            indices,
            uvs,
            vertex_count: mesh.vertices.len() as u32,
            index_count: mesh.triangles.len() as u32 * 3,
            radius: radius(mesh),
            before: None,
            posed_at: 0,
            // Already posed (a spawned figure): the vertices its next pose replaces are a pose.
            posed: revision[1] != revision[0],
            posed_before: false,
        })
    }

    /// Records the sync's copies: the kept vertices first, then the new shapes and poses
    /// from the ring or a staging buffer; every block moves state once each way.
    fn record(
        &mut self,
        device: &Device,
        (frames, ring): (&mut Frames, &mut Ring),
        keeps: &[(Range, Range)],
        uploads: [Uploads; 2],
    ) -> Result<(), String> {
        let mut barriers = Vec::new();
        if !keeps.is_empty() {
            self.pool.to(STATE_COPY_SOURCE, &mut barriers);
            self.befores.to(STATE_COPY_DEST, &mut barriers);
            frames.list.barriers(&barriers);
            barriers.clear();
            for (from, to) in keeps {
                let ((target, at), (source, from_at)) = (self.befores.at(to), self.pool.at(from));
                frames.list.copy_buffer(target, at, source, from_at, from.bytes);
            }
            self.befores.to(MESH_STATE, &mut barriers);
        }
        if uploads.iter().any(|u| !u.copies.is_empty()) {
            self.pool.to(STATE_COPY_DEST, &mut barriers);
            frames.list.barriers(&barriers);
            barriers.clear();
            let [shapes, poses] = uploads;
            let own = !ring.fits(shapes.bytes.len() as u64);
            for (up, own) in [(shapes, own), (poses, false)] {
                if up.copies.is_empty() {
                    continue;
                }
                let staging = if own { Some(upload_buffer(device, &up.bytes)?) } else { None };
                let (source, base) = match &staging {
                    Some(s) => (s, 0),
                    None => {
                        let base = ring.write(device, frames, &up.bytes, 16)?.offset;
                        (ring.buffer(), base)
                    }
                };
                for (offset, target) in &up.copies {
                    let (to, at) = self.pool.at(target);
                    frames.list.copy_buffer(to, at, source, base + offset, target.bytes);
                }
                if let Some(s) = staging {
                    frames.retire(s.0);
                }
            }
        }
        self.pool.to(MESH_STATE, &mut barriers);
        frames.list.barriers(&barriers);
        Ok(())
    }
}

/// A buffer in upload memory holding `bytes`, for one sync's copies.
fn upload_buffer(device: &Device, bytes: &[u8]) -> Result<Resource, String> {
    let staging =
        device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(bytes.len() as u64, 0), STATE_GENERIC_READ, None)?;
    let data = staging.map(false)?;
    // SAFETY: the mapped buffer holds `bytes.len()` bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
    Ok(staging)
}

/// Hands a gone mesh's ranges back to the pools they came from.
fn retire((pool, befores): (&mut Pool, &mut Pool), frames: &Frames, m: GpuMesh) {
    for r in [Some(m.vertices), Some(m.indices), m.uvs].into_iter().flatten() {
        pool.give(frames, r);
    }
    if let Some(b) = m.before {
        befores.give(frames, b);
    }
}

pub fn transition(r: &Resource, before: u32, after: u32) -> Barrier {
    Barrier { kind: BARRIER_TRANSITION, flags: 0, resource: r.raw(), subresource: ALL_SUBRESOURCES, before, after }
}
