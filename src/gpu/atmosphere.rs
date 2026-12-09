//! The physical sky on the card (`render::sky_view`, `sky-model physical`).
//! The transmittance and multiple-scattering tables are the CPU's own texels
//! (`render::ambient` builds them only when the air changes), uploaded when
//! they change (t71, t72); the sky-view table is marched on the card by
//! `cs_sky_view` into t70, again only when the sun's rounded height, Mie's g
//! or the tables change, so a still sun costs nothing but the lookups. The
//! `Sky` constants (b10) say which sky `haze_color` and `sky_color` draw;
//! with the gradient they say only that. Slots t70 to t72 and b10 are bound
//! once per frame for every pixel shader and nothing else uses them.
//!
//! Aerial perspective (`render::aerial`): `cs_aerial` marches its table into
//! t73 (through u4) together with the sky-view table, from the same inputs,
//! so a camera that moves costs nothing; the lit shader's `aerial` reads it
//! before the fog.

use super::constants::bytes_of;
use super::pipeline::{bytecode, constant_buffer};
use crate::render::aerial::AERIAL;
use crate::render::ambient::SkyLight;
use crate::render::atmosphere::{eye_radius, Tables, MULTI, PER_KM, TRANSMITTANCE};
use crate::render::sky_view::VIEW;
use crate::sys::d3d11::*;
use std::sync::Arc;

/// The slot of the sky-view table; transmittance and multiple scattering are the next two.
pub const SLOT: u32 = 70;
/// The slot of the `Sky` constants.
pub const CONSTANTS_SLOT: u32 = 10;
/// The compute shader's output slot (u0-u4 are the meter's, bloom's, the
/// object scatter's and the card culling's).
const OUT_SLOT: u32 = 5;
/// `cs_aerial`'s output slot.
const AERIAL_OUT_SLOT: u32 = 6;

/// `shaders.hlsl`'s `Sky` constant buffer, byte for byte.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct SkyConstants {
    pub physical: f32,
    pub bottom: f32,
    pub top: f32,
    pub eye: f32,
    pub scale: [f32; 3],
    pub mu_s: f32,
    pub sun: [f32; 3],
    pub disc: f32,
    pub rayleigh: [f32; 3],
    pub rayleigh_height: f32,
    pub ozone: [f32; 3],
    pub mie_height: f32,
    pub albedo: [f32; 3],
    pub mie_g: f32,
    pub mie_scattering: f32,
    pub mie_extinction: f32,
    pub disc_radius: f32,
    /// Km of air per metre to a surface (`aerial::per_metre`); 0: no aerial perspective.
    pub aerial: f32,
    pub ground: [f32; 3],
    pub pad2: f32,
}

impl SkyConstants {
    /// What the shaders need of `light`'s physical sky (`physical` 0 without one).
    pub fn new(light: &SkyLight) -> SkyConstants {
        let Some(p) = &light.physical else { return SkyConstants::default() };
        let a = &p.atmosphere;
        let v = |c: crate::math::Vec3| [c.x, c.y, c.z];
        let (scale, sun) = (p.scale(), a.sun);
        SkyConstants {
            physical: 1.0,
            bottom: a.planet_radius,
            top: a.planet_radius + a.height,
            eye: eye_radius(a),
            scale: v(scale),
            mu_s: p.sun_mu,
            sun: v(sun),
            disc: a.disc_brightness,
            rayleigh: v(a.rayleigh * PER_KM),
            rayleigh_height: a.rayleigh_height,
            ozone: v(a.ozone * PER_KM),
            mie_height: a.mie_height,
            albedo: v(a.ground_albedo),
            mie_g: a.mie_g,
            mie_scattering: a.mie_scattering * PER_KM,
            mie_extinction: a.mie_scattering * PER_KM + a.mie_absorption * PER_KM,
            disc_radius: a.sun_size.max(0.0) * (0.5 * std::f32::consts::PI / 180.0),
            aerial: crate::render::aerial::per_metre(a),
            ground: v(p.ground_sky),
            pad2: 0.0,
        }
    }
}

pub struct GpuSky {
    cs: ComputeShader,
    /// `cs_aerial`, and the aerial-perspective table it marches (t73, written through u4).
    cs_aerial: ComputeShader,
    aerial: (Buffer, ShaderView, UnorderedView),
    constants: Buffer,
    /// Last written constants.
    written: Option<SkyConstants>,
    view: (Buffer, ShaderView, UnorderedView),
    transmittance: (Buffer, ShaderView),
    multi: (Buffer, ShaderView),
    /// The CPU tables last uploaded (kept so the pointer stays theirs).
    tables: Option<Arc<Tables>>,
    /// What the sky-view table was marched for: the tables, the sun height's sine and Mie's g.
    view_key: Option<(usize, u32, u32)>,
    /// How many times the sky-view table was marched (tests count them).
    pub marches: u32,
}

