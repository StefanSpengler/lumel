//! The scene's meshes in the card's own memory: per mesh a vertex buffer
//! (position and normal), an index buffer and, with UVs, a UV stream; a mesh
//! without UVs reads one shared pair of zeros (stride 0), as on Direct3D 11
//! (`gpu::meshes`). Uploaded once through a staging buffer the card copies
//! from (released when the copy is done), following the scene's mesh
//! revisions: a new shape is uploaded whole, a new pose rewrites the vertices.
//!
//! After the copy every buffer stays readable as vertices, indices and by
//! the ray tracing builds (`accel.rs` reads positions and indices).

use super::frames::Frames;
use crate::gpu::instances::{MeshInfo, MeshShape};
use crate::mesh::Mesh;
use crate::scene::Scene;
use crate::sys::d3d12::*;

/// The state a mesh buffer stays in once uploaded.
pub const MESH_STATE: u32 = STATE_VERTEX_AND_CONSTANT_BUFFER | STATE_INDEX_BUFFER | STATE_NON_PIXEL_SHADER_RESOURCE;
/// Bytes per vertex (position, normal) and per UV.
pub const VERTEX_STRIDE: u32 = 24;
pub const UV_STRIDE: u32 = 8;

pub struct Buffer {
    pub resource: Resource,
    pub address: u64,
    pub bytes: u64,
}

pub struct GpuMesh {
    pub vertices: Buffer,
    pub indices: Buffer,
    pub uvs: Option<Buffer>,
    pub vertex_count: u32,
    pub index_count: u32,
    pub radius: f32,
}

#[derive(Default)]
pub struct Meshes {
    pub meshes: Vec<Option<GpuMesh>>,
    pub no_uvs: Option<Buffer>,
    id: u64,
    revisions: Vec<[u64; 2]>,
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

/// Copies queued for one sync: (staging offset, target, bytes).
struct Uploads {
    bytes: Vec<u8>,
    copies: Vec<(u64, Resource, u64)>,
}

impl Uploads {
    /// Queues `data` to be copied into `target` (16-byte aligned in the staging buffer).
    fn add(&mut self, target: &Resource, data: &[u8]) {
        self.copies.push((self.bytes.len() as u64, target.clone(), data.len() as u64));
        self.bytes.extend_from_slice(data);
        self.bytes.resize(self.bytes.len().next_multiple_of(16), 0);
    }
}

fn vertex_bytes(mesh: &Mesh) -> Vec<u8> {
    (mesh.vertices.iter())
        .flat_map(|v| [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z])
        .flat_map(f32::to_le_bytes)
        .collect()
}

fn radius(mesh: &Mesh) -> f32 {
    mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max)
}

/// A buffer in the card's memory, `bytes` long, waiting for a copy.
fn buffer(device: &Device, bytes: usize) -> Result<Buffer, String> {
    let resource = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes as u64, 0), STATE_COPY_DEST, None)?;
    Ok(Buffer { address: resource.address(), resource, bytes: bytes as u64 })
}

