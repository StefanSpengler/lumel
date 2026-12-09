//! The sun's shadow traced with hardware ray tracing (DXR 1.1 inline ray
//! queries): a compute pass after the depth prepass sends one ray per pixel
//! toward the sun through the scene's top-level structure (`accel.rs`,
//! rebuilt or refit each frame) and writes the sun's share, 0 or 1, into the
//! same R8 mask the shadow-map pass writes (`ps_shadow_mask`), so the lit
//! pass and everything after it are unchanged. Hard shadows, exact to the
//! triangles: no shadow-map texels, no cascades, no acne bias. Only objects
//! with a full shadow block the rays (`accel::casts_traced_shadow`): one
//! that casts none never did, and a see-through object's lighter shadow
//! isn't traced yet (a hit is all or nothing).
//!
//! A game turns it on per scene (`sun-shadow-rays on`, a scene line or
//! `set scene` from a script: `Environment::sun_shadow_rays`); where it
//! can't run, the sun's shadow maps draw the shadow as on any card, the
//! same scene and no error. `--ray-shadows` turns it on whatever the scene
//! says, and is an error where it can't run ([`D3d12Renderer::set_ray_traced_shadows`]).
//!
//! The shader (`ray_shadows.hlsl`, shader model 6.5) is compiled at build
//! time by the Windows SDK's dxc (`build.rs`); a build without dxc embeds
//! nothing and the pass is off ([`compiled`]). A card without DXR 1.1 can't
//! run it either ([`D3d12Renderer::can_trace_shadows`]). `ray_reference.rs`
//! traces the same rays on the CPU.
//!
//! Root signature (its own; the scene passes keep theirs): b0 the constants,
//! t0 the top-level structure by address, then a table of t1 (the depth),
//! u0 (the mask) and what a cutout's alpha test reads (t2-t17 the images,
//! t40 the material table, t96 the object rows, t98 the corners:
//! `ray_cutout.rs`), with the scene's image sampler at s0. A cutout's
//! instance is non-opaque, so its hits come back to the shader, which keeps
//! them only where the image's alpha (at its full size) reaches the threshold.

use super::usage::{passes, Use};
use super::D3d12Renderer;
use crate::gpu::constants::FrameConstants;
use crate::sys::d3d12::*;

const DXIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cs_ray_shadow.dxil"));
/// The share of the way toward the eye a depth-buffer point moves before its ray leaves,
/// so depth rounding (about 3e-5 of the distance at 50 m) never starts it under its surface.
pub const LIFT: f32 = 2e-4;
/// The farthest a shadow ray looks, in metres.
pub const REACH: f32 = 10_000.0;

/// True when this build carries the ray traced shadow shader (dxc was found at build time).
pub fn compiled() -> bool {
    !DXIL.is_empty() && super::accel_card::compiled()
}

/// `cbuffer RayShadow`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayConstants {
    pub clip_to_world: [f32; 16],
    pub eye: [f32; 3],
    pub lift: f32,
    pub to_sun: [f32; 3],
    pub reach: f32,
    pub origin: [f32; 2],
    pub size: [f32; 2],
}

impl RayConstants {
    /// The constants for a pane drawn with `frame` over `area` (x, y, w, h in pixels).
    pub fn new(frame: &FrameConstants, area: [u32; 4]) -> RayConstants {
        let inverse = invert(&frame.view_proj).unwrap_or([0.0; 16]);
        RayConstants {
            clip_to_world: inverse.map(|v| v as f32),
            eye: frame.eye,
            lift: LIFT,
            to_sun: frame.sun_dir,
            reach: REACH,
            origin: [area[0] as f32, area[1] as f32],
            size: [area[2] as f32, area[3] as f32],
        }
    }
}

/// The inverse of a row-major 4x4 matrix (Gauss-Jordan in f64), `None` if it has none.
pub fn invert(m: &[f32; 16]) -> Option<[f64; 16]> {
    let mut a: [[f64; 8]; 4] = [[0.0; 8]; 4];
    for (r, row) in a.iter_mut().enumerate() {
        for c in 0..4 {
            row[c] = m[r * 4 + c] as f64;
        }
        row[4 + r] = 1.0;
    }
    for c in 0..4 {
        let pivot = (c..4).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs()))?;
        if a[pivot][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, pivot);
        let p = a[c][c];
        a[c].iter_mut().for_each(|v| *v /= p);
        for r in 0..4 {
            if r != c {
                let f = a[r][c];
                let pivot_row = a[c];
                a[r].iter_mut().zip(pivot_row).for_each(|(v, p)| *v -= f * p);
            }
        }
    }
    let mut out = [0.0; 16];
    for r in 0..4 {
        out[r * 4..r * 4 + 4].copy_from_slice(&a[r][4..]);
    }
    Some(out)
}