fn table(device: &Device, texels: usize, bind: u32, usage: u32) -> Result<(Buffer, ShaderView), String> {
    let desc = BufferDesc {
        byte_width: (texels * 16) as u32,
        usage,
        bind_flags: bind,
        cpu_access_flags: if usage == USAGE_DYNAMIC { CPU_ACCESS_WRITE } else { 0 },
        ..Default::default()
    };
    let zeros = vec![0u8; texels * 16];
    let buffer = device.buffer(&desc, Some(&zeros))?;
    let view_desc = ShaderViewDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        view_dimension: SRV_DIMENSION_BUFFER,
        union: [0, texels as u32, 0, 0],
    };
    let view = device.shader_view(&buffer.0, Some(&view_desc))?;
    Ok((buffer, view))
}

/// A table the card writes (a compute shader's output) and the pixel shaders read.
fn written_table(device: &Device, texels: usize) -> Result<(Buffer, ShaderView, UnorderedView), String> {
    let (buffer, srv) = table(device, texels, BIND_SHADER_RESOURCE | BIND_UNORDERED_ACCESS, USAGE_DEFAULT)?;
    let uav_desc = UnorderedViewDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        view_dimension: UAV_DIMENSION_BUFFER,
        union: [0, texels as u32, 0],
    };
    let uav = device.unordered_view(&buffer.0, &uav_desc)?;
    Ok((buffer, srv, uav))
}

impl GpuSky {
    pub fn new(device: &Device) -> Result<GpuSky, String> {
        Ok(GpuSky {
            cs: device.compute_shader(bytecode("cs_sky_view"))?,
            cs_aerial: device.compute_shader(bytecode("cs_aerial"))?,
            aerial: written_table(device, AERIAL.0 * AERIAL.1 * AERIAL.2)?,
            constants: constant_buffer(device, std::mem::size_of::<SkyConstants>())?,
            written: None,
            view: written_table(device, VIEW.0 * VIEW.1)?,
            transmittance: table(device, TRANSMITTANCE.0 * TRANSMITTANCE.1, BIND_SHADER_RESOURCE, USAGE_DYNAMIC)?,
            multi: table(device, MULTI * MULTI, BIND_SHADER_RESOURCE, USAGE_DYNAMIC)?,
            tables: None,
            view_key: None,
            marches: 0,
        })
    }

    /// Brings the card's sky up to `light` (already up to date with the
    /// scene): uploads changed tables, marches the sky-view table if its
    /// inputs changed, and binds the constants and tables for the pixel shaders.
    pub fn sync(&mut self, ctx: &Context, light: &SkyLight) -> Result<(), String> {
        let constants = SkyConstants::new(light);
        if self.written != Some(constants) {
            ctx.write_buffer(&self.constants, bytes_of(&constants))?;
            self.written = Some(constants);
        }
        if let Some(p) = &light.physical {
            if !self.tables.as_ref().is_some_and(|t| Arc::ptr_eq(t, &p.tables)) {
                ctx.write_buffer(&self.transmittance.0, texel_bytes(&p.tables.transmittance.texels))?;
                ctx.write_buffer(&self.multi.0, texel_bytes(&p.tables.multi.texels))?;
                self.tables = Some(p.tables.clone());
            }
            let key = (Arc::as_ptr(&p.tables) as usize, p.sun_mu.to_bits(), p.atmosphere.mie_g.to_bits());
            if self.view_key != Some(key) {
                self.march(ctx);
                self.view_key = Some(key);
            }
        }
        ctx.ps_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
        ctx.ps_shader_views(
            SLOT,
            &[Some(&self.view.1), Some(&self.transmittance.1), Some(&self.multi.1), Some(&self.aerial.1)],
        );
        Ok(())
    }

    /// Marches the sky-view and aerial-perspective tables (the constants and tables are up to date).
    fn march(&mut self, ctx: &Context) {
        ctx.ps_shader_views(SLOT, &[None]); // the tables are written now, so not read
        ctx.ps_shader_views(SLOT + 3, &[None]);
        ctx.cs_constant_buffers(CONSTANTS_SLOT, &[&self.constants]);
        ctx.cs_shader_views(SLOT + 1, &[Some(&self.transmittance.1), Some(&self.multi.1)]);
        ctx.cs_unordered_views(OUT_SLOT, &[Some(&self.view.2)]);
        ctx.cs_unordered_views(AERIAL_OUT_SLOT, &[Some(&self.aerial.2)]);
        ctx.cs_shader(Some(&self.cs));
        ctx.dispatch((VIEW.0 as u32).div_ceil(8), (VIEW.1 as u32).div_ceil(8), 1);
        ctx.cs_shader(Some(&self.cs_aerial));
        ctx.dispatch((AERIAL.0 as u32).div_ceil(8), (AERIAL.1 as u32).div_ceil(8), 1);
        ctx.cs_unordered_views(OUT_SLOT, &[None]);
        ctx.cs_unordered_views(AERIAL_OUT_SLOT, &[None]);
        ctx.cs_shader_views(SLOT + 1, &[None, None]);
        ctx.cs_shader(None);
        self.marches += 1;
    }

