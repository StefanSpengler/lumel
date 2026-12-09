//! Bounce light's probes traced on Vulkan (`VK_KHR_ray_query`, as
//! `gpu12/bounce_rays.rs` does with DXR 1.1): the same shader source
//! (`gpu12/bounce_rays.hlsl`, compiled to SPIR-V), the same plan
//! (`render::bounce::Probes::plan`) and the same constants. Through the
//! scene's top-level structure (`accel.rs`, built before the panes), one group
//! of 64 threads per probe traces its rays and writes the probe's next numbers
//! into buffers of their own, copied over the slice of the volume's numbers
//! (t80, t83) and made into its tiles the lit shading reads (t81, t82:
//! `bounce.rs`), so every probe this frame reads the volume as it was before
//! it (as on the processor).
//!
//! What the rays read besides the structure: each triangle's normal by its
//! winding in its mesh's space (sent again when a mesh changes: 16 bytes a
//! triangle; a mesh posed again only its own), each object's diffuse color,
//! glow and first triangle (sent again when one changes), two views onto the
//! ring for the directions and the lamps, and the buffers the probes' next
//! numbers are written into. Everything replaced is retired, never destroyed
//! while a frame might read it.

use super::binds::{Constants, View};
use super::buffers::{Shape, Typed};
use super::context::Gpu;
use super::states::States;
use super::VulkanRenderer;
use crate::gpu12::bounce_rays::{constants, VolumeNumbers};
use crate::gpu12::usage::Use;
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{albedo, placed_lamps, takes_part, Plan};
use crate::scene::Scene;
use crate::sys::vulkan::*;

const SCENE: usize = 0;
const DIRS: usize = 1;
const OBJECTS: usize = 2;
const NORMALS: usize = 3;
const LAMPS: usize = 4;
const OUT_LIGHT: usize = 0;
const OUT_DEPTH: usize = 1;
const CONSTANTS_B: usize = 0;

/// What the rays read and write besides the top-level structure.
#[derive(Default)]
pub struct CardRays {
    objects: Option<Typed>,
    objects_sent: Vec<[f32; 4]>,
    normals: Option<Typed>,
    /// The meshes' revisions the normals hold, and each mesh's first triangle in them.
    normals_of: Vec<[u64; 2]>,
    first_tri: Vec<u32>,
    /// The probes' next numbers (the volume's layout), for this many probes.
    out: Option<(usize, Typed, Typed)>,
}

impl CardRays {
    /// Hands every buffer to the retire list.
    pub fn release(mut self, states: &mut States, gpu: &mut Gpu) {
        for t in [self.objects.take(), self.normals.take()].into_iter().flatten() {
            t.release(states, gpu);
        }
        self.release_outputs(states, gpu);
    }

    fn release_outputs(&mut self, states: &mut States, gpu: &mut Gpu) {
        if let Some((_, l, z)) = self.out.take() {
            l.release(states, gpu);
            z.release(states, gpu);
        }
    }
}

impl VulkanRenderer {
    /// Sends what changed of the meshes' normals and the objects' looks: a mesh posed again
    /// (a clip playing) only its own normals, through the ring.
    fn sync_bounce_scene(&mut self, scene: &Scene) -> Result<(), String> {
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
        let mut card = self.bounce.card.take().unwrap_or_default();
        let result = (|| -> Result<(), String> {
            // Only vertices moved (same meshes, same shapes): those meshes' normals, in place.
            let posed = card.normals.is_some()
                && card.normals_of.len() == revisions.len()
                && card.normals_of.iter().zip(revisions).all(|(a, b)| a[0] == b[0]);
            if posed && card.normals_of != revisions {
                let to = card.normals.expect("checked above");
                self.need(&[(to.id, Use::CopyTarget)])?;
                let to = self.states.buffer(to.id).handle;
                for (i, mesh) in scene.meshes().iter().enumerate().filter(|(i, _)| card.normals_of[*i] != revisions[*i])
                {
                    let normals = normals_of(mesh);
                    if normals.is_empty() {
                        continue;
                    }
                    let written = self.ring.write(&mut self.gpu, super::as_bytes(&normals), 16)?;
                    self.copy_buffer(
                        (to, card.first_tri[i] as u64 * 16),
                        (written.buffer, written.offset),
                        written.bytes,
                    )?;
                }
                card.normals_of = revisions.to_vec();
            } else if card.normals.is_none() || card.normals_of != revisions {
                let mut normals: Vec<[f32; 4]> = Vec::new();
                card.first_tri.clear();
                for mesh in scene.meshes() {
                    card.first_tri.push(normals.len() as u32);
                    normals.extend(normals_of(mesh));
                }
                let fresh = self.send_corners(&normals)?;
                if let Some(old) = card.normals.replace(fresh) {
                    old.release(&mut self.states, &mut self.gpu);
                }
                card.normals_of = revisions.to_vec();
            }
            let mut looks: Vec<[f32; 4]> = Vec::with_capacity(scene.objects.len() * 2);
            for o in &scene.objects {
                let first = f32::from_bits(card.first_tri.get(o.mesh.index()).copied().unwrap_or(0));
                if !takes_part(o) {
                    looks.extend([[0.0, 0.0, 0.0, first], [0.0; 4]]);
                    continue;
                }
                let (a, g) = (albedo(scene, o), o.material.finish().glow());
                looks.extend([[a.x, a.y, a.z, first], [g.x, g.y, g.z, 0.0]]);
            }
            let same = looks.len() == card.objects_sent.len()
                && looks
                    .iter()
                    .flatten()
                    .zip(card.objects_sent.iter().flatten())
                    .all(|(x, y)| x.to_bits() == y.to_bits());
            if card.objects.is_none() || !same {
                let fresh = self.send_corners(&looks)?;
                if let Some(old) = card.objects.replace(fresh) {
                    old.release(&mut self.states, &mut self.gpu);
                }
                card.objects_sent = looks;
            }
            Ok(())
        })();
        self.bounce.card = Some(card);
        result
    }

