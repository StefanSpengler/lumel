//! What the traced sun shadow reads to alpha-test a cutout (`cut_keeps` in
//! `ray_shadows.hlsl`): every triangle of each mesh a cutout object wears,
//! its three corners as (position, U) and (normal, V), six float4s a
//! triangle, in the order of the mesh's index buffer (the bottom level's
//! primitive index). A cutout's instance is non-opaque and carries its
//! mesh's first triangle here as its hit group contribution
//! ([`instance_word`]); every other instance stays opaque and costs nothing
//! more. The buffer is made again, whole, only when the list of cut meshes
//! or one of their revisions changes; a scene without a cutout makes none.

use super::buffers::{Shape, Typed};
use super::images::upload_buffer;
use super::usage::Use;
use super::D3d12Renderer;
use crate::scene::{Object, Scene};
use crate::sys::d3d11::FORMAT_R32G32B32A32_FLOAT;
use crate::sys::d3d12::*;

/// The t-register `ray_shadows.hlsl` reads the corners at.
pub const SLOT: u32 = 98;
/// D3D12_RAYTRACING_INSTANCE_FLAG_FORCE_NON_OPAQUE, in an instance's top byte.
const NON_OPAQUE: u32 = 0x8 << 24;

/// Which meshes the cutouts wear and where each one's triangles start in the corners
/// buffer: the processor's half, the same for every backend (`gpuvk::ray_cutout` too).
#[derive(Default)]
pub struct CutPlan {
    /// Each cut mesh and its revision, in the order placed.
    key: Vec<(usize, [u64; 2])>,
    /// The list the next frame works out into (kept for its capacity).
    next: Vec<(usize, [u64; 2])>,
    /// By mesh index: its first triangle in the buffer (unused for a mesh not cut).
    first: Vec<u32>,
}

impl CutPlan {
    /// An instance's hit group contribution and flags: its mesh's first triangle and
    /// non-opaque for a cutout, 0 (opaque) for everything else.
    pub fn word(&self, o: &Object) -> u32 {
        match traced_cut(o) {
            true => self.first[o.mesh.index()] | NON_OPAQUE,
            false => 0,
        }
    }

    /// Works out `scene`'s cut meshes (they and their revisions): the corners of every
    /// triangle to send when they changed since the last call (none at all: an empty list),
    /// `None` when the buffer made from them still holds.
    pub fn update(&mut self, scene: &Scene) -> Option<Vec<[f32; 4]>> {
        let revisions = scene.revisions();
        // Worked out into a kept list, so a frame whose cutouts didn't change allocates nothing.
        let mut key = std::mem::take(&mut self.next);
        key.clear();
        for o in scene.objects.iter().filter(|o| traced_cut(o)) {
            let m = o.mesh.index();
            if !key.iter().any(|k| k.0 == m) {
                // A UV-mapped cutout reads only its UVs, which a pose never moves: its
                // shape's revision alone, so an animated one isn't sent again each frame.
                // One placed by its sides reads the posed positions and normals.
                let [shape, vertices] = revisions[m];
                key.push((m, [shape, if scene.meshes()[m].has_uvs() { shape } else { vertices }]));
            }
        }
        if key == self.key {
            self.next = key;
            return None;
        }
        self.first.clear();
        self.first.resize(scene.meshes().len(), 0);
        let mut data = Vec::new();
        for &(m, _) in &key {
            self.first[m] = (data.len() / 6) as u32;
            corners(&scene.meshes()[m], &mut data);
        }
        self.next = std::mem::replace(&mut self.key, key);
        Some(data)
    }
}

#[derive(Default)]
pub struct RayCuts {
    plan: CutPlan,
    buffer: Option<Typed>,
    /// Times the buffer was made and sent (a check counts them).
    made: usize,
}

impl RayCuts {
    /// The buffer's shader view, once a cutout made one.
    pub fn view(&self) -> Option<CpuHandle> {
        self.buffer.as_ref().and_then(|b| b.read)
    }
}

impl D3d12Renderer {
    /// How many times the traced shadow's cutout corners were made and sent to the
    /// card (only when the cut meshes change; a check counts them).
    pub fn ray_cut_uploads(&self) -> usize {
        self.card_instances.as_ref().map_or(0, |c| c.cuts.made)
    }
}

/// True when `o`'s traced shadow is alpha-tested.
pub fn traced_cut(o: &Object) -> bool {
    o.material.cutout().is_some() && super::accel::casts_traced_shadow(o)
}

/// An instance's hit group contribution and flags (`CutPlan::word`).
pub fn instance_word(cuts: &RayCuts, o: &Object) -> u32 {
    cuts.plan.word(o)
}

/// Six float4s for each triangle of `mesh`: (position, U), (normal, V) per corner.
fn corners(mesh: &crate::mesh::Mesh, out: &mut Vec<[f32; 4]>) {
    for t in &mesh.triangles {
        for &i in t {
            let v = &mesh.vertices[i as usize];
            let [u, w] = mesh.uvs.get(i as usize).copied().unwrap_or([0.0, 0.0]);
            out.push([v.pos.x, v.pos.y, v.pos.z, u]);
            out.push([v.normal.x, v.normal.y, v.normal.z, w]);
        }
    }
}

impl D3d12Renderer {
    /// Makes the corners buffer again if `scene`'s cut meshes changed (they and their
    /// revisions), on the open list; leaves it ready for the trace to read.
    pub(super) fn sync_ray_cuts(&mut self, scene: &Scene, cuts: &mut RayCuts) -> Result<(), String> {
        if let Some(data) = cuts.plan.update(scene) {
            if let Some(old) = cuts.buffer.take() {
                old.release(&mut self.states, &mut self.descriptors, &mut self.frames);
            }
            if !data.is_empty() {
                let shape = Shape {
                    format: FORMAT_R32G32B32A32_FLOAT,
                    element: 16,
                    count: data.len() as u64,
                    read: true,
                    write: false,
                };
                // Failing here forgets the plan, so the next frame works it out and sends again.
                let made = Typed::new(&self.device, (&mut self.states, &mut self.descriptors), shape, STATE_COPY_DEST);
                let fresh = made.inspect_err(|_| cuts.plan = CutPlan::default())?;
                let bytes = super::as_bytes(&data);
                let staging = match upload_buffer(&self.device, bytes) {
                    Ok(s) => s,
                    Err(e) => {
                        // The plan retries next frame: hand back what this try made.
                        cuts.plan = CutPlan::default();
                        fresh.release(&mut self.states, &mut self.descriptors, &mut self.frames);
                        return Err(e);
                    }
                };
                self.frames.list.copy_buffer(self.states.get(fresh.id), 0, &staging, 0, bytes.len() as u64);
                self.frames.retire(staging.0);
                cuts.buffer = Some(fresh);
                cuts.made += 1;
            }
        }
        if let Some(b) = &cuts.buffer {
            self.states.need(&self.frames.list, &[(b.id, Use::ShaderRead)]);
        }
        Ok(())
    }
}