    /// Card milliseconds per march of the sky-view table, the average of `count` marches back to back.
    pub fn time_march(&mut self, device: &Device, ctx: &Context, count: u32) -> Result<f64, String> {
        let (disjoint, start, end) =
            (device.query(QUERY_TIMESTAMP_DISJOINT)?, device.query(QUERY_TIMESTAMP)?, device.query(QUERY_TIMESTAMP)?);
        ctx.begin(&disjoint);
        ctx.end(&start);
        for _ in 0..count {
            self.march(ctx);
        }
        ctx.end(&end);
        ctx.end(&disjoint);
        let wait = |q: &Query| loop {
            if let Some(t) = ctx.query_data::<u64>(q, true)? {
                return Ok::<u64, String>(t);
            }
        };
        let (a, b) = (wait(&start)?, wait(&end)?);
        let d: TimestampDisjoint = loop {
            if let Some(d) = ctx.query_data(&disjoint, true)? {
                break d;
            }
        };
        ctx.ps_shader_views(SLOT, &[Some(&self.view.1)]);
        ctx.ps_shader_views(SLOT + 3, &[Some(&self.aerial.1)]);
        Ok((b - a) as f64 * 1000.0 / d.frequency.max(1) as f64 / count.max(1) as f64)
    }
}

impl super::GpuRenderer {
    /// How many times the card has marched the sky-view table.
    pub fn sky_marches(&self) -> u32 {
        self.sky.marches
    }

    /// Card milliseconds per sky-view march (`count` back to back, after a frame drew the sky).
    pub fn time_sky_march(&mut self, count: u32) -> Result<f64, String> {
        self.sky.time_march(&self.device, &self.ctx, count)
    }

    /// The card's sky-view table as it is now, row by row (tests hold it to the CPU's).
    pub fn sky_view_texels(&self) -> Result<Vec<[f32; 4]>, String> {
        self.read_table(&self.sky.view.0, VIEW.0 * VIEW.1)
    }

    /// The card's aerial-perspective table as it is now, column by column.
    pub fn sky_aerial_texels(&self) -> Result<Vec<[f32; 4]>, String> {
        self.read_table(&self.sky.aerial.0, AERIAL.0 * AERIAL.1 * AERIAL.2)
    }

    fn read_table(&self, table: &Buffer, texels: usize) -> Result<Vec<[f32; 4]>, String> {
        let desc = BufferDesc {
            byte_width: (texels * 16) as u32,
            usage: USAGE_STAGING,
            cpu_access_flags: CPU_ACCESS_READ,
            ..Default::default()
        };
        let staging = self.device.buffer(&desc, None)?;
        self.ctx.copy_resource(&staging.0, &table.0);
        let mapped = self.ctx.map(&staging.0, MAP_READ)?;
        let floats = unsafe { std::slice::from_raw_parts(mapped.data.cast::<[f32; 4]>(), texels) }.to_vec();
        self.ctx.unmap(&staging.0);
        Ok(floats)
    }
}