impl Meshes {
    /// Brings the card's meshes up to the scene's, recording the copies on
    /// `frames`' list. True if a shape changed, one came or one went.
    pub fn sync(&mut self, device: &Device, frames: &mut Frames, scene: &Scene) -> Result<bool, String> {
        if scene.meshes_id() == self.id {
            return Ok(false);
        }
        let mut fresh: Vec<Fresh> = Vec::new();
        let mut posed: Vec<(usize, Vec<u8>)> = Vec::new();
        let shrunk = scene.meshes().len() < self.meshes.len();
        if shrunk {
            for m in self.meshes.drain(..).flatten() {
                retire(frames, m);
            }
            self.revisions.clear();
        }
        let mut reshaped = shrunk;
        for (i, (mesh, &revision)) in scene.meshes().iter().zip(scene.revisions()).enumerate() {
            match self.revisions.get(i).copied() {
                Some(old) if old == revision => continue,
                Some(old) if old[0] == revision[0] && self.meshes[i].is_some() => {
                    posed.push((i, vertex_bytes(mesh)));
                }
                _ => {
                    reshaped = true;
                    fresh.push(upload(device, i, mesh)?);
                }
            }
            if i < self.revisions.len() {
                self.revisions[i] = revision;
            } else {
                self.revisions.push(revision);
            }
        }
        if self.no_uvs.is_none() {
            // Upload memory, written once: the card reads its zeros where they are.
            let zeros = device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(8, 0), STATE_GENERIC_READ, None)?;
            unsafe { std::ptr::write_bytes(zeros.map(false)?, 0, 8) };
            self.no_uvs = Some(Buffer { address: zeros.address(), resource: zeros, bytes: 8 });
        }
        // One staging buffer for every copy of this sync.
        let mut up = Uploads { bytes: Vec::new(), copies: Vec::new() };
        let mut barriers = Vec::new();
        for (i, mesh, v, ix, uv) in fresh {
            if i < self.meshes.len() {
                if let Some(old) = std::mem::replace(&mut self.meshes[i], mesh) {
                    retire(frames, old);
                }
            } else {
                self.meshes.resize_with(i, || None);
                self.meshes.push(mesh);
            }
            let Some(m) = &self.meshes[i] else { continue };
            let targets = [(v, &m.vertices), (ix, &m.indices)].into_iter().chain(m.uvs.as_ref().map(|u| (uv, u)));
            for (data, target) in targets {
                up.add(&target.resource, &data);
            }
        }
        for (i, v) in posed {
            let m = self.meshes[i].as_ref().expect("posed meshes exist");
            barriers.push(transition(&m.vertices.resource, MESH_STATE, STATE_COPY_DEST));
            up.add(&m.vertices.resource, &v);
        }
        frames.list.barriers(&barriers);
        if !up.copies.is_empty() {
            let staging = device.resource(
                HEAP_UPLOAD,
                &ResourceDesc::buffer(up.bytes.len() as u64, 0),
                STATE_GENERIC_READ,
                None,
            )?;
            let data = staging.map(false)?;
            unsafe { std::ptr::copy_nonoverlapping(up.bytes.as_ptr(), data, up.bytes.len()) };
            for (offset, target, bytes) in &up.copies {
                frames.list.copy_buffer(target, 0, &staging, *offset, *bytes);
            }
            let after: Vec<Barrier> = up.copies.iter().map(|c| transition(&c.1, STATE_COPY_DEST, MESH_STATE)).collect();
            frames.list.barriers(&after);
            frames.retire(staging.0);
        }
        self.id = scene.meshes_id();
        Ok(reshaped)
    }
}

fn retire(frames: &mut Frames, m: GpuMesh) {
    frames.retire(m.vertices.resource.0);
    frames.retire(m.indices.resource.0);
    if let Some(u) = m.uvs {
        frames.retire(u.resource.0);
    }
}

pub fn transition(r: &Resource, before: u32, after: u32) -> Barrier {
    Barrier { kind: BARRIER_TRANSITION, flags: 0, resource: r.raw(), subresource: ALL_SUBRESOURCES, before, after }
}

/// A mesh made this sync: its index, its buffers (`None` for an empty
/// mesh), and the bytes of its vertices, indices and UVs, to be copied in.
type Fresh = (usize, Option<GpuMesh>, Vec<u8>, Vec<u8>, Vec<u8>);

/// Mesh `i`'s buffers and their bytes.
fn upload(device: &Device, i: usize, mesh: &Mesh) -> Result<Fresh, String> {
    if mesh.triangles.is_empty() {
        return Ok((i, None, Vec::new(), Vec::new(), Vec::new()));
    }
    let v = vertex_bytes(mesh);
    let ix: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    let uv: Vec<u8> = match mesh.has_uvs() {
        true => mesh.uvs.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(),
        false => Vec::new(),
    };
    let m = GpuMesh {
        vertices: buffer(device, v.len())?,
        indices: buffer(device, ix.len())?,
        uvs: if uv.is_empty() { None } else { Some(buffer(device, uv.len())?) },
        vertex_count: mesh.vertices.len() as u32,
        index_count: mesh.triangles.len() as u32 * 3,
        radius: radius(mesh),
    };
    Ok((i, Some(m), v, ix, uv))
}
