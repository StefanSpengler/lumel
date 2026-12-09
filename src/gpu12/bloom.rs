//! Bloom on Direct3D 12, as `gpu::bloom` draws it on Direct3D 11 (its
//! notes): one RGBA16F texture per level going down and one per level
//! coming back up, made for the whole picture's size, and one dispatch per
//! level and direction (`cs_bloom_down`, `cs_bloom_up`, `cs_bloom_last`)
//! with the same constants (b7), registers (t33, t36, u3) and level sizes
//! (`gpu::bloom::level_sizes`). Each level is in the state table, so a pass
//! reading the one the pass before wrote declares it and gets its barrier.
//! Made on the first frame with bloom and again when the size changes.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::states::States;
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::gpu::bloom::SOURCE_SLOT;
use crate::gpu::bloom::{level_sizes, BloomConstants, CONSTANTS_SLOT, GROUP, LEVEL_FORMAT, LEVEL_SLOT, OUT_SLOT};
use crate::render::bloom::{half_size, level_count, MAX_LEVELS};
use crate::sys::d3d12::*;

/// One level's texture and its two views.
struct Level {
    id: ResourceId,
    read: CpuHandle,
    write: CpuHandle,
}

impl Level {
    fn new(
        device: &Device,
        (states, d): (&mut States, &mut Descriptors),
        (w, h): (usize, usize),
    ) -> Result<Level, String> {
        let desc = ResourceDesc::texture(w as u32, h as u32, 1, 1, LEVEL_FORMAT, RESOURCE_ALLOW_UNORDERED_ACCESS);
        let r = device.resource(HEAP_DEFAULT, &desc, STATE_UNORDERED_ACCESS, None)?;
        let (read, write) = (d.views.take()?, d.views.take()?);
        device.shader_view(Some(&r), &SrvDesc::texture(LEVEL_FORMAT), read);
        let uav = UavDesc { format: LEVEL_FORMAT, dimension: UAV_TEXTURE2D, ..UavDesc::default() };
        device.unordered_view(Some(&r), &uav, write);
        Ok(Level { id: states.add(r, STATE_UNORDERED_ACCESS), read, write })
    }
}

pub struct Bloom {
    /// The picture size the levels were made for.
    size: (u32, u32),
    downs: Vec<Level>,
    ups: Vec<Level>,
}

impl Bloom {
    /// The levels for a `width` x `height` picture.
    pub fn new(
        device: &Device,
        into: (&mut States, &mut Descriptors),
        (width, height): (u32, u32),
    ) -> Result<Bloom, String> {
        let (states, d) = into;
        let (mut downs, mut ups) = (Vec::with_capacity(MAX_LEVELS), Vec::with_capacity(MAX_LEVELS));
        let (mut w, mut h) = (width as usize, height as usize);
        let n = level_count(w, h);
        for k in 0..n {
            (w, h) = half_size(w, h);
            downs.push(Level::new(device, (states, d), (w, h))?);
            // The first level's always: it holds the blurred glow.
            if k + 1 < n || k == 0 {
                ups.push(Level::new(device, (states, d), (w, h))?);
            }
        }
        Ok(Bloom { size: (width, height), downs, ups })
    }

    pub fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size
    }

    /// Hands every level to the retire list and gives their views back.
    pub fn release(self, states: &mut States, d: &mut Descriptors, frames: &mut Frames) {
        for l in self.downs.into_iter().chain(self.ups) {
            d.views.give(l.read);
            d.views.give(l.write);
            states.remove(l.id, frames);
        }
    }
}

/// A level by where it is: the light (the source of the first pass), or a level going down or up.
#[derive(Clone, Copy)]
enum At {
    Light,
    Down(usize),
    Up(usize),
}

impl D3d12Renderer {
    /// Draws the glow of the pane at `origin` of size `size` in the light,
    /// with `radius`. Returns the first level's view and size, for `ps_tone` (t34).
    pub(super) fn draw_bloom(
        &mut self,
        (origin, size): ((u32, u32), (u32, u32)),
        radius: f32,
    ) -> Result<(CpuHandle, ResourceId, (u32, u32)), String> {
        let (n, sizes) = level_sizes(size);
        for k in 1..=n {
            let (source, at) = if k == 1 { (At::Light, origin) } else { (At::Down(k - 2), (0, 0)) };
            self.bloom_pass("cs_bloom_down", (source, at, sizes[k - 1]), None, (At::Down(k - 1), sizes[k]), 0.0)?;
        }
        // Fine level k from level k + 1: its down texture if the smallest, else its up one.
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
        // The first level, blurred; with no level below, itself mixed with nothing (radius 0).
        let (below, from, r) = if n > 1 { (coarse(1), sizes[2], radius) } else { (At::Down(0), sizes[1], 0.0) };
        self.bloom_pass("cs_bloom_last", (below, (0, 0), from), Some(At::Down(0)), (At::Up(0), sizes[1]), r)?;
        self.binds.uav(&self.descriptors, OUT_SLOT as usize, None);
        self.binds.srv(&self.descriptors, SOURCE_SLOT as usize, None);
        self.binds.srv(&self.descriptors, LEVEL_SLOT as usize, None);
        let glow = &self.bloom.as_ref().expect("made by tone_map").ups[0];
        Ok((glow.read, glow.id, sizes[1]))
    }

    /// The resource and the shader view of `at`.
    fn bloom_level(&self, at: At) -> (ResourceId, CpuHandle, Option<CpuHandle>) {
        let b = self.bloom.as_ref().expect("made by tone_map");
        match at {
            At::Light => (self.targets().light.id, self.targets().light.read, None),
            At::Down(k) => (b.downs[k].id, b.downs[k].read, Some(b.downs[k].write)),
            At::Up(k) => (b.ups[k].id, b.ups[k].read, Some(b.ups[k].write)),
        }
    }

    /// One level: `source` (its corner `at` and `from` its size), mixed with
    /// `level` if given, into `out` of size `to`.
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
        let constants = self.ring.constants(&self.device, &mut self.frames, &c)?;
        let (source_id, source_read, _) = self.bloom_level(source);
        let (out_id, _, out_write) = self.bloom_level(out);
        let level = level.map(|l| self.bloom_level(l));
        let mut accesses = [(source_id, Use::ShaderRead), (out_id, Use::Storage), (source_id, Use::ShaderRead)];
        if let Some((id, _, _)) = level {
            accesses[2] = (id, Use::ShaderRead);
        }
        self.states.need(&self.frames.list, &accesses);
        self.binds.srv(&self.descriptors, SOURCE_SLOT as usize, Some(source_read));
        self.binds.srv(&self.descriptors, LEVEL_SLOT as usize, level.map(|l| l.1));
        self.binds.uav(&self.descriptors, OUT_SLOT as usize, out_write);
        self.flush_compute()?;
        let pso = self.pipes.compute(&self.device, entry)?;
        let list = &self.frames.list;
        list.pipeline(pso);
        list.compute_constants(CONSTANTS_SLOT, constants);
        list.dispatch(to.0.div_ceil(GROUP), to.1.div_ceil(GROUP), 1);
        Ok(())
    }
}
