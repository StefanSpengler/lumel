//! The fog's light volume on the card (`render::fog_volume`, its notes):
//! built per pane after the sun's zones and before the lit pass, from the
//! same inputs as the CPU's. `cs_fog_light` works out every slice of every
//! column at once (its own light and optical depth, written through u7
//! into the segments), then `cs_fog_sum` sums each column front to back
//! into the volume (t74), which the lit, see-through and sky shaders read
//! (`fogged`, `ps_sky`). The fog's numbers ride in the `Frame` constants
//! (`constants::fog_rows`; `fog_far` 0: no volume, the shaders take the
//! closed-form fog alone).
//!
//! Both buffers hold the whole picture's grid: a resize or another quality
//! makes them again (the old ones first), smaller as well as bigger, and a
//! frame whose fog needs no volume lets them go.

use super::pipeline::bytecode;
use crate::sys::d3d11::*;

/// The volume's slot for the pixel shaders (the segments' is the next).
pub const SLOT: u32 = 74;
/// The segments' slot for `cs_fog_sum`.
const SEGMENTS_SLOT: u32 = 75;
/// Both passes' output slot (u0-u6: meter, bloom, scatter, culling, sky).
/// Direct3D 12's storage table reaches u7 for it (`gpu12::descriptors::UAVS`).
const OUT_SLOT: u32 = 7;

struct Table {
    buffer: Buffer,
    read: ShaderView,
    write: UnorderedView,
}

fn table(device: &Device, texels: usize) -> Result<Table, String> {
    let desc = BufferDesc {
        byte_width: (texels * 16) as u32,
        usage: USAGE_DEFAULT,
        bind_flags: BIND_SHADER_RESOURCE | BIND_UNORDERED_ACCESS,
        ..Default::default()
    };
    let buffer = device.buffer(&desc, None)?;
    let srv = ShaderViewDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        view_dimension: SRV_DIMENSION_BUFFER,
        union: [0, texels as u32, 0, 0],
    };
    let read = device.shader_view(&buffer.0, Some(&srv))?;
    let uav = UnorderedViewDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        view_dimension: UAV_DIMENSION_BUFFER,
        union: [0, texels as u32, 0],
    };
    let write = device.unordered_view(&buffer.0, &uav)?;
    Ok(Table { buffer, read, write })
}

/// What the light pass reads besides the frame's constants: the sun's
/// zones (maps and numbers), the spot tiles, the lamps' three buffers.
pub struct FogInputs<'a> {
    pub sun: Option<(&'a ShaderView, &'a Buffer)>,
    pub spots: Option<(&'a ShaderView, &'a Buffer)>,
    pub lamps: Option<[Option<&'a ShaderView>; 3]>,
}

pub struct GpuFog {
    light: ComputeShader,
    sum: ComputeShader,
    /// The segments and the volume, and how many texels each holds.
    tables: Option<(Table, Table, usize)>,
}

impl GpuFog {
    pub fn new(device: &Device) -> Result<GpuFog, String> {
        Ok(GpuFog {
            light: device.compute_shader(bytecode("cs_fog_light"))?,
            sum: device.compute_shader(bytecode("cs_fog_sum"))?,
            tables: None,
        })
    }

