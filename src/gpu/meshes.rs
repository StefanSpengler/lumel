//! The scene's meshes on the graphics card: one vertex and one index buffer
//! per mesh, uploaded once and reused every frame.

use super::pipeline::SCENE_STRIDE;
use crate::scene::Scene;
use crate::sys::d3d11::*;

pub struct GpuMesh {
    pub vertices: Buffer,
    pub indices: Buffer,
    pub index_count: u32,
    /// The farthest vertex from the mesh's origin, for culling (`cull::object_radius`).
    pub radius: f32,
}

/// `meshes[i]` is the scene's mesh `i`; `None` for an empty mesh.
#[derive(Default)]
pub struct Meshes {
    pub meshes: Vec<Option<GpuMesh>>,
}

impl Meshes {
    /// Uploads the scene's meshes that aren't on the card yet. Meshes are only
    /// ever added to a scene, so the ones already uploaded stay right.
    pub fn sync(&mut self, device: &Device, scene: &Scene) -> Result<(), String> {
        for mesh in &scene.meshes()[self.meshes.len()..] {
            if mesh.triangles.is_empty() {
                self.meshes.push(None);
                continue;
            }
            let vertices: Vec<u8> = mesh
                .vertices
                .iter()
                .flat_map(|v| [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z])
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
            }));
        }
        Ok(())
    }
}
