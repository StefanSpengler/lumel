//! Bounce light's probes traced on the card (DXR 1.1 inline ray queries,
//! `bounce_rays.hlsl`): the main path where the card can trace. The
//! processor only plans the frame (`render::bounce::Probes::plan`, the same
//! plan its own tracer follows); after the first pane built the top-level
//! structure, one group of 64 threads per probe traces its rays and writes
//! the probe's next numbers into buffers of their own, copied over the
//! slice of the volume's numbers (t80, t83) and made into its tiles the lit
//! shading reads (t81, t82: `gpu12/bounce.rs`), so every probe this frame
//! reads the volume as it was before it (as on the processor).
//! What the rays read is kept in `bounce_inputs.rs`. Where the card can't
//! trace, or this build has no dxc, the processor traces (`gpu12/bounce.rs`).

use super::bounce_inputs::{CardRays, READ};
use super::frames::Frames;
use super::meshes::transition;
use super::ring::Ring;
use super::D3d12Renderer;
use crate::render::ambient::{SkyLight, BAND, BASIS};
use crate::render::bounce::volume::{HEADER, OCT, PROBE_FLOAT4S};
use crate::render::bounce::{placed_lamps, Plan};
use crate::scene::Scene;
use crate::sys::d3d11::FORMAT_R32G32B32A32_FLOAT;
use crate::sys::d3d12::*;

pub(super) const DXIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cs_bounce_rays.dxil"));

/// True when this build carries the probe ray shader and the card-built top level it traces.
pub fn compiled() -> bool {
    !DXIL.is_empty() && super::accel_card::compiled()
}

/// `cbuffer BounceRays`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RayConstants {
    pub sky_sh: [[f32; 4]; 9],
    pub sh_factor: [[f32; 4]; 9],
    pub sun_dir: [f32; 3],
    pub sun_shadows: f32,
    pub sun_color: [f32; 3],
    pub intensity: f32,
    pub ambient: [f32; 3],
    pub reach: f32,
    pub origin: [f32; 3],
    pub first: u32,
    pub step: [f32; 3],
    pub total: u32,
    pub counts: [u32; 3],
    pub rays: u32,
    pub lamp_count: u32,
    pub bounce_again: u32,
    pub pad: [u32; 2],
}

/// The constants for `scene` lit by `sky`, the volume's `layout` and `rays` directions.
fn constants(scene: &Scene, sky: &SkyLight, layout: &crate::render::bounce::Layout, rays: usize) -> RayConstants {
    let env = &scene.env;
    let per_ray = 4.0 * std::f64::consts::PI / rays.max(1) as f64;
    let v = |v: crate::math::Vec3| [v.x, v.y, v.z];
    RayConstants {
        sky_sh: sky.sh.map(|s| [s.x, s.y, s.z, 0.0]),
        sh_factor: std::array::from_fn(|k| [(per_ray * BASIS[k] * BASIS[k] * BAND[k]) as f32, 0.0, 0.0, 0.0]),
        sun_dir: v(env.sun_dir),
        sun_shadows: env.sun_shadows as u32 as f32,
        sun_color: v(env.sun_color),
        intensity: env.bounce.intensity,
        ambient: v(env.ambient),
        reach: layout.reach,
        origin: v(layout.origin),
        step: v(layout.step),
        total: layout.count() as u32,
        counts: layout.counts.map(|c| c as u32),
        rays: rays as u32,
        ..RayConstants::default()
    }
}

impl D3d12Renderer {
    /// True when bounce light's probes are traced on this card (DXR 1.1 and the shader built).
    pub fn bounce_on_card(&self) -> bool {
        self.features.raytracing_tier >= 11 && compiled() && !self.bounce.processor
    }

    /// Traces bounce light's probes on the processor even where the card could (on), or
    /// wherever the card can (off, the default). Checks compare the two.
    pub fn set_bounce_on_processor(&mut self, on: bool) {
        self.bounce.processor = on;
    }

    /// Probes the card traced so far.
    pub fn bounce_traced_on_card(&self) -> usize {
        self.bounce.traced_on_card
    }