/// The pass's root signature and pipeline.
pub struct RayShadows {
    root: RootSignature,
    pso: PipelineState,
    /// The constants the last pane traced with (a check traces the same rays on the CPU).
    last: Option<RayConstants>,
}

impl RayShadows {
    pub(super) fn new(device: &Device) -> Result<RayShadows, String> {
        let srv =
            |base_register, count, offset| DescriptorRange { kind: RANGE_SRV, count, base_register, space: 0, offset };
        let ranges = [
            srv(1, 1, 0),
            DescriptorRange { kind: RANGE_UAV, count: 1, base_register: 0, space: 0, offset: 1 },
            // A cutout's alpha test: the image groups, the material table, the object rows, the corners.
            srv(2, 16, 2),
            srv(40, 1, 18),
            srv(96, 1, 19),
            srv(super::ray_cutout::SLOT, 1, 20),
        ];
        let params = [RootParameter::constants(0), RootParameter::resource(0), RootParameter::table(&ranges)];
        // The scene's image sampler (`pipelines.rs`): its full size is all a shadow reads.
        let sampler = StaticSampler {
            filter: crate::sys::d3d11::FILTER_TRILINEAR,
            address_u: crate::sys::d3d11::ADDRESS_WRAP,
            address_v: crate::sys::d3d11::ADDRESS_WRAP,
            address_w: crate::sys::d3d11::ADDRESS_WRAP,
            max_anisotropy: 1,
            comparison: crate::sys::d3d11::COMPARISON_NEVER,
            max_lod: f32::MAX,
            ..Default::default()
        };
        let desc = RootSignatureDesc {
            parameter_count: params.len() as u32,
            parameters: params.as_ptr(),
            sampler_count: 1,
            samplers: &sampler,
            flags: 0,
        };
        let root = device.root_signature(&desc)?;
        let pso = device.compute_pipeline(&root, DXIL)?;
        Ok(RayShadows { root, pso, last: None })
    }
}

impl D3d12Renderer {
    /// Traces the sun's shadow whatever the scene says (`--ray-shadows`), or,
    /// off (the default), as each scene says (`sun-shadow-rays`). On draws the lit view
    /// with the depth prepass and fills the sun's mask by tracing; an error, and nothing
    /// changes, where the card has no DXR 1.1 or the build has no dxc-compiled shader.
    pub fn set_ray_traced_shadows(&mut self, on: bool) -> Result<(), String> {
        if !on {
            self.force_rays = false;
            return Ok(());
        }
        if self.features.raytracing_tier < 11 {
            return Err(format!("{} has no DXR 1.1 (inline ray queries)", self.adapter()));
        }
        if !compiled() {
            return Err("this build has no ray traced shadow shader (dxc wasn't found when it was built)".into());
        }
        self.rays_made()?;
        self.force_rays = true;
        Ok(())
    }

    /// True while the sun's shadow is traced whatever the scene says.
    pub fn ray_traced_shadows(&self) -> bool {
        self.force_rays
    }

    /// True when this card and build can trace the sun's shadow (DXR 1.1 and the dxc-compiled shader).
    pub fn can_trace_shadows(&self) -> bool {
        self.features.raytracing_tier >= 11 && compiled()
    }

    /// The traced shadow's pipeline, made the first time a frame traces.
    pub(super) fn rays_made(&mut self) -> Result<(), String> {
        if self.rays.is_none() {
            self.rays = Some(match self.pipes.traced.shadows.take() {
                Some(r) => r,
                None => RayShadows::new(&self.device)?,
            });
        }
        Ok(())
    }

    /// The constants the last traced pane used, if one was traced.
    pub fn last_rays(&self) -> Option<RayConstants> {
        self.rays.as_ref().and_then(|r| r.last)
    }