    /// Builds the volume of a `cols` x `rows` x `slices` grid (the frame's
    /// constants at b0 say the rest) and binds it for the pixel shaders.
    /// The buffers hold `whole` texels, the whole picture's grid (every
    /// pane's fits), made again only when that changes.
    pub fn build(
        &mut self,
        device: &Device,
        ctx: &Context,
        frame: &Buffer,
        ((cols, rows, slices), whole): ((usize, usize, usize), usize),
        inputs: FogInputs,
    ) -> Result<(), String> {
        let texels = whole.max(cols * rows * (slices + 1));
        if self.held() != texels {
            // The old pair goes before the new one is made: unbound first, or the context keeps it.
            ctx.ps_shader_views(SLOT, &[None]);
            self.tables = None;
            self.tables = Some((table(device, texels)?, table(device, texels)?, texels));
        }
        let (segments, volume, _) = self.tables.as_ref().expect("made above");
        ctx.ps_shader_views(SLOT, &[None]);
        ctx.cs_constant_buffers(0, &[frame]);
        if let Some((maps, numbers)) = inputs.sun {
            ctx.cs_shader_views(0, &[Some(maps)]);
            ctx.cs_constant_buffers(super::sun_shadows::CONSTANTS_SLOT, &[numbers]);
        }
        if let Some((maps, numbers)) = inputs.spots {
            ctx.cs_shader_views(super::spot_shadows::SLOT, &[Some(maps)]);
            ctx.cs_constant_buffers(super::spot_shadows::CONSTANTS_SLOT, &[numbers]);
        }
        if let Some(views) = inputs.lamps {
            ctx.cs_shader_views(super::lights::FIRST_SLOT, &views);
        }
        let groups = ((cols as u32).div_ceil(8), (rows as u32).div_ceil(8));
        ctx.cs_unordered_views(OUT_SLOT, &[Some(&segments.write)]);
        ctx.cs_shader(Some(&self.light));
        ctx.dispatch(groups.0, groups.1, slices as u32);
        ctx.cs_unordered_views(OUT_SLOT, &[Some(&volume.write)]);
        ctx.cs_shader_views(SEGMENTS_SLOT, &[Some(&segments.read)]);
        ctx.cs_shader(Some(&self.sum));
        ctx.dispatch(groups.0, groups.1, 1);
        ctx.cs_unordered_views(OUT_SLOT, &[None]);
        ctx.cs_shader_views(SEGMENTS_SLOT, &[None]);
        ctx.cs_shader_views(0, &[None]);
        ctx.cs_shader_views(super::spot_shadows::SLOT, &[None]);
        ctx.cs_shader_views(super::lights::FIRST_SLOT, &[None, None, None]);
        ctx.cs_shader(None);
        ctx.ps_shader_views(SLOT, &[Some(&volume.read)]);
        Ok(())
    }

    /// How many texels each of the two buffers holds (0: none made).
    pub fn held(&self) -> usize {
        self.tables.as_ref().map_or(0, |t| t.2)
    }

    /// The volume as it is now, column by column (tests hold it to the CPU's).
    pub fn texels(&self, device: &Device, ctx: &Context, count: usize) -> Result<Vec<[f32; 4]>, String> {
        let Some((_, volume, held)) = &self.tables else { return Ok(Vec::new()) };
        let count = count.min(*held);
        let desc = BufferDesc {
            byte_width: (held * 16) as u32,
            usage: USAGE_STAGING,
            cpu_access_flags: CPU_ACCESS_READ,
            ..Default::default()
        };
        let staging = device.buffer(&desc, None)?;
        ctx.copy_resource(&staging.0, &volume.buffer.0);
        let mapped = ctx.map(&staging.0, MAP_READ)?;
        let floats = unsafe { std::slice::from_raw_parts(mapped.data.cast::<[f32; 4]>(), count) }.to_vec();
        ctx.unmap(&staging.0);
        Ok(floats)
    }
}

impl super::GpuRenderer {
    /// Builds this pane's light volume (its frame constants are written) for a `size` picture.
    pub(super) fn build_fog(&mut self, env: &crate::scene::Environment, size: (usize, usize)) -> Result<(), String> {
        if self.fog.is_none() {
            self.fog = Some(GpuFog::new(&self.device)?);
        }
        let (cols, rows, slices, _) = crate::render::fog_volume::grid(env, size);
        let (c, r, s, _) = crate::render::fog_volume::grid(env, (self.width(), self.height()));
        let inputs = FogInputs {
            sun: self.sun.as_ref().map(|s| (&s.view, &s.constants)),
            spots: self.spots.as_ref().filter(|_| !self.lights.tiles().is_empty()).map(|s| (&s.view, &s.constants)),
            lamps: self.lights.bound(),
        };
        let fog = self.fog.as_mut().expect("made above");
        fog.build(&self.device, &self.ctx, &self.pipe.frame, ((cols, rows, slices), c * r * (s + 1)), inputs)
    }

    /// Lets go of the volume's buffers when the scene's fog needs none
    /// (`Fog::volume`): a world without it, fog-light and noise off, no density.
    pub(super) fn drop_fog_unless(&mut self, env: &crate::scene::Environment) {
        if !env.fog.volume(env.fog_density) {
            if let Some(f) = self.fog.as_mut().filter(|f| f.tables.is_some()) {
                // Unbound first: the context's own hold would keep the volume on the card.
                self.ctx.ps_shader_views(SLOT, &[None]);
                f.tables = None;
            }
        }
    }

    /// How many texels each of the fog volume's two buffers holds (0: none on the card).
    pub fn fog_held(&self) -> usize {
        self.fog.as_ref().map_or(0, GpuFog::held)
    }