    /// Probes the processor traced so far for this renderer ([`Self::set_bounce_on_processor`]).
    pub fn bounce_traced_on_processor(&self) -> usize {
        self.bounce.probes.traced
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
        let [Some(read_head), Some(read_light), Some(read_depth)] = self.bounce.views() else { return Ok(()) };
        let (to_light, to_depth) =
            self.bounce.read_buffers().map(|(l, z)| (l.clone(), z.clone())).expect("views mean buffers");
        let (to_light, to_depth) = (&to_light, &to_depth);
        if self.bounce.card.is_none() {
            let pipeline = match self.pipes.traced.bounce.take() {
                Some(p) => p,
                None => super::bounce_inputs::pipeline(&self.device, DXIL)?,
            };
            self.bounce.card = Some(CardRays::new(&mut self.descriptors, pipeline)?);
        }
        let (device, frames, ring, d) = (&self.device, &mut self.frames, &mut self.ring, &mut self.descriptors);
        let card = self.bounce.card.as_mut().expect("made above");
        card.sync_scene(device, (frames, ring, d), scene)?;
        card.outputs(device, d, frames, total)?;
        let dirs: Vec<[f32; 4]> = self.bounce.probes.directions().iter().map(|v| [v.x, v.y, v.z, 0.0]).collect();
        let lamps: Vec<[[f32; 4]; 4]> = placed_lamps(scene, time).iter().map(crate::gpu::lights::rows).collect();
        for (view, rows, n) in
            [(card.dirs, super::as_bytes(&dirs), dirs.len()), (card.lamps, super::as_bytes(&lamps), lamps.len() * 4)]
        {
            let bytes = if rows.is_empty() { &[0u8; 64][..] } else { rows };
            let written = ring_write(ring, device, frames, bytes)?;
            let desc = SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, written / 16, n.max(1) as u32);
            device.shader_view(Some(ring.buffer()), &desc, view);
        }
        let mut c = constants(scene, &self.tables.sky, &layout, dirs.len());
        c.lamp_count = lamps.len() as u32;
        c.first = first as u32;
        // The probes traced, wrapping round: one run or two.
        let ranges = [first..(first + count).min(total), 0..(first + count).saturating_sub(total)];
        for pass in 0..passes {
            let (device, frames, ring, d) = (&self.device, &mut self.frames, &mut self.ring, &mut self.descriptors);
            let card = self.bounce.card.as_ref().expect("made above");
            let (_, out_light, out_depth) = card.out.as_ref().expect("made above");
            c.bounce_again = again.unwrap_or(pass > 0) as u32;
            let at = ring.constants(device, frames, &c)?;
            let views = [
                card.dirs,
                card.objects.as_ref().expect("synced").view,
                card.normals.as_ref().expect("synced").view,
                card.lamps,
                read_head,
                read_light,
                read_depth,
                out_light.view,
                out_depth.view,
            ];
            let table = d.table(device, frames, &views)?;
            let list = &frames.list;
            list.compute_root(&card.root);
            list.pipeline(&card.pso);
            list.compute_constants(0, at);
            list.compute_resource(1, tlas);
            list.compute_table(2, table);
            list.dispatch(count as u32, 1, 1);
            // The new numbers over the slice the lit shading (and the next pass) reads.
            list.barriers(&[
                transition(&out_light.resource, STATE_UNORDERED_ACCESS, STATE_COPY_SOURCE),
                transition(&out_depth.resource, STATE_UNORDERED_ACCESS, STATE_COPY_SOURCE),
                transition(to_light, READ, STATE_COPY_DEST),
                transition(to_depth, READ, STATE_COPY_DEST),
            ]);
            for r in ranges.iter().filter(|r| !r.is_empty()) {
                let (light, depth) = ((PROBE_FLOAT4S * 16) as u64, (OCT * OCT * 8) as u64);
                let at = (HEADER * 16) as u64 + r.start as u64 * light;
                list.copy_buffer(to_light, at, &out_light.resource, at, r.len() as u64 * light);
                let at = r.start as u64 * depth;
                list.copy_buffer(to_depth, at, &out_depth.resource, at, r.len() as u64 * depth);
            }
            list.barriers(&[
                transition(&out_light.resource, STATE_COPY_SOURCE, STATE_UNORDERED_ACCESS),
                transition(&out_depth.resource, STATE_COPY_SOURCE, STATE_UNORDERED_ACCESS),
                transition(to_light, STATE_COPY_DEST, READ),
                transition(to_depth, STATE_COPY_DEST, READ),
            ]);
            // Back on the shared root (the other compute passes bind their tables and constants
            // there), the traced probes' tiles: what the lit shading and the next pass read.
            let list = &self.frames.list;
            list.compute_root(&self.pipes.root);
            for b in 0..super::pipelines::CONSTANT_BUFFERS {
                list.compute_constants(b, self.zeros.address());
            }
            self.bounce_tiles(&ranges)?;
        }
        self.bounce.traced_on_card += count * passes as usize;
        Ok(())
    }

    /// The volume the lit shading reads, as the card holds it now: the
    /// header and harmonics (float4s), then the distance maps (float2s). Waits.
    pub fn bounce_numbers(&mut self) -> Result<Option<VolumeNumbers>, String> {
        self.ready()?;
        let Some((light, depth)) = self.bounce.read_buffers().map(|(l, z)| (l.clone(), z.clone())) else {
            return Ok(None);
        };
        let probes = self.bounce.probes.volume().map_or(0, |v| v.layout.count());
        let sizes = [(HEADER + probes * PROBE_FLOAT4S) * 16, probes * OCT * OCT * 8];
        let mut out = Vec::new();
        for (r, bytes) in [(&light, sizes[0]), (&depth, sizes[1])] {
            let bytes = bytes as u64;
            let back = self.device.resource(HEAP_READBACK, &ResourceDesc::buffer(bytes, 0), STATE_COPY_DEST, None)?;
            let list = &self.frames.list;
            list.barriers(&[transition(r, READ, STATE_COPY_SOURCE)]);
            list.copy_buffer(&back, 0, r, 0, bytes);
            list.barriers(&[transition(r, STATE_COPY_SOURCE, READ)]);
            self.frames.wait_idle(&self.device)?;
            let data = back.map(true)?;
            let mut v = vec![0f32; bytes as usize / 4];
            // SAFETY: the mapped readback buffer holds `bytes` bytes.
            unsafe { std::ptr::copy_nonoverlapping(data, v.as_mut_ptr().cast::<u8>(), bytes as usize) };
            back.unmap();
            out.push(v);
            self.ready()?;
        }
        let depth = out.pop().expect("two");
        Ok(Some((out.pop().expect("two"), depth)))
    }
}