    /// The output buffers for `probes` probes.
    fn bounce_outputs(&mut self, probes: usize) -> Result<(), String> {
        let mut card = self.bounce.card.take().unwrap_or_default();
        let result = (|| -> Result<(), String> {
            if matches!(&card.out, Some((n, _, _)) if *n == probes) {
                return Ok(());
            }
            card.release_outputs(&mut self.states, &mut self.gpu);
            let shape = |format, element, count: usize| Shape {
                format,
                element,
                count: count as u64,
                write: true,
                draws: false,
            };
            let light = Typed::new(
                &mut self.gpu,
                &mut self.states,
                shape(FORMAT_R32G32B32A32_SFLOAT, 16, HEADER + probes * PROBE_FLOAT4S),
            )?;
            let depth = Typed::new(&mut self.gpu, &mut self.states, shape(FORMAT_R32G32_SFLOAT, 8, probes * OCT * OCT))
                .inspect_err(|_| light.release(&mut self.states, &mut self.gpu))?;
            card.out = Some((probes, light, depth));
            Ok(())
        })();
        self.bounce.card = Some(card);
        result
    }

    /// A view of `bytes` of the ring (float4s), made for this frame only.
    fn ring_view(&mut self, bytes: &[u8], count: usize) -> Result<Handle, String> {
        let align = self.gpu.limits.min_texel_buffer_offset_alignment.max(16);
        let bytes = if bytes.is_empty() { &[0u8; 64][..] } else { bytes };
        let written = self.ring.write(&mut self.gpu, bytes, align)?;
        let view = self.gpu.device.buffer_view(
            written.buffer,
            FORMAT_R32G32B32A32_SFLOAT,
            written.offset,
            count.max(1) as u64 * 16,
        )?;
        self.gpu.retire(Kind::BufferView, view);
        Ok(view)
    }