    /// The last light volume the card built, column by column (`count` texels).
    pub fn fog_texels(&self, count: usize) -> Result<Vec<[f32; 4]>, String> {
        match &self.fog {
            Some(f) => f.texels(&self.device, &self.ctx, count),
            None => Ok(Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::scene::{Light, Scene};

    /// The demo in a thick, uneven, lit ground fog, with a shadowed spot and a point light.
    pub fn foggy_demo() -> Scene {
        let mut scene = crate::demo::World::Demo.build(None);
        scene.env.fog_density = 0.06;
        scene.env.fog.light = 2.0;
        scene.env.fog.falloff = 0.2;
        scene.env.fog.noise = 0.5;
        scene.env.fog.noise_size = 3.0;
        scene.env.fog.distance = 30.0;
        let spot = Light::spot(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, -0.2));
        scene.lights.push(Light { brightness: 40.0, range: 12.0, cone: [20.0, 30.0], shadows: true, ..spot });
        scene.lights.push(Light {
            brightness: 8.0,
            range: 6.0,
            volumetric: 3.0,
            ..Light::point(Vec3::new(-3.0, 1.5, 1.0))
        });
        scene
    }

    /// What the context has bound at pixel shader slot `slot` (`PSGetShaderResources`, slot 73);
    /// a binding keeps its view, and so its buffer, alive on the card whatever we hold.
    fn bound(ctx: &Context, slot: u32) -> Option<crate::sys::com::Com> {
        let mut out: *mut std::ffi::c_void = std::ptr::null_mut();
        unsafe {
            crate::com_call!(ctx.0, 73, fn(u32, u32, *mut *mut std::ffi::c_void) -> (), slot, 1, &mut out);
            crate::sys::com::Com::from_raw(out)
        }
    }

    #[test]
    fn once_the_fog_is_off_nothing_on_the_card_holds_its_volume() {
        let settings = crate::render::RenderSettings { threads: 4, ..Default::default() };
        let options = super::super::GpuOptions { software: false, debug: false };
        let mut gpu = super::super::GpuRenderer::headless(320, 180, settings, options).expect("a device");
        let camera = crate::demo::World::Demo.default_camera();
        gpu.render(&foggy_demo(), &camera, 1.0).unwrap();
        assert!(bound(&gpu.ctx, SLOT).is_some(), "drawn: the lit shaders read the volume");
        gpu.render(&crate::demo::World::Demo.build(None), &camera, 1.0).unwrap();
        assert!(gpu.fog_held() == 0 && bound(&gpu.ctx, SLOT).is_none(), "fog off: the volume is let go");
    }

    #[test]
    fn the_card_builds_the_same_light_volume_as_the_cpu() {
        let (w, h) = (96, 54);
        let settings = crate::render::RenderSettings { threads: 4, ..Default::default() };
        let options = super::super::GpuOptions { software: false, debug: false };
        let mut gpu = super::super::GpuRenderer::headless(w, h, settings, options).expect("a device");
        let mut cpu = crate::render::Renderer::with_settings(w, h, settings);
        let scene = foggy_demo();
        let camera = crate::demo::World::Demo.default_camera();
        cpu.render(&scene, &camera, 1.0);
        gpu.render(&scene, &camera, 1.0).unwrap();
        let v = cpu.fog_volume();
        assert!(!v.texels.is_empty(), "the CPU built a volume");
        let card = gpu.fog_texels(v.texels.len()).unwrap();
        let (mut worst, mut at) = (0.0f32, 0);
        for (i, (a, b)) in v.texels.iter().zip(&card).enumerate() {
            for k in 0..4 {
                let d = (a[k] - b[k]).abs() / a[k].abs().max(0.05);
                if d > worst {
                    (worst, at) = (d, i);
                }
            }
        }
        // Measured: under 1% (exp and the shadow lookups' rounding).
        assert!(worst < 0.02, "texel {at} off by {worst}: cpu {:?} card {:?}", v.texels[at], card[at]);
    }

    #[test]
    fn the_fog_writes_through_its_own_slots_and_nothing_else_shares_them() {
        let hlsl = include_str!("shaders.hlsl");
        assert!(hlsl.contains(&format!("fog_out : register(u{OUT_SLOT})")));
        assert!(hlsl.contains(&format!("fog_volume : register(t{SLOT})")));
        assert!(hlsl.contains(&format!("fog_segments : register(t{SEGMENTS_SLOT})")));
        for slot in [format!("u{OUT_SLOT}"), format!("t{SLOT}"), format!("t{SEGMENTS_SLOT}")] {
            let uses = hlsl.matches(&format!("register({slot})")).count();
            assert_eq!(uses, 1, "{slot} is declared {uses} times");
        }
    }
}
