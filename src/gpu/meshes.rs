//! The scene's meshes on the graphics card: per mesh a vertex buffer
//! (position and normal), an index buffer and, for a mesh with UVs, a second
//! vertex stream holding them, uploaded once and reused every frame. A mesh
//! without UVs reads one shared pair of zeros instead (stride 0), so
//! untextured drawing fetches no more per vertex than before images existed.
//!
//! What is uploaded follows each mesh's revisions (`scene::rigged`): a mesh
//! whose shape revision changed (another scene, a reloaded file) or that is
//! new is uploaded whole; a mesh whose vertices alone changed (a moving
//! model posed in the step) gets its vertex buffer rewritten, made
//! `USAGE_DYNAMIC` the first time, so a pose costs one map per mesh.

use super::pipeline::{SCENE_STRIDE, UV_STRIDE};
use crate::mesh::Mesh;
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
    /// Its vertex buffer can be rewritten (it has been posed).
    dynamic: bool,
    /// A posed mesh's vertices before its last pose (the motion view's
    /// previous frame, `gbuffer.rs`), and whether that buffer can be rewritten.
    spare: Option<(Buffer, bool)>,
    /// The frame ([`Meshes::frame`]) of its last pose.
    posed_at: u64,
    /// Its vertices are a pose (its vertex revision moved on from its shape's),
    /// and so were the ones before its last pose.
    posed: bool,
    posed_before: bool,
}

impl GpuMesh {
    /// Images on it go by its UVs.
    pub fn has_uvs(&self) -> bool {
        self.uvs.is_some()
    }

    /// Its vertices as they were the frame before frame `frame`: the ones
    /// before its pose if it was posed in that frame, else today's. Its
    /// first pose has no pose before it: today's, as the CPU's `gbuffer::Motion`.
    pub fn before(&self, frame: u64) -> &Buffer {
        match &self.spare {
            Some((old, _)) if self.posed_at == frame && self.posed_before => old,
            _ => &self.vertices,
        }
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
    /// Each uploaded mesh's revisions (`Scene::mesh_revision`).
    revisions: Vec<[u64; 2]>,
    /// Counts the calls to [`Meshes::sync`]: one a frame.
    pub frame: u64,
}

impl Meshes {
    /// Brings the card's meshes up to the scene's. True if a mesh's shape
    /// changed or one went (what was kept about the old ones is no use);
    /// false when nothing changed, only posed vertices did or meshes came after the others.
    pub fn sync(&mut self, device: &Device, ctx: &Context, scene: &Scene) -> Result<bool, String> {
        self.frame += 1;
        if scene.meshes_id() == self.id {
            return Ok(false);
        }
        if self.no_uvs.is_none() {
            self.no_uvs = Some(immutable(device, &[0; 8], BIND_VERTEX_BUFFER)?);
        }
        let shrunk = scene.meshes().len() < self.meshes.len();
        if shrunk {
            self.meshes.clear();
            self.revisions.clear();
        }
        self.id = 0; // until the upload below has worked
        let mut reshaped = shrunk;
        for (i, (mesh, &revision)) in scene.meshes().iter().zip(scene.revisions()).enumerate() {
            match self.revisions.get(i).copied() {
                Some(old) if old == revision => continue,
                Some(old) if old[0] == revision[0] => {
                    if let Some(m) = self.meshes[i].as_mut() {
                        pose(device, ctx, m, mesh)?;
                        m.posed_at = self.frame;
                    }
                }
                Some(_) => {
                    reshaped = true;
                    self.meshes[i] = upload(device, mesh, revision)?;
                }
                // A new mesh after the others (a spawned model): what was kept still holds.
                None => {
                    self.meshes.push(upload(device, mesh, revision)?);
                    self.revisions.push(revision);
                }
            }
            self.revisions[i] = revision;
        }
        self.id = scene.meshes_id();
        Ok(reshaped)
    }
}

/// The vertex buffer's bytes: position and normal per vertex.
fn vertex_bytes(mesh: &Mesh) -> Vec<u8> {
    let bytes: Vec<u8> = (mesh.vertices.iter())
        .flat_map(|v| [v.pos.x, v.pos.y, v.pos.z, v.normal.x, v.normal.y, v.normal.z])
        .flat_map(f32::to_le_bytes)
        .collect();
    debug_assert_eq!(bytes.len() as u32, mesh.vertices.len() as u32 * SCENE_STRIDE);
    bytes
}

fn radius(mesh: &Mesh) -> f32 {
    mesh.vertices.iter().map(|v| v.pos.length()).fold(0.0, f32::max)
}

/// One mesh on the card (`None` for an empty one), at `revision` (`Scene::mesh_revision`).
fn upload(device: &Device, mesh: &Mesh, revision: [u64; 2]) -> Result<Option<GpuMesh>, String> {
    if mesh.triangles.is_empty() {
        return Ok(None);
    }
    let indices: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    let uvs = match mesh.has_uvs() {
        true => {
            let bytes: Vec<u8> = mesh.uvs.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
            debug_assert_eq!(bytes.len() as u32, mesh.vertices.len() as u32 * UV_STRIDE);
            Some(immutable(device, &bytes, BIND_VERTEX_BUFFER)?)
        }
        false => None,
    };
    // Already posed (a spawned figure): it will be posed again, so its
    // vertices can be rewritten from the start, one buffer fewer to make later.
    let posed = revision[1] != revision[0];
    let vertices = match posed {
        true => dynamic(device, &vertex_bytes(mesh))?,
        false => immutable(device, &vertex_bytes(mesh), BIND_VERTEX_BUFFER)?,
    };
    Ok(Some(GpuMesh {
        vertices,
        indices: immutable(device, &indices, BIND_INDEX_BUFFER)?,
        index_count: mesh.triangles.len() as u32 * 3,
        radius: radius(mesh),
        uvs,
        dynamic: posed,
        spare: None,
        posed_at: 0,
        posed,
        posed_before: false,
    }))
}

/// New vertices for a mesh of the same shape, in the spare buffer (made
/// dynamic the first time), which then swaps with the old: one map a pose,
/// and the old vertices stay for the motion of the frame that shows the pose.
fn pose(device: &Device, ctx: &Context, m: &mut GpuMesh, mesh: &Mesh) -> Result<(), String> {
    let bytes = vertex_bytes(mesh);
    let fresh = match m.spare.take() {
        Some((spare, true)) => {
            ctx.write_buffer(&spare, &bytes)?;
            spare
        }
        _ => dynamic(device, &bytes)?,
    };
    m.spare = Some((std::mem::replace(&mut m.vertices, fresh), m.dynamic));
    m.dynamic = true;
    (m.posed_before, m.posed) = (m.posed, true);
    m.radius = radius(mesh);
    Ok(())
}

/// A vertex buffer the CPU can rewrite, filled with `bytes`.
fn dynamic(device: &Device, bytes: &[u8]) -> Result<Buffer, String> {
    let desc = BufferDesc {
        byte_width: bytes.len() as u32,
        usage: USAGE_DYNAMIC,
        bind_flags: BIND_VERTEX_BUFFER,
        cpu_access_flags: CPU_ACCESS_WRITE,
        ..Default::default()
    };
    device.buffer(&desc, Some(bytes))
}

/// A buffer the card only reads, filled with `bytes`.
fn immutable(device: &Device, bytes: &[u8], bind_flags: u32) -> Result<Buffer, String> {
    let desc = BufferDesc { byte_width: bytes.len() as u32, usage: USAGE_IMMUTABLE, bind_flags, ..Default::default() };
    device.buffer(&desc, Some(bytes))
}