    /// Traces the probes this frame's plan left for the card, through the top level just built.
    pub(super) fn trace_bounce(&mut self, scene: &Scene, time: f32) -> Result<(), String> {
        let plan = std::mem::replace(&mut self.bounce.pending, Plan::Nothing);
        let (passes, first, count, again) = match plan {
            Plan::Nothing => return Ok(()),
            Plan::Full { passes } => (passes, 0, None, None),
            Plan::Slice { first, count, bounce_again } => (1, first, Some(count), Some(bounce_again)),
        };
        let Some(layout) = self.bounce.probes.volume().map(|v| v.layout) else { return Ok(()) };
        let tlas = self.accel.as_ref().and_then(super::accel::Accel::tlas).ok_or("no structure to trace")?;
        let total = layout.count();
        let count = count.unwrap_or(total);
        let Some((head, maps, light_view, depth_view, light_id, depth_id)) = self.bounce_resources() else {
            return Ok(());
        };
        self.sync_bounce_scene(scene)?;
        self.bounce_outputs(total)?;
        let dirs: Vec<[f32; 4]> = self.bounce.probes.directions().iter().map(|v| [v.x, v.y, v.z, 0.0]).collect();
        let lamps: Vec<[[f32; 4]; 4]> = placed_lamps(scene, time).iter().map(crate::gpu::lights::rows).collect();
        let dirs_view = self.ring_view(super::as_bytes(&dirs), dirs.len())?;
        let lamps_view = self.ring_view(super::as_bytes(&lamps), lamps.len() * 4)?;
        let mut c = constants(scene, &self.tables.as_ref().expect("made with the renderer").sky, &layout, dirs.len());
        c.lamp_count = lamps.len() as u32;
        c.first = first as u32;
        // The probes traced, wrapping round: one run or two.
        let ranges = [first..(first + count).min(total), 0..(first + count).saturating_sub(total)];
        let card = self.bounce.card.as_ref().expect("made above");
        let (objects, normals) = (card.objects.expect("synced"), card.normals.expect("synced"));
        let (_, out_light, out_depth) = card.out.expect("made above");
        // These registers are the scene's and the post passes' too: put back what they held.
        let kept = (
            (0..=LAMPS).map(|r| self.binds.srv_of(r)).collect::<Vec<_>>(),
            self.binds.cbv_of(CONSTANTS_B),
            self.binds.uav_of(OUT_LIGHT),
            self.binds.uav_of(OUT_DEPTH),
            (0..4).map(|r| self.binds.srv_of(super::bounce::SLOT + r)).collect::<Vec<_>>(),
        );
        for pass in 0..passes {
            c.bounce_again = again.unwrap_or(pass > 0) as u32;
            let at = self.ring.constants(&mut self.gpu, &c)?;
            self.need(&[
                (head.id, Use::ShaderRead),
                (light_id, Use::ShaderRead),
                (depth_id, Use::ShaderRead),
                (objects.id, Use::ShaderRead),
                (normals.id, Use::ShaderRead),
                (out_light.id, Use::Storage),
                (out_depth.id, Use::Storage),
            ])?;
            self.binds.cbv(CONSTANTS_B, Some(Constants::ring(at)));
            self.binds.srv(SCENE, View::Structure(tlas));
            self.binds.srv(DIRS, View::Texel(dirs_view));
            self.binds.srv(OBJECTS, View::Texel(objects.view));
            self.binds.srv(NORMALS, View::Texel(normals.view));
            self.binds.srv(LAMPS, View::Texel(lamps_view));
            self.binds.srv(super::bounce::SLOT, View::Texel(head.view));
            self.binds.srv(super::bounce::SLOT + 1, View::Image(light_view, LAYOUT_SHADER_READ_ONLY));
            self.binds.srv(super::bounce::SLOT + 2, View::Image(depth_view, LAYOUT_SHADER_READ_ONLY));
            self.binds.uav(OUT_LIGHT, View::Texel(out_light.view));
            self.binds.uav(OUT_DEPTH, View::Texel(out_depth.view));
            self.compute("cs_bounce_rays")?;
            self.dispatch(count as u32, 1, 1)?;
            // The new numbers over the slice the lit shading (and the next pass) reads.
            self.need(&[
                (out_light.id, Use::CopySource),
                (out_depth.id, Use::CopySource),
                (head.id, Use::CopyTarget),
                (maps.id, Use::CopyTarget),
            ])?;
            let (from_light, from_depth) =
                (self.states.buffer(out_light.id).handle, self.states.buffer(out_depth.id).handle);
            let (to_light, to_depth) = (self.states.buffer(head.id).handle, self.states.buffer(maps.id).handle);
            for r in ranges.iter().filter(|r| !r.is_empty()) {
                let (light, depth) = ((PROBE_FLOAT4S * 16) as u64, (OCT * OCT * 8) as u64);
                let at = (HEADER * 16) as u64 + r.start as u64 * light;
                self.copy_buffer((to_light, at), (from_light, at), r.len() as u64 * light)?;
                let at = r.start as u64 * depth;
                self.copy_buffer((to_depth, at), (from_depth, at), r.len() as u64 * depth)?;
            }
            self.need(&[(head.id, Use::ShaderRead), (maps.id, Use::ShaderRead)])?;
            // The traced probes' tiles: what the lit shading and the next pass read.
            self.bounce_tiles(&ranges)?;
        }
        for (r, v) in kept.0.into_iter().enumerate() {
            self.binds.srv(r, v);
        }
        self.binds.cbv(CONSTANTS_B, kept.1);
        self.binds.uav(OUT_LIGHT, kept.2);
        self.binds.uav(OUT_DEPTH, kept.3);
        for (r, v) in kept.4.into_iter().enumerate() {
            self.binds.srv(super::bounce::SLOT + r, v);
        }
        self.bounce.traced_on_card += count * passes as usize;
        Ok(())
    }

    /// The volume the lit shading reads, as the card holds it now: the header and harmonics
    /// (float4s), then the distance maps (float2s). Waits.
    pub fn bounce_numbers(&mut self) -> Result<Option<VolumeNumbers>, String> {
        let Some((head, maps, ..)) = self.bounce_resources() else { return Ok(None) };
        let probes = self.bounce.probes.volume().map_or(0, |v| v.layout.count());
        let sizes = [(HEADER + probes * PROBE_FLOAT4S) * 16, probes * OCT * OCT * 8];
        let mut out = Vec::new();
        for (t, bytes) in [(head, sizes[0]), (maps, sizes[1])] {
            let raw = self.read_buffer(t.id, bytes as u64)?;
            out.push(raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<f32>>());
        }
        let depth = out.pop().expect("two");
        Ok(Some((out.pop().expect("two"), depth)))
    }
}
