//! The physical sky on Direct3D 12, as `gpu::atmosphere` has it on Direct3D
//! 11: the `Sky` constants (b10, root parameter `SKY_ROOT`, written to the
//! ring each frame), the CPU's transmittance and multiple-scattering tables
//! (t71, t72, copied in when the air changes), and the sky-view table
//! `cs_sky_view` marches into (t70, through u5) with the aerial-perspective
//! table `cs_aerial` marches beside it (t73, through u6), only when the
//! sun's height, Mie's g or the tables change. The buffers keep their own
//! states: readable by every shader, a copy target or the march's storage
//! just for the moment that needs it.

use super::descriptors::{Binds, Descriptors};
use super::frames::Frames;
use super::images::upload_buffer;
use super::meshes::transition;
use super::pipelines::{Pipelines, SKY_ROOT};
use super::ring::Ring;
use crate::gpu::atmosphere::{SkyConstants, SLOT};
use crate::render::aerial::AERIAL;
use crate::render::ambient::SkyLight;
use crate::render::atmosphere::{Tables, MULTI, TRANSMITTANCE};
use crate::render::sky_view::VIEW;
use crate::sys::d3d12::*;
use crate::sys::dxgi::FORMAT_R32G32B32A32_FLOAT;
use std::sync::Arc;

const READ: u32 = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;
/// The marches' storage registers (u5, u6: u0-u4 are the meter's, bloom's,
/// the object scatter's and the card culling's).
const OUT: usize = crate::gpu::atmosphere::OUT_SLOT as usize;
const AERIAL_OUT: usize = crate::gpu::atmosphere::AERIAL_OUT_SLOT as usize;

pub struct Sky {
    /// The sky-view table: the buffer, its shader view and its storage view.
    view: (Resource, CpuHandle, CpuHandle),
    /// The aerial-perspective table, the same way.
    aerial: (Resource, CpuHandle, CpuHandle),
    transmittance: (Resource, CpuHandle),
    multi: (Resource, CpuHandle),
    /// The CPU tables last copied in, and what the view table was marched for.
    tables: Option<Arc<Tables>>,
    view_key: Option<(usize, u32, u32)>,
    /// How many times the sky-view table was marched (tests count them).
    pub marches: u32,
}

/// A float4 buffer of `texels` in the card's memory, readable, and its view.
fn table(device: &Device, d: &mut Descriptors, texels: usize, flags: u32) -> Result<(Resource, CpuHandle), String> {
    let r = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(texels as u64 * 16, flags), READ, None)?;
    let view = d.views.take()?;
    device.shader_view(Some(&r), &SrvDesc::buffer(FORMAT_R32G32B32A32_FLOAT, 0, texels as u32), view);
    Ok((r, view))
}

/// A table a compute shader writes and every shader reads: the buffer, its shader view, its storage view.
fn written_table(
    device: &Device,
    d: &mut Descriptors,
    texels: usize,
) -> Result<(Resource, CpuHandle, CpuHandle), String> {
    let (buffer, read) = table(device, d, texels, RESOURCE_ALLOW_UNORDERED_ACCESS)?;
    let write = d.views.take()?;
    let desc = UavDesc {
        format: FORMAT_R32G32B32A32_FLOAT,
        dimension: UAV_BUFFER,
        count: texels as u32,
        ..UavDesc::default()
    };
    device.unordered_view(Some(&buffer), &desc, write);
    Ok((buffer, read, write))
}

impl Sky {
    pub fn new(device: &Device, d: &mut Descriptors) -> Result<Sky, String> {
        Ok(Sky {
            view: written_table(device, d, VIEW.0 * VIEW.1)?,
            aerial: written_table(device, d, AERIAL.0 * AERIAL.1 * AERIAL.2)?,
            transmittance: table(device, d, TRANSMITTANCE.0 * TRANSMITTANCE.1, 0)?,
            multi: table(device, d, MULTI * MULTI, 0)?,
            tables: None,
            view_key: None,
            marches: 0,
        })
    }