fn texel_bytes(texels: &[[f32; 4]]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(texels.as_ptr().cast::<u8>(), std::mem::size_of_val(texels)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_marches_the_same_sky_view_table_as_the_cpu() {
        use crate::render::sky_view::build_view;
        let options = super::super::GpuOptions { software: false, debug: false };
        let mut gpu = super::super::GpuRenderer::headless(64, 36, Default::default(), options).expect("a device");
        let world = crate::demo::World::Demo;
        for height in [5.0f32, -3.0, 0.5, 9.0, 45.0] {
            let mut scene = world.build(None);
            let (s, c) = height.to_radians().sin_cos();
            scene.env.sun_dir = crate::math::Vec3::new(-0.67 * c, s, 0.74 * c).normalize();
            scene.env.atmosphere.physical = true;
            gpu.render(&scene, &world.default_camera(), 1.0).unwrap();
            let card = gpu.sky_view_texels().unwrap();
            let p = gpu.materials.sky.physical.clone().expect("physical");
            let cpu = build_view(&p.atmosphere, &p.tables, p.sun_mu, VIEW, 4);
            let mut worst = (0.0f32, 0);
            for (i, (a, b)) in cpu.texels.iter().zip(&card).enumerate() {
                for k in 0..4 {
                    let d = (a[k] - b[k]).abs() / a[k].abs().max(1e-4);
                    if d > worst.0 {
                        worst = (d, i);
                    }
                }
            }
            let (x, y) = (worst.1 % VIEW.0, worst.1 / VIEW.0);
            let at = (cpu.texels[worst.1], card[worst.1]);
            // Measured: at most 1.6% (a grazing ray just under the horizon), elsewhere far less.
            assert!(
                worst.0 < 0.03,
                "sun {height}: texel ({x}, {y}) off by {:.4}: cpu {:?} card {:?}",
                worst.0,
                at.0,
                at.1
            );
        }
    }

    #[test]
    fn the_card_marches_the_same_aerial_table_as_the_cpu() {
        use crate::render::aerial::{build_aerial, AERIAL_FAR};
        let options = super::super::GpuOptions { software: false, debug: false };
        let mut gpu = super::super::GpuRenderer::headless(64, 36, Default::default(), options).expect("a device");
        let world = crate::demo::World::Demo;
        assert!(hlsl_has(&format!("static const float SKY_AERIAL_FAR = {AERIAL_FAR:.1};")));
        for height in [5.0f32, -3.0, 40.0] {
            let mut scene = world.build(None);
            let (s, c) = height.to_radians().sin_cos();
            scene.env.sun_dir = crate::math::Vec3::new(-0.67 * c, s, 0.74 * c).normalize();
            scene.env.atmosphere.physical = true;
            gpu.render(&scene, &world.default_camera(), 1.0).unwrap();
            let card = gpu.sky_aerial_texels().unwrap();
            let p = gpu.materials.sky.physical.clone().expect("physical");
            let cpu = build_aerial(&p.atmosphere, &p.tables, p.sun_mu, AERIAL, 4);
            let mut worst = (0.0f32, 0);
            for (i, (a, b)) in cpu.texels.iter().zip(&card).enumerate() {
                for k in 0..4 {
                    let d = (a[k] - b[k]).abs() / a[k].abs().max(1e-4);
                    if d > worst.0 {
                        worst = (d, i);
                    }
                }
            }
            let at = (cpu.texels[worst.1], card[worst.1]);
            assert!(
                worst.0 < 0.01,
                "sun {height}: texel {} off by {:.5}: cpu {:?} card {:?}",
                worst.1,
                worst.0,
                at.0,
                at.1
            );
        }
    }

    fn hlsl_has(line: &str) -> bool {
        include_str!("shaders.hlsl").contains(line)
    }

    #[test]
    fn the_sky_writes_through_its_own_unordered_slots_and_nothing_else_shares_one() {
        assert!(hlsl_has(&format!("sky_view_out : register(u{OUT_SLOT})")));
        assert!(hlsl_has(&format!("sky_aerial_out : register(u{AERIAL_OUT_SLOT})")));
        let hlsl = include_str!("shaders.hlsl");
        for slot in [OUT_SLOT, AERIAL_OUT_SLOT] {
            let uses = hlsl.matches(&format!("register(u{slot})")).count();
            assert_eq!(uses, 1, "u{slot} is declared {uses} times");
        }
    }

    #[test]
    fn the_sky_constants_match_the_hlsl_and_the_sizes_too() {
        let hlsl = include_str!("shaders.hlsl");
        let block = hlsl.split("cbuffer Sky").nth(1).and_then(|s| s.split("};").next()).expect("the Sky block");
        let block = block.split_once('{').expect("its fields").1;
        let code: String = block.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
        let floats: usize = code
            .split(';')
            .filter_map(|d| d.split_whitespace().next())
            .map(|ty| match ty {
                "float" => 1,
                "float3" => 3,
                _ => 0,
            })
            .sum();
        assert_eq!(floats * 4, std::mem::size_of::<SkyConstants>());
        for (name, n) in [
            ("SKY_VIEW_W", VIEW.0),
            ("SKY_VIEW_H", VIEW.1),
            ("SKY_VIEW_STEPS", VIEW.2),
            ("SKY_TRANS_W", TRANSMITTANCE.0),
            ("SKY_TRANS_H", TRANSMITTANCE.1),
            ("SKY_MULTI", MULTI),
            ("SKY_AERIAL_W", AERIAL.0),
            ("SKY_AERIAL_H", AERIAL.1),
            ("SKY_AERIAL_D", AERIAL.2),
            ("SKY_AERIAL_STEPS", AERIAL.3),
        ] {
            assert!(hlsl.contains(&format!("static const uint {name} = {n};")), "{name} {n}");
        }
    }
}
