//! The scene's meshes on the graphics card: per mesh a vertex buffer
//! (position and normal), an index buffer and, for a mesh with UVs, a second
//! vertex stream holding them, uploaded once and reused every frame until
//! the scene's mesh list changes (`Scene::meshes_id`). A mesh without UVs
//! reads one shared pair of zeros instead (stride 0), so untextured drawing
//! fetches no more per vertex than before images existed.

use super::pipeline::{SCENE_STRIDE, UV_STRIDE};
use crate::scene::Scene;
use crate::sys::d3d11::*;

pub struct GpuMesh {
    pub vertices: Buffer,
    pub indices: Buffer,
    pub index_count: u32,
    /// The farthest vertex from the mesh's origin, for culling (`cull::object_radius`).
    pub radius: f32,
    /// Its UVs, one pair per vertex; `None` without them (images are then
    /// projected from its sides).
    pub uvs: Option<Buffer>,
}

impl GpuMesh {
    /// Images on it go by its UVs.
    pub fn has_uvs(&self) -> bool {
        self.uvs.is_some()
    }
}

/// `meshes[i]` is the scene's mesh `i`; `None` for an empty mesh.
#[derive(Default)]
pub struct Meshes {
    pub meshes: Vec<Option<GpuMesh>>,
    /// One pair of zeros, the UV stream of every mesh without UVs (read with stride 0).
    pub no_uvs: Option<Buffer>,
    /// The `Scene::meshes_id` uploaded, 0 for none.
    id: u64,
}

impl Meshes {
    /// Uploads the scene's meshes if they aren't on the card yet. A changed
    /// mesh list (a mesh added, or another scene) is uploaded again from
    /// scratch. True if they were uploaded.
    pub fn sync(&mut self, device: &Device, scene: &Scene) -> Result<bool, String> {
        if scene.meshes_id() == self.id {
            return Ok(false);
        }
        if self.no_uvs.is_none() {
            self.no_uvs = Some(immutable(device, &[0; 8], BIND_VERTEX_BUFFER)?);
        }
        self.meshes.clear();
        self.id = 0; // until the upload below has worked
        for mesh in scene.meshes() {
            if mesh.triangles.is_empty() {
                self.meshes.push(None);
                continue;
            }
            let vertices: Vec<u8> = (mesh.vertices.iter())
                .flat_map(|v| [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z])
                .flat_map(f32::to_le_bytes)
                .collect();
            let indices: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
            debug_assert_eq!(vertices.len() as u32, mesh.vertices.len() as u32 * SCENE_STRIDE);
            let uvs = match mesh.has_uvs() {
                true => {
                    let bytes: Vec<u8> = mesh.uvs.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
                    debug_assert_eq!(bytes.len() as u32, mesh.vertices.len() as u32 * UV_STRIDE);
                    Some(immutable(device, &bytes, BIND_VERTEX_BUFFER)?)
                }
                false => None,
            };
            self.meshes.push(Some(GpuMesh {
                vertices: immutable(device, &vertices, BIND_VERTEX_BUFFER)?,
                indices: immutable(device, &indices, BIND_INDEX_BUFFER)?,
                index_count: mesh.triangles.len() as u32 * 3,
                radius: mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max),
                uvs,
            }));
        }
        self.id = scene.meshes_id();
        Ok(true)
    }
}

/// A buffer the card only reads, filled with `bytes`.
fn immutable(device: &Device, bytes: &[u8], bind_flags: u32) -> Result<Buffer, String> {
    let desc = BufferDesc { byte_width: bytes.len() as u32, usage: USAGE_IMMUTABLE, bind_flags, ..Default::default() };
    device.buffer(&desc, Some(bytes))
}
