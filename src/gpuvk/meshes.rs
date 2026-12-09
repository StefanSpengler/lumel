//! The scene's meshes in video memory, as `gpu12/meshes.rs`: per mesh a
//! vertex buffer (position and normal), an index buffer and, with UVs, a UV
//! stream; a mesh without UVs reads one shared pair of zeros (stride 0).
//! Uploaded through one staging buffer per sync (retired once copied),
//! following the scene's mesh revisions: a new shape is uploaded whole, a
//! new pose rewrites the vertices. Every buffer stays readable as vertices,
//! indices and by the ray tracing builds (`accel.rs`).

use super::context::{Buffer, Gpu};
use super::memory::Usage;
use crate::gpu::instances::{MeshInfo, MeshShape};
use crate::mesh::Mesh;
use crate::scene::Scene;
use crate::sys::vulkan::*;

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

/// Who reads mesh buffers after their copy, and how.
pub fn mesh_readers(gpu: &Gpu) -> (u64, u64) {
    let (mut stage, mut access) = (STAGE2_VERTEX_INPUT, ACCESS2_VERTEX_ATTRIBUTE_READ | ACCESS2_INDEX_READ);
    if gpu.ray_tracing {
        stage |= STAGE2_ACCELERATION_STRUCTURE_BUILD;
        access |= ACCESS2_SHADER_READ;
    }
    (stage, access)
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

fn usage(gpu: &Gpu) -> u32 {
    let rt = if gpu.ray_tracing { BUFFER_ACCELERATION_STRUCTURE_INPUT } else { 0 };
    BUFFER_VERTEX | BUFFER_INDEX | BUFFER_TRANSFER_DST | BUFFER_STORAGE | rt
}

fn retire(gpu: &mut Gpu, m: GpuMesh) {
    gpu.retire_buffer(m.vertices);
    gpu.retire_buffer(m.indices);
    if let Some(u) = m.uvs {
        gpu.retire_buffer(u);
    }
}

impl Meshes {
    /// Brings the card's meshes up to the scene's, recording the copies. True if a shape
    /// changed, one came or one went.
    pub fn sync(&mut self, gpu: &mut Gpu, scene: &Scene) -> Result<bool, String> {
        if scene.meshes_id() == self.id {
            return Ok(false);
        }
        let shrunk = scene.meshes().len() < self.meshes.len();
        if shrunk {
            for m in self.meshes.drain(..).flatten() {
                retire(gpu, m);
            }
            self.revisions.clear();
        }
        let mut reshaped = shrunk;
        // (target buffer, bytes) for every copy of this sync.
        let mut copies: Vec<(usize, u8, Vec<u8>)> = Vec::new();
        let mut posed = false;
        for (i, (mesh, &revision)) in scene.meshes().iter().zip(scene.revisions()).enumerate() {
            match self.revisions.get(i).copied() {
                Some(old) if old == revision => continue,
                Some(old) if old[0] == revision[0] && self.meshes.get(i).is_some_and(Option::is_some) => {
                    copies.push((i, 0, vertex_bytes(mesh)));
                    posed = true;
                }
                _ => {
                    reshaped = true;
                    let fresh = upload(gpu, mesh, &mut copies, i)?;
                    if i >= self.meshes.len() {
                        self.meshes.resize_with(i + 1, || None);
                    }
                    if let Some(old) = std::mem::replace(&mut self.meshes[i], fresh) {
                        retire(gpu, old);
                    }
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
            let zeros = gpu.buffer(16, BUFFER_VERTEX, Usage::Upload)?;
            unsafe { std::ptr::write_bytes(zeros.mapped(), 0, 16) };
            self.no_uvs = Some(zeros);
        }
        if !copies.is_empty() {
            let total: usize = copies.iter().map(|c| c.2.len().next_multiple_of(16)).sum();
            let staging = gpu.buffer(total as u64, BUFFER_TRANSFER_SRC, Usage::Upload)?;
            let readers = mesh_readers(gpu);
            if posed {
                // The last frames' reads of the old pose finish before the copy writes over it.
                gpu.barrier(&[MemoryBarrier2::new((readers.0, 0), (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE))], &[])?;
            }
            let cmd = gpu.cmd()?;
            let mut at = 0usize;
            for (i, which, bytes) in &copies {
                let m = self.meshes[*i].as_ref().expect("copied meshes exist");
                let target = match which {
                    0 => &m.vertices,
                    1 => &m.indices,
                    _ => m.uvs.as_ref().expect("UV bytes only for meshes with UVs"),
                };
                // SAFETY: inside the mapped staging buffer.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), staging.mapped().add(at), bytes.len()) };
                let region = BufferCopy { src_offset: at as u64, dst_offset: 0, size: bytes.len() as u64 };
                // SAFETY: both ranges are inside their buffers.
                unsafe { (gpu.device.fns.vkCmdCopyBuffer)(cmd, staging.handle, target.handle, 1, &region) };
                at += bytes.len().next_multiple_of(16);
            }
            gpu.barrier(&[MemoryBarrier2::new((STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE), readers)], &[])?;
            gpu.retire_buffer(staging);
        }
        self.id = scene.meshes_id();
        Ok(reshaped)
    }

    pub fn release(&mut self, gpu: &mut Gpu) {
        for m in self.meshes.drain(..).flatten() {
            retire(gpu, m);
        }
        if let Some(z) = self.no_uvs.take() {
            gpu.retire_buffer(z);
        }
        (self.id, self.revisions) = (0, Vec::new());
    }
}

/// Mesh `mesh`'s buffers (`None` for an empty mesh), its bytes queued in `copies` under index `i`.
fn upload(
    gpu: &mut Gpu,
    mesh: &Mesh,
    copies: &mut Vec<(usize, u8, Vec<u8>)>,
    i: usize,
) -> Result<Option<GpuMesh>, String> {
    if mesh.triangles.is_empty() {
        return Ok(None);
    }
    let v = vertex_bytes(mesh);
    let ix: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    let uv: Vec<u8> = match mesh.has_uvs() {
        true => mesh.uvs.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(),
        false => Vec::new(),
    };
    let u = usage(gpu);
    let vertices = gpu.buffer(v.len() as u64, u, Usage::Device)?;
    let indices = match gpu.buffer(ix.len() as u64, u, Usage::Device) {
        Ok(b) => b,
        Err(e) => {
            gpu.free_buffer(vertices);
            return Err(e);
        }
    };
    let uvs = match uv.is_empty() {
        true => None,
        false => match gpu.buffer(uv.len() as u64, u, Usage::Device) {
            Ok(b) => Some(b),
            Err(e) => {
                gpu.free_buffer(vertices);
                gpu.free_buffer(indices);
                return Err(e);
            }
        },
    };
    let m = GpuMesh {
        vertices,
        indices,
        uvs,
        vertex_count: mesh.vertices.len() as u32,
        index_count: mesh.triangles.len() as u32 * 3,
        radius: radius(mesh),
    };
    copies.push((i, 0, v));
    copies.push((i, 1, ix));
    if !uv.is_empty() {
        copies.push((i, 2, uv));
    }
    Ok(Some(m))
}
