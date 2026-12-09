//! What bounce light's rays on the card read and write besides the
//! top-level structure (`bounce_rays.rs` traces with them): the pipeline,
//! each triangle's normal by its winding in its mesh's space (sent again
//! when a mesh changes: 16 bytes a triangle), each object's diffuse color,
//! glow and first triangle (sent again when one changes), two views onto
//! the ring for the directions and the lamps, and the buffers the probes'
//! next numbers are written into. Everything replaced is retired, never
//! dropped while a frame might read it.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::ring::Ring;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{albedo, takes_part};
use crate::scene::Scene;
use crate::sys::d3d11::{FORMAT_R32G32B32A32_FLOAT, FORMAT_R32G32_FLOAT};
use crate::sys::d3d12::*;

pub const READ: u32 = STATE_NON_PIXEL_SHADER_RESOURCE | STATE_PIXEL_SHADER_RESOURCE;

/// A buffer in the card's memory and its view.
pub struct Held {
    pub resource: Resource,
    pub view: CpuHandle,
}

/// The pipeline and what the rays read and write.
pub struct CardRays {
    pub root: RootSignature,
    pub pso: PipelineState,
    /// Views onto the ring, written again each trace: the directions, the lamps.
    pub dirs: CpuHandle,
    pub lamps: CpuHandle,
    pub objects: Option<Held>,
    objects_sent: Vec<[f32; 4]>,
    pub normals: Option<Held>,
    /// The meshes' revisions the normals hold, and each mesh's first triangle in them.
    normals_of: Vec<[u64; 2]>,
    first_tri: Vec<u32>,
    /// The probes' next numbers (the volume's layout), for this many probes.
    pub out: Option<(usize, Held, Held)>,
}

/// A buffer of `bytes` copied up (from a staging buffer retired once copied), readable by shaders.
fn sent(device: &Device, frames: &mut Frames, bytes: &[u8]) -> Result<Resource, String> {
    let r =
        device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes.len().max(16) as u64, 0), STATE_COPY_DEST, None)?;
    let staging = upload_buffer(device, bytes)?;
    frames.list.copy_buffer(&r, 0, &staging, 0, bytes.len() as u64);
    frames.retire(staging.0);
    frames.list.barriers(&[transition(&r, STATE_COPY_DEST, READ)]);
    Ok(r)
}

/// Puts `fresh` in `slot` (its view rewritten onto it), the old buffer retired.
fn replace(
    device: &Device,
    d: &mut Descriptors,
    frames: &mut Frames,
    slot: &mut Option<Held>,
    fresh: Resource,
    count: usize,
) -> Result<(), String> {
    let view = match slot.take() {
        Some(old) => {
            frames.retire(old.resource.0);
            old.view
        }
        None => d.views.take()?,
    };
    device.shader_view(Some(&fresh), &SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, 0, count.max(1) as u32), view);
    *slot = Some(Held { resource: fresh, view });
    Ok(())
}

/// An output buffer of `count` elements of `format` (`size` bytes each) and its storage view.
fn output(device: &Device, d: &mut Descriptors, format: u32, size: usize, count: usize) -> Result<Held, String> {
    let desc = ResourceDesc::buffer((size * count) as u64, RESOURCE_ALLOW_UNORDERED_ACCESS);
    let resource = device.resource(HEAP_DEFAULT, &desc, STATE_UNORDERED_ACCESS, None)?;
    let view = d.views.take()?;
    let uav = UavDesc { format, dimension: UAV_BUFFER, count: count as u32, ..UavDesc::default() };
    device.unordered_view(Some(&resource), &uav, view);
    Ok(Held { resource, view })
}

/// The pipeline of shader `dxil` with its root signature: b0 the constants, t0 the
/// top-level structure by address, then a table of t1..t4, t80..t82, u0, u1; s0 the
/// lit shading's sampler (the volume's tiles are read between texels as there).
pub fn pipeline(device: &Device, dxil: &[u8]) -> Result<(RootSignature, PipelineState), String> {
    let ranges = [
        DescriptorRange { kind: RANGE_SRV, count: 4, base_register: 1, space: 0, offset: 0 },
        DescriptorRange { kind: RANGE_SRV, count: 3, base_register: 80, space: 0, offset: 4 },
        DescriptorRange { kind: RANGE_UAV, count: 2, base_register: 0, space: 0, offset: 7 },
    ];
    let params = [RootParameter::constants(0), RootParameter::resource(0), RootParameter::table(&ranges)];
    let sampler = super::pipelines::image_sampler();
    let desc = RootSignatureDesc {
        parameter_count: params.len() as u32,
        parameters: params.as_ptr(),
        sampler_count: 1,
        samplers: &sampler,
        flags: 0,
    };
    let root = device.root_signature(&desc)?;
    let pso = device.compute_pipeline(&root, dxil)?;
    Ok((root, pso))
}