    /// Fills the mask over `area` by tracing (after the prepass wrote the depth there).
    pub(super) fn trace_mask(&mut self, frame: &FrameConstants, area: [u32; 4]) -> Result<(), String> {
        let tlas = self.accel.as_ref().and_then(super::accel::Accel::tlas).ok_or("no structure to trace")?;
        self.targets.as_mut().expect("targets exist").mask(&self.device, &mut self.states, &mut self.descriptors)?;
        self.declare(passes::RAY_MASK, true, true);
        let constants = RayConstants::new(frame, area);
        self.rays.as_mut().expect("on").last = Some(constants);
        let at = self.ring.constants(&self.device, &mut self.frames, &constants)?;
        let t = self.targets();
        let d = &self.descriptors;
        // The table's views in range order (a fixed array: a frame allocates nothing).
        let image = |g: usize| self.images.group_views(g).map_or(d.null(super::images::FIRST_SLOT + g), |v| v.0);
        let cuts = self.card_instances.as_ref().and_then(|c| c.cuts.view());
        let views: [CpuHandle; 21] = std::array::from_fn(|k| match k {
            0 => t.depth.read,
            1 => t.mask_write.expect("made with the mask"),
            2..=17 => image(k - 2),
            18 => self.tables.views().0.unwrap_or(d.null(super::tables::SLOT)),
            19 => self.binds.bound(96),
            _ => cuts.unwrap_or(d.null(super::ray_cutout::SLOT as usize)),
        });
        let table = self.descriptors.table(&self.device, &mut self.frames, &views)?;
        let rays = self.rays.as_ref().expect("on");
        let list = &self.frames.list;
        list.compute_root(&rays.root);
        list.pipeline(&rays.pso);
        list.compute_constants(0, at);
        list.compute_resource(1, tlas);
        list.compute_table(2, table);
        list.dispatch(area[2].div_ceil(8), area[3].div_ceil(8), 1);
        // The other compute passes bind their tables and constants on the shared root again
        // (setting it clears every root argument: the constant buffers start as zeros again).
        list.compute_root(&self.pipes.root);
        for b in 0..super::pipelines::CONSTANT_BUFFERS {
            list.compute_constants(b, self.zeros.address());
        }
        Ok(())
    }

    /// The sun's mask (one byte a pixel, 255 lit) and the depth (0 near to 1 far) as the
    /// last frame left them, row by row; `None` for the mask when no pane used it. Waits.
    pub fn mask_and_depth(&mut self) -> Result<(Option<Vec<u8>>, Vec<f32>), String> {
        let depth = self.read_back(self.targets().depth.id, crate::sys::d3d11::FORMAT_R32_TYPELESS, 4)?;
        let depth = depth.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let mask = match self.targets().mask.as_ref().map(|m| m.id) {
            Some(id) => Some(self.read_back(id, super::pipelines::MASK_FORMAT, 1)?),
            None => None,
        };
        Ok((mask, depth))
    }

    /// A target's texels, `bytes` each, row by row (a one-off buffer: for checks, not frames).
    fn read_back(&mut self, id: super::usage::ResourceId, format: u32, bytes: usize) -> Result<Vec<u8>, String> {
        self.ready()?;
        let (w, h) = (self.width(), self.height());
        let desc = ResourceDesc::texture(w as u32, h as u32, 1, 1, format, 0);
        let mut place = [Footprint::default()];
        let total = self.device.footprints(&desc, 0, &mut place);
        let buffer = self.device.resource(HEAP_READBACK, &ResourceDesc::buffer(total, 0), STATE_COPY_DEST, None)?;
        self.states.need(&self.frames.list, &[(id, Use::CopySource)]);
        let from = CopyLocation::level(self.states.get(id), 0);
        self.frames.list.copy_texture(&CopyLocation::placed(&buffer, place[0]), &from);
        self.frames.wait_idle(&self.device)?;
        let data = buffer.map(true)?;
        let pitch = place[0].row_pitch as usize;
        let mut out = Vec::with_capacity(w * h * bytes);
        for y in 0..h {
            // SAFETY: the buffer holds `h` rows of `pitch` bytes, each with `w` texels of `bytes`.
            out.extend_from_slice(unsafe { std::slice::from_raw_parts(data.add(y * pitch), w * bytes) });
        }
        buffer.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constants_match_the_shader_and_inverting_undoes_a_matrix() {
        assert_eq!(std::mem::size_of::<RayConstants>(), 112);
        let m = [2.0, 0.0, 0.0, 1.0, 0.0, 0.5, 0.3, 0.0, 0.0, 0.0, 1.0, -2.0, 0.0, 0.0, -1.0, 0.0];
        let inv = invert(&m).unwrap();
        for r in 0..4 {
            for c in 0..4 {
                let v: f64 = (0..4).map(|k| m[r * 4 + k] as f64 * inv[k * 4 + c]).sum();
                assert!((v - (r == c) as u8 as f64).abs() < 1e-12, "({r}, {c}): {v}");
            }
        }
        assert!(invert(&[0.0; 16]).is_none());
    }
}