    /// Brings the card's sky up to `light` and binds it for every shader after: the
    /// constants on `SKY_ROOT` (graphics), the tables on t70..t72. On a list with the
    /// shared root signature set.
    pub fn sync(
        &mut self,
        device: &Device,
        (frames, ring, d, binds): (&mut Frames, &mut Ring, &mut Descriptors, &mut Binds),
        (pipes, light): (&mut Pipelines, &SkyLight),
    ) -> Result<(), String> {
        let constants = SkyConstants::new(light);
        let at = ring.constants(device, frames, &constants)?;
        if let Some(p) = &light.physical {
            if !self.tables.as_ref().is_some_and(|t| Arc::ptr_eq(t, &p.tables)) {
                for ((target, _), texels) in
                    [(&self.transmittance, &p.tables.transmittance.texels), (&self.multi, &p.tables.multi.texels)]
                {
                    let staging = upload_buffer(device, super::as_bytes(texels))?;
                    frames.list.barriers(&[transition(target, READ, STATE_COPY_DEST)]);
                    frames.list.copy_buffer(target, 0, &staging, 0, std::mem::size_of_val(texels.as_slice()) as u64);
                    frames.list.barriers(&[transition(target, STATE_COPY_DEST, READ)]);
                    frames.retire(staging.0);
                }
                self.tables = Some(p.tables.clone());
            }
            let key = (Arc::as_ptr(&p.tables) as usize, p.sun_mu.to_bits(), p.atmosphere.mie_g.to_bits());
            if self.view_key != Some(key) {
                self.march_view(device, (frames, d, binds), (pipes, at))?;
                self.view_key = Some(key);
            }
        }
        frames.list.graphics_constants(SKY_ROOT, at);
        let views = [self.view.1, self.transmittance.1, self.multi.1, self.aerial.1];
        for (i, v) in views.into_iter().enumerate() {
            binds.srv(d, SLOT as usize + i, Some(v));
        }
        Ok(())
    }

    /// Marches the sky-view table (constants at `at`, tables up to date).
    fn march_view(
        &mut self,
        device: &Device,
        (frames, d, binds): (&mut Frames, &mut Descriptors, &mut Binds),
        (pipes, at): (&mut Pipelines, u64),
    ) -> Result<(), String> {
        let slot = SLOT as usize;
        binds.srv(d, slot, None); // written now, so not read
        binds.srv(d, slot + 1, Some(self.transmittance.1));
        binds.srv(d, slot + 2, Some(self.multi.1));
        binds.srv(d, slot + 3, None);
        binds.uav(d, OUT, Some(self.view.2));
        binds.uav(d, AERIAL_OUT, Some(self.aerial.2));
        let tables = binds.tables(device, d, frames)?;
        let (list, view, aerial) = (&frames.list, &self.view.0, &self.aerial.0);
        list.barriers(&[
            transition(view, READ, STATE_UNORDERED_ACCESS),
            transition(aerial, READ, STATE_UNORDERED_ACCESS),
        ]);
        list.pipeline(pipes.compute(device, "cs_sky_view")?);
        list.compute_constants(SKY_ROOT, at);
        tables.compute(list);
        list.dispatch((VIEW.0 as u32).div_ceil(8), (VIEW.1 as u32).div_ceil(8), 1);
        list.pipeline(pipes.compute(device, "cs_aerial")?);
        list.dispatch((AERIAL.0 as u32).div_ceil(8), (AERIAL.1 as u32).div_ceil(8), 1);
        list.barriers(&[
            transition(view, STATE_UNORDERED_ACCESS, READ),
            transition(aerial, STATE_UNORDERED_ACCESS, READ),
        ]);
        binds.uav(d, OUT, None);
        binds.uav(d, AERIAL_OUT, None);
        self.marches += 1;
        Ok(())
    }
}

impl super::D3d12Renderer {
    /// How many times the card has marched the sky-view table.
    pub fn sky_marches(&self) -> u32 {
        self.sky.marches
    }