impl CardRays {
    /// The probes' rays with their `pipeline` (made up front, `warm.rs`).
    pub fn new(d: &mut Descriptors, (root, pso): (RootSignature, PipelineState)) -> Result<CardRays, String> {
        let (dirs, lamps) = (d.views.take()?, d.views.take()?);
        Ok(CardRays {
            root,
            pso,
            dirs,
            lamps,
            objects: None,
            objects_sent: Vec::new(),
            normals: None,
            normals_of: Vec::new(),
            first_tri: Vec::new(),
            out: None,
        })
    }

    /// Sends what changed of the meshes' normals and the objects' looks: a
    /// mesh posed again (a clip playing) only its own normals, through `ring`.
    pub fn sync_scene(
        &mut self,
        device: &Device,
        (frames, ring, d): (&mut Frames, &mut Ring, &mut Descriptors),
        scene: &Scene,
    ) -> Result<(), String> {
        let revisions = scene.revisions();
        let normals_of = |mesh: &crate::mesh::Mesh| -> Vec<[f32; 4]> {
            mesh.triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| mesh.vertices[i as usize].pos);
                    let n = (b - a).cross(c - a);
                    [n.x, n.y, n.z, 0.0]
                })
                .collect()
        };
        // Only vertices moved (same meshes, same shapes): those meshes' normals, in place.
        let posed = self.normals.is_some()
            && self.normals_of.len() == revisions.len()
            && self.normals_of.iter().zip(revisions).all(|(a, b)| a[0] == b[0]);
        if posed && self.normals_of != revisions {
            let to = &self.normals.as_ref().expect("checked above").resource;
            frames.list.barriers(&[transition(to, READ, STATE_COPY_DEST)]);
            for (i, mesh) in scene.meshes().iter().enumerate().filter(|(i, _)| self.normals_of[*i] != revisions[*i]) {
                let normals = normals_of(mesh);
                if normals.is_empty() {
                    continue;
                }
                let written = ring.write(device, frames, super::as_bytes(&normals), 16)?;
                let at = self.first_tri[i] as u64 * 16;
                frames.list.copy_buffer(to, at, ring.buffer(), written.offset, written.bytes);
            }
            frames.list.barriers(&[transition(to, STATE_COPY_DEST, READ)]);
            self.normals_of = revisions.to_vec();
        } else if self.normals.is_none() || self.normals_of != revisions {
            let mut normals: Vec<[f32; 4]> = Vec::new();
            self.first_tri.clear();
            for mesh in scene.meshes() {
                self.first_tri.push(normals.len() as u32);
                normals.extend(normals_of(mesh));
            }
            let fresh = sent(device, frames, super::as_bytes(&normals))?;
            replace(device, d, frames, &mut self.normals, fresh, normals.len())?;
            self.normals_of = revisions.to_vec();
        }
        let mut looks: Vec<[f32; 4]> = Vec::with_capacity(scene.objects.len() * 2);
        for o in &scene.objects {
            let first = f32::from_bits(self.first_tri.get(o.mesh.index()).copied().unwrap_or(0));
            if !takes_part(o) {
                looks.extend([[0.0, 0.0, 0.0, first], [0.0; 4]]);
                continue;
            }
            let (a, g) = (albedo(scene, o), o.material.finish().glow());
            looks.extend([[a.x, a.y, a.z, first], [g.x, g.y, g.z, 0.0]]);
        }
        let same = looks.len() == self.objects_sent.len()
            && looks.iter().flatten().zip(self.objects_sent.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits());
        if self.objects.is_none() || !same {
            let fresh = sent(device, frames, super::as_bytes(&looks))?;
            replace(device, d, frames, &mut self.objects, fresh, looks.len())?;
            self.objects_sent = looks;
        }
        Ok(())
    }

    /// The output buffers for `probes` probes.
    pub fn outputs(
        &mut self,
        device: &Device,
        d: &mut Descriptors,
        frames: &mut Frames,
        probes: usize,
    ) -> Result<(), String> {
        if matches!(&self.out, Some((n, _, _)) if *n == probes) {
            return Ok(());
        }
        self.release_outputs(d, frames);
        let light = HEADER + probes * PROBE_FLOAT4S;
        let depth = probes * OCT * OCT;
        let l = output(device, d, FORMAT_R32G32B32A32_FLOAT, 16, light)?;
        let z = output(device, d, FORMAT_R32G32_FLOAT, 8, depth)?;
        self.out = Some((probes, l, z));
        Ok(())
    }

    fn release_outputs(&mut self, d: &mut Descriptors, frames: &mut Frames) {
        if let Some((_, l, z)) = self.out.take() {
            for h in [l, z] {
                d.views.give(h.view);
                frames.retire(h.resource.0);
            }
        }
    }

    /// Retires every buffer and gives every view back.
    pub fn release(mut self, d: &mut Descriptors, frames: &mut Frames) {
        self.release_outputs(d, frames);
        for h in [self.objects.take(), self.normals.take()].into_iter().flatten() {
            d.views.give(h.view);
            frames.retire(h.resource.0);
        }
        d.views.give(self.dirs);
        d.views.give(self.lamps);
    }
}
