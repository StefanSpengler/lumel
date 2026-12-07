//! The scene's meshes on the graphics card: one vertex and one index buffer
//! per mesh (each vertex: position, normal, UV; zero UVs for a mesh without
//! them), uploaded once and reused every frame until the scene's mesh list
//! changes (`Scene::meshes_id`).

use super::pipeline::SCENE_STRIDE;
use crate::scene::Scene;
use crate::sys::d3d11::*;

pub struct GpuMesh {
    pub vertices: Buffer,
    pub indices: Buffer,
    pub index_count: u32,
    /// The farthest vertex from the mesh's origin, for culling (`cull::object_radius`).
    pub radius: f32,
    /// Images on it go by its UVs (otherwise they are projected from its sides).
    pub has_uvs: bool,
}

/// `meshes[i]` is the scene's mesh `i`; `None` for an empty mesh.
#[derive(Default)]
pub struct Meshes {
    pub meshes: Vec<Option<GpuMesh>>,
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
        self.meshes.clear();
        self.id = 0; // until the upload below has worked
        for mesh in scene.meshes() {
            if mesh.triangles.is_empty() {
                self.meshes.push(None);
                continue;
            }
            let uv = |i: usize| if mesh.has_uvs() { mesh.uvs[i] } else { [0.0; 2] };
            let vertices: Vec<u8> = (mesh.vertices.iter().enumerate())
                .flat_map(|(i, v)| [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z, uv(i)[0], uv(i)[1]])
                .flat_map(f32::to_le_bytes)
                .collect();
            let indices: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
            let vb = BufferDesc {
                byte_width: vertices.len() as u32,
                usage: USAGE_IMMUTABLE,
                bind_flags: BIND_VERTEX_BUFFER,
                ..Default::default()
            };
            let ib = BufferDesc {
                byte_width: indices.len() as u32,
                usage: USAGE_IMMUTABLE,
                bind_flags: BIND_INDEX_BUFFER,
                ..Default::default()
            };
            debug_assert_eq!(vertices.len() as u32, mesh.vertices.len() as u32 * SCENE_STRIDE);
            self.meshes.push(Some(GpuMesh {
                vertices: device.buffer(&vb, Some(&vertices))?,
                indices: device.buffer(&ib, Some(&indices))?,
                index_count: mesh.triangles.len() as u32 * 3,
                radius: mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max),
                has_uvs: mesh.has_uvs(),
            }));
        }
        self.id = scene.meshes_id();
        Ok(true)
    }
}