/// A volume's numbers as the card holds them: header and harmonics, distance maps.
pub type VolumeNumbers = (Vec<f32>, Vec<f32>);

/// Writes `bytes` into the ring and says where, from the start of its buffer.
fn ring_write(ring: &mut Ring, device: &Device, frames: &mut Frames, bytes: &[u8]) -> Result<u64, String> {
    Ok(ring.write(device, frames, bytes, 16)?.offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_shader() {
        assert_eq!(std::mem::size_of::<RayConstants>(), 400);
    }

    #[test]
    fn the_shader_reads_the_volume_as_the_lit_shading_does() {
        // bounce_rays.hlsl lights its rays' ends with the lookup the lit shading uses: the same text,
        // from the octahedral mapping to bounce_fill's closing brace.
        let block = |s: &str| {
            let s = s.replace("\r\n", "\n");
            let start = s.find("// volume::oct_encode").expect("the lookup starts");
            let fill = start + s[start..].find("float3 bounce_fill(").expect("bounce_fill follows");
            let end = fill + s[fill..].find("\n}\n").expect("bounce_fill ends") + 2;
            s[start..end].to_string()
        };
        let (lit, rays) = (block(include_str!("../gpu/shaders.hlsl")), block(include_str!("bounce_rays.hlsl")));
        // That both blocks were found: the lookup is about 2,900 bytes.
        assert!(lit.len() > 2500, "{} bytes", lit.len());
        assert_eq!(lit, rays);
    }
}
