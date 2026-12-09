//! The physical sky, as `gpu12/sky.rs`: the `Sky` constants (b10, in the
//! ring each frame), the CPU's transmittance and multiple-scattering tables
//! (t71, t72, copied in when the air changes), and the sky-view table
//! `cs_sky_view` marches into (t70 / u5) with the aerial-perspective table
//! `cs_aerial` marches beside it (t73 / u6), only when the sun's height,
//! Mie's g or the tables change. One typed view per table serves both
//! reading and writing.

use super::binds::{Constants, View};
use super::context::{Buffer, Gpu};
use super::images::upload_buffer;
use super::memory::Usage;
use super::tables::{COPY, READERS};
use super::VulkanRenderer;
use crate::gpu::atmosphere::{SkyConstants, SLOT};
use crate::render::aerial::AERIAL;
use crate::render::ambient::SkyLight;
use crate::render::atmosphere::{Tables, MULTI, TRANSMITTANCE};
use crate::render::sky_view::VIEW;
use crate::sys::vulkan::*;
use std::sync::Arc;

pub const SKY_B: usize = 10;
/// The marches' storage registers.
const OUT: usize = 5;
const AERIAL_OUT: usize = 6;

pub struct Sky {
    view: (Buffer, Handle),
    aerial: (Buffer, Handle),
    transmittance: (Buffer, Handle),
    multi: (Buffer, Handle),
    tables: Option<Arc<Tables>>,
    view_key: Option<(usize, u32, u32)>,
    /// How many times the sky-view table was marched (tests count them).
    pub marches: u32,
}

/// A float4 table of `texels` in video memory and its typed view.
fn table(gpu: &mut Gpu, texels: usize, usage: u32) -> Result<(Buffer, Handle), String> {
    let bytes = texels as u64 * 16;
    let b = gpu.buffer(bytes, BUFFER_UNIFORM_TEXEL | BUFFER_TRANSFER_DST | usage, Usage::Device)?;
    match gpu.device.buffer_view(b.handle, FORMAT_R32G32B32A32_SFLOAT, 0, bytes) {
        Ok(v) => Ok((b, v)),
        Err(e) => {
            gpu.free_buffer(b);
            Err(e)
        }
    }
}

impl Sky {
    pub fn new(gpu: &mut Gpu) -> Result<Sky, String> {
        let mut made: Vec<(Buffer, Handle)> = Vec::new();
        let sizes = [
            (VIEW.0 * VIEW.1, BUFFER_STORAGE_TEXEL),
            (AERIAL.0 * AERIAL.1 * AERIAL.2, BUFFER_STORAGE_TEXEL),
            (TRANSMITTANCE.0 * TRANSMITTANCE.1, 0),
            (MULTI * MULTI, 0),
        ];
        for (texels, usage) in sizes {
            match table(gpu, texels, usage) {
                Ok(t) => made.push(t),
                Err(e) => {
                    for (b, v) in made {
                        gpu.retire(Kind::BufferView, v);
                        gpu.retire_buffer(b);
                    }
                    return Err(e);
                }
            }
        }
        let mut it = made.into_iter();
        let mut next = || it.next().expect("four made");
        Ok(Sky {
            view: next(),
            aerial: next(),
            transmittance: next(),
            multi: next(),
            tables: None,
            view_key: None,
            marches: 0,
        })
    }

    pub fn release(self, gpu: &mut Gpu) {
        for (b, v) in [self.view, self.aerial, self.transmittance, self.multi] {
            gpu.retire(Kind::BufferView, v);
            gpu.retire_buffer(b);
        }
    }
}

impl VulkanRenderer {
    /// Brings the card's sky up to the scene's light and binds it for every shader after:
    /// the constants on b10, the tables on t70..t73.
    pub(super) fn sync_sky(&mut self) -> Result<(), String> {
        let light: SkyLight = self.tables.as_ref().expect("made with the renderer").sky.clone();
        let constants = SkyConstants::new(&light);
        let at = self.ring.constants(&mut self.gpu, &constants)?;
        self.binds.cbv(SKY_B, Some(Constants::ring(at)));
        let mut sky = self.sky.take().expect("made with the renderer");
        let result = (|| {
            if let Some(p) = &light.physical {
                if !sky.tables.as_ref().is_some_and(|t| Arc::ptr_eq(t, &p.tables)) {
                    self.end_rendering();
                    self.gpu.barrier(&[MemoryBarrier2::new((READERS.0, 0), COPY)], &[])?;
                    for (target, texels) in
                        [(&sky.transmittance.0, &p.tables.transmittance.texels), (&sky.multi.0, &p.tables.multi.texels)]
                    {
                        let bytes = super::as_bytes(texels);
                        let staging = upload_buffer(&mut self.gpu, bytes, BUFFER_TRANSFER_SRC)?;
                        self.copy_buffer((target.handle, 0), (staging.handle, 0), bytes.len() as u64)?;
                        self.gpu.retire_buffer(staging);
                    }
                    self.gpu.barrier(&[MemoryBarrier2::new(COPY, READERS)], &[])?;
                    sky.tables = Some(p.tables.clone());
                }
                let key = (Arc::as_ptr(&p.tables) as usize, p.sun_mu.to_bits(), p.atmosphere.mie_g.to_bits());
                if sky.view_key != Some(key) {
                    self.march_view(&sky)?;
                    sky.view_key = Some(key);
                    sky.marches += 1;
                }
            }
            let views = [sky.view.1, sky.transmittance.1, sky.multi.1, sky.aerial.1];
            for (i, v) in views.into_iter().enumerate() {
                self.binds.srv(SLOT as usize + i, View::Texel(v));
            }
            Ok(())
        })();
        self.sky = Some(sky);
        result
    }

    /// Marches the sky-view and aerial tables (constants bound, tables up to date).
    fn march_view(&mut self, sky: &Sky) -> Result<(), String> {
        let slot = SLOT as usize;
        self.binds.srv(slot, View::None); // written now, so not read
        self.binds.srv(slot + 1, View::Texel(sky.transmittance.1));
        self.binds.srv(slot + 2, View::Texel(sky.multi.1));
        self.binds.srv(slot + 3, View::None);
        self.binds.uav(OUT, View::Texel(sky.view.1));
        self.binds.uav(AERIAL_OUT, View::Texel(sky.aerial.1));
        self.end_rendering();
        let storage = (STAGE2_COMPUTE_SHADER, ACCESS2_SHADER_WRITE);
        self.gpu.barrier(&[MemoryBarrier2::new((READERS.0, 0), storage)], &[])?;
        self.compute("cs_sky_view")?;
        self.dispatch((VIEW.0 as u32).div_ceil(8), (VIEW.1 as u32).div_ceil(8), 1)?;
        self.compute("cs_aerial")?;
        self.dispatch((AERIAL.0 as u32).div_ceil(8), (AERIAL.1 as u32).div_ceil(8), 1)?;
        self.gpu.barrier(&[MemoryBarrier2::new(storage, READERS)], &[])?;
        self.binds.uav(OUT, View::None);
        self.binds.uav(AERIAL_OUT, View::None);
        Ok(())
    }

    /// How many times the card has marched the sky-view table.
    pub fn sky_marches(&self) -> u32 {
        self.sky.as_ref().map_or(0, |s| s.marches)
    }
}