    /// The card's sky-view table as it is now, row by row (tests hold it to the CPU's). Waits.
    pub fn sky_view_texels(&mut self) -> Result<Vec<[f32; 4]>, String> {
        self.read_float4s(|r| Some(&r.sky.view.0), VIEW.0 * VIEW.1)
    }

    /// The card's aerial-perspective table as it is now, column by column. Waits.
    pub fn sky_aerial_texels(&mut self) -> Result<Vec<[f32; 4]>, String> {
        self.read_float4s(|r| Some(&r.sky.aerial.0), AERIAL.0 * AERIAL.1 * AERIAL.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest difference of `card` from `cpu`, relative (with `floor` for values near
    /// zero), and where.
    fn worst(cpu: &[[f32; 4]], card: &[[f32; 4]], floor: f32) -> (f32, usize) {
        assert_eq!(cpu.len(), card.len(), "the whole table came back");
        let mut worst = (0.0f32, 0);
        for (i, (a, b)) in cpu.iter().zip(card).enumerate() {
            for k in 0..4 {
                let d = (a[k] - b[k]).abs() / a[k].abs().max(floor);
                if d > worst.0 {
                    worst = (d, i);
                }
            }
        }
        worst
    }

    /// The demo with the physical sky, the sun `height` degrees up.
    fn sky_scene(height: f32) -> crate::scene::Scene {
        let mut scene = crate::demo::World::Demo.build(None);
        let (s, c) = height.to_radians().sin_cos();
        scene.env.sun_dir = crate::math::Vec3::new(-0.67 * c, s, 0.74 * c).normalize();
        scene.env.atmosphere.physical = true;
        scene
    }

    #[test]
    fn the_card_marches_the_same_sky_view_table_as_the_cpu() {
        use crate::render::sky_view::build_view;
        // A Direct3D 12 device on the card: kept apart from the Vulkan tests (the driver hangs).
        let _apart = crate::gpuvk::tests::apart(true);
        let mut gpu = super::super::D3d12Renderer::headless(64, 36, Default::default(), false).expect("a device");
        let camera = crate::demo::World::Demo.default_camera();
        for height in [5.0f32, -3.0, 0.5, 9.0, 45.0] {
            gpu.render(&sky_scene(height), &camera, 1.0).unwrap();
            let card = gpu.sky_view_texels().unwrap();
            let p = gpu.tables.sky.physical.clone().expect("physical");
            let cpu = build_view(&p.atmosphere, &p.tables, p.sun_mu, VIEW, 4);
            let (off, i) = worst(&cpu.texels, &card, 1e-4);
            let (x, y) = (i % VIEW.0, i / VIEW.0);
            // Measured: at most 1.6% (a grazing ray just under the horizon), elsewhere far less.
            let (a, b) = (cpu.texels[i], card[i]);
            assert!(off < 0.03, "sun {height}: texel ({x}, {y}) off by {off:.4}: cpu {a:?} card {b:?}");
        }
    }

    #[test]
    fn the_card_marches_the_same_aerial_table_as_the_cpu() {
        use crate::render::aerial::{build_aerial, AERIAL_FAR};
        let hlsl = include_str!("../gpu/shaders.hlsl");
        assert!(hlsl.contains(&format!("static const float SKY_AERIAL_FAR = {AERIAL_FAR:.1};")));
        let _apart = crate::gpuvk::tests::apart(true);
        let mut gpu = super::super::D3d12Renderer::headless(64, 36, Default::default(), false).expect("a device");
        let camera = crate::demo::World::Demo.default_camera();
        for height in [5.0f32, -3.0, 40.0] {
            gpu.render(&sky_scene(height), &camera, 1.0).unwrap();
            let card = gpu.sky_aerial_texels().unwrap();
            let p = gpu.tables.sky.physical.clone().expect("physical");
            let cpu = build_aerial(&p.atmosphere, &p.tables, p.sun_mu, AERIAL, 4);
            let (off, i) = worst(&cpu.texels, &card, 1e-4);
            let (a, b) = (cpu.texels[i], card[i]);
            assert!(off < 0.01, "sun {height}: texel {i} off by {off:.5}: cpu {a:?} card {b:?}");
        }
    }
}
