//! Bloom, as `gpu12/bloom.rs`: one RGBA16F image per level going down and
//! one per level coming back up, made for the whole picture's size, one
//! dispatch per level and direction (`cs_bloom_down`, `cs_bloom_up`,
//! `cs_bloom_last`) with the same constants (b7), registers (t33, t36, u3)
//! and level sizes. Each level is in the state table, so a pass reading the
//! one before declares it and gets its barrier.

use super::binds::{Constants, View};
use super::context::Gpu;
use super::states::States;
use super::VulkanRenderer;
use crate::gpu::bloom::SOURCE_SLOT;
use crate::gpu::bloom::{level_sizes, BloomConstants, CONSTANTS_SLOT, GROUP, LEVEL_SLOT, OUT_SLOT};
use crate::gpu12::usage::{ResourceId, Use};
use crate::render::bloom::{half_size, level_count, MAX_LEVELS};
use crate::sys::vulkan::*;

#[derive(Clone, Copy)]
struct Level {
    id: ResourceId,
    view: Handle,
}

impl Level {
    fn new(gpu: &mut Gpu, states: &mut States, (w, h): (usize, usize)) -> Result<Level, String> {
        let info =
            ImageCreateInfo::new_2d(FORMAT_R16G16B16A16_FLOAT, (w as u32, h as u32), 1, IMAGE_STORAGE | IMAGE_SAMPLED);
        let image = gpu.image(&info, VIEW_TYPE_2D, ASPECT_COLOR)?;
        let view = image.view;
        Ok(Level { id: states.add_image(image, ASPECT_COLOR), view })
    }
}

pub struct Bloom {
    size: (u32, u32),
    downs: Vec<Level>,
    ups: Vec<Level>,
}

impl Bloom {
    /// The levels for a `width` x `height` picture.
    pub fn new(gpu: &mut Gpu, states: &mut States, (width, height): (u32, u32)) -> Result<Bloom, String> {
        let mut b =
            Bloom { size: (width, height), downs: Vec::with_capacity(MAX_LEVELS), ups: Vec::with_capacity(MAX_LEVELS) };
        let (mut w, mut h) = (width as usize, height as usize);
        let n = level_count(w, h);
        for k in 0..n {
            (w, h) = half_size(w, h);
            let made = Level::new(gpu, states, (w, h)).and_then(|down| {
                b.downs.push(down);
                // The first level's up is always made: it holds the blurred glow.
                if k + 1 < n || k == 0 {
                    b.ups.push(Level::new(gpu, states, (w, h))?);
                }
                Ok(())
            });
            if let Err(e) = made {
                b.release(states, gpu);
                return Err(e);
            }
        }
        Ok(b)
    }

    pub fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size
    }

    pub fn release(self, states: &mut States, gpu: &mut Gpu) {
        for l in self.downs.into_iter().chain(self.ups) {
            states.remove(l.id, gpu);
        }
    }
}

#[derive(Clone, Copy)]
enum At {
    Light,
    Down(usize),
    Up(usize),
}

impl VulkanRenderer {
    /// Draws the glow of the pane at `origin` of size `size` in the light, with `radius`.
    /// Returns the first level's view, entry and size, for `ps_tone` (t34).
    pub(super) fn draw_bloom(
        &mut self,
        (origin, size): ((u32, u32), (u32, u32)),
        radius: f32,
    ) -> Result<(Handle, ResourceId, (u32, u32)), String> {
        let (n, sizes) = level_sizes(size);
        for k in 1..=n {
            let (source, at) = if k == 1 { (At::Light, origin) } else { (At::Down(k - 2), (0, 0)) };
            self.bloom_pass("cs_bloom_down", (source, at, sizes[k - 1]), None, (At::Down(k - 1), sizes[k]), 0.0)?;
        }
        let coarse = |k: usize| if k + 1 == n { At::Down(k) } else { At::Up(k) };
        for k in (2..n).rev() {
            let level = Some(At::Down(k - 1));
            self.bloom_pass(
                "cs_bloom_up",
                (coarse(k), (0, 0), sizes[k + 1]),
                level,
                (At::Up(k - 1), sizes[k]),
                radius,
            )?;
        }
        let (below, from, r) = if n > 1 { (coarse(1), sizes[2], radius) } else { (At::Down(0), sizes[1], 0.0) };
        self.bloom_pass("cs_bloom_last", (below, (0, 0), from), Some(At::Down(0)), (At::Up(0), sizes[1]), r)?;
        self.binds.uav(OUT_SLOT as usize, View::None);
        self.binds.srv(SOURCE_SLOT as usize, View::None);
        self.binds.srv(LEVEL_SLOT as usize, View::None);
        let glow = self.bloom.as_ref().expect("made by tone_map").ups[0];
        Ok((glow.view, glow.id, sizes[1]))
    }

    fn bloom_level(&self, at: At) -> Level {
        let b = self.bloom.as_ref().expect("made by tone_map");
        match at {
            At::Light => Level { id: self.targets_ref().light.id, view: self.targets_ref().light.view },
            At::Down(k) => b.downs[k],
            At::Up(k) => b.ups[k],
        }
    }

    fn bloom_pass(
        &mut self,
        entry: &'static str,
        (source, at, from): (At, (u32, u32), (u32, u32)),
        level: Option<At>,
        (out, to): (At, (u32, u32)),
        radius: f32,
    ) -> Result<(), String> {
        let c = BloomConstants {
            origin: [at.0 as i32, at.1 as i32],
            size: [from.0, from.1],
            radius,
            to: [to.0, to.1],
            pad: 0.0,
        };
        let constants = self.ring.constants(&mut self.gpu, &c)?;
        let (source, out) = (self.bloom_level(source), self.bloom_level(out));
        let level = level.map(|l| self.bloom_level(l));
        let mut accesses = vec![(source.id, Use::ShaderRead), (out.id, Use::Storage)];
        if let Some(l) = level {
            accesses.push((l.id, Use::ShaderRead));
        }
        self.need(&accesses)?;
        let read = |v: Handle| View::Image(v, LAYOUT_SHADER_READ_ONLY);
        self.binds.srv(SOURCE_SLOT as usize, read(source.view));
        self.binds.srv(LEVEL_SLOT as usize, level.map_or(View::None, |l| read(l.view)));
        self.binds.uav(OUT_SLOT as usize, View::Image(out.view, LAYOUT_GENERAL));
        self.binds.cbv(CONSTANTS_SLOT as usize, Some(Constants::ring(constants)));
        self.compute(entry)?;
        self.dispatch(to.0.div_ceil(GROUP), to.1.div_ceil(GROUP), 1)
    }
}
