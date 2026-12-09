//! The textures a frame is drawn into, as `gpu::targets` has them: the
//! scene's light (RGBA16F), its display colors (RGBA8), its depth (D32, also
//! read by the particles), the sun's shadow mask (R8, with the prepass), and
//! the output (an offscreen RGBA8 texture). All are in the state table
//! (`states.rs`), so each pass's declaration moves them between uses. Made
//! again on resize; the old ones are released once the card is past them.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::pipelines::{COLOR_FORMAT, DEPTH_FORMAT, LIGHT_FORMAT, MASK_FORMAT};
use super::states::States;
use super::usage::ResourceId;
use crate::sys::d3d11::{FORMAT_R32_FLOAT, FORMAT_R32_TYPELESS};
use crate::sys::d3d12::*;

/// A texture with the views passes use: a target (render or depth) and a shader view.
pub struct Target {
    pub id: ResourceId,
    pub draw: CpuHandle,
    pub read: CpuHandle,
}

pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub light: Target,
    pub colors: Target,
    pub depth: Target,
    pub output: Target,
    /// The depth as a target that is only tested (for passes that also sample it).
    pub depth_read_only: CpuHandle,
    /// The sun's share per pixel, made the first time the prepass runs.
    pub mask: Option<Target>,
    /// The mask's unordered access view (the ray traced shadow writes it).
    pub mask_write: Option<CpuHandle>,
    /// Ambient occlusion before and after its blur (R8, `gpu::ao`), made the first time it draws.
    pub ao: Option<(Target, Target)>,
}

pub(super) fn color(
    device: &Device,
    s: &mut States,
    d: &mut Descriptors,
    (w, h): (u32, u32),
    (format, flags): (u32, u32),
) -> Result<Target, String> {
    let desc = ResourceDesc::texture(w, h, 1, 1, format, RESOURCE_ALLOW_RENDER_TARGET | flags);
    let clear = ClearValue { format, color: [0.0, 0.0, 0.0, 1.0] };
    let r = device.resource(HEAP_DEFAULT, &desc, STATE_RENDER_TARGET, Some(&clear))?;
    let (draw, read) = (d.rtvs.take()?, d.views.take()?);
    device.render_view(&r, draw);
    device.shader_view(Some(&r), &SrvDesc::texture(format), read);
    Ok(Target { id: s.add(r, STATE_RENDER_TARGET), draw, read })
}

impl Targets {
    /// Every target at `width` x `height`. On an error nothing stays taken: what was
    /// made already is given back (a failed resize leaves the old targets as they were).
    pub fn new(
        device: &Device,
        s: &mut States,
        d: &mut Descriptors,
        frames: &mut Frames,
        (width, height): (u32, u32),
    ) -> Result<Targets, String> {
        let size = (width, height);
        let desc = ResourceDesc::texture(width, height, 1, 1, FORMAT_R32_TYPELESS, RESOURCE_ALLOW_DEPTH_STENCIL);
        let clear = ClearValue { format: DEPTH_FORMAT, color: [1.0, 0.0, 0.0, 0.0] };
        let r = device.resource(HEAP_DEFAULT, &desc, STATE_DEPTH_WRITE, Some(&clear))?;
        let (draw, read, read_only) = (d.dsvs.take()?, d.views.take()?, d.dsvs.take()?);
        let dsv = |flags| DsvDesc { format: DEPTH_FORMAT, dimension: DSV_TEXTURE2D, flags, union: [0; 3] };
        device.depth_view(&r, &dsv(0), draw);
        // D3D12_DSV_FLAG_READ_ONLY_DEPTH: bound while the depth is also read as a texture.
        device.depth_view(&r, &dsv(1), read_only);
        device.shader_view(Some(&r), &SrvDesc::texture(FORMAT_R32_FLOAT), read);
        let depth = Target { id: s.add(r, STATE_DEPTH_WRITE), draw, read };
        let mut made = [None, None, None];
        for (i, format) in [LIGHT_FORMAT, COLOR_FORMAT, COLOR_FORMAT].into_iter().enumerate() {
            match color(device, s, d, size, (format, 0)) {
                Ok(t) => made[i] = Some(t),
                Err(e) => {
                    d.dsvs.give(depth.draw);
                    d.dsvs.give(read_only);
                    d.views.give(depth.read);
                    s.remove(depth.id, frames);
                    for t in made.into_iter().flatten() {
                        d.rtvs.give(t.draw);
                        d.views.give(t.read);
                        s.remove(t.id, frames);
                    }
                    return Err(e);
                }
            }
        }
        let [light, colors, output] = made.map(|t| t.expect("each made above"));
        let depth_read_only = read_only;
        Ok(Targets {
            width,
            height,
            depth_read_only,
            light,
            colors,
            output,
            depth,
            mask: None,
            mask_write: None,
            ao: None,
        })
    }

    /// Ambient occlusion's two pictures, made at this size if they aren't yet.
    pub fn ao(&mut self, device: &Device, s: &mut States, d: &mut Descriptors) -> Result<&(Target, Target), String> {
        if self.ao.is_none() {
            let size = (self.width, self.height);
            let raw = color(device, s, d, size, (MASK_FORMAT, 0))?;
            self.ao = Some((raw, color(device, s, d, size, (MASK_FORMAT, 0))?));
        }
        Ok(self.ao.as_ref().expect("made above"))
    }

    /// The mask, made at this size if it isn't yet. Drawn into by the shadow mask pass, or
    /// written by the ray traced one through `mask_write` (an unordered access view).
    pub fn mask(&mut self, device: &Device, s: &mut States, d: &mut Descriptors) -> Result<&Target, String> {
        if self.mask.is_none() {
            let size = (self.width, self.height);
            let mask = color(device, s, d, size, (MASK_FORMAT, RESOURCE_ALLOW_UNORDERED_ACCESS))?;
            let write = d.views.take()?;
            let desc = UavDesc { format: MASK_FORMAT, dimension: UAV_TEXTURE2D, ..UavDesc::default() };
            device.unordered_view(Some(s.get(mask.id)), &desc, write);
            (self.mask, self.mask_write) = (Some(mask), Some(write));
        }
        Ok(self.mask.as_ref().expect("made above"))
    }

    /// Releases every target once the card is past them.
    pub fn release(self, s: &mut States, d: &mut Descriptors, frames: &mut Frames) {
        let depth = self.depth;
        d.dsvs.give(depth.draw);
        d.dsvs.give(self.depth_read_only);
        d.views.give(depth.read);
        s.remove(depth.id, frames);
        if let Some(write) = self.mask_write {
            d.views.give(write);
        }
        let ao = self.ao.into_iter().flat_map(|(raw, ao)| [raw, ao]);
        for t in [self.light, self.colors, self.output].into_iter().chain(self.mask).chain(ao) {
            d.rtvs.give(t.draw);
            d.views.give(t.read);
            s.remove(t.id, frames);
        }
    }
}

/// Reads an RGBA8 texture back: a buffer the card copies it into, row by row.
pub struct Readback {
    pub buffer: Resource,
    pub footprint: Footprint,
    pub size: (u32, u32),
}

impl Readback {
    pub fn new(device: &Device, width: u32, height: u32) -> Result<Readback, String> {
        let desc = ResourceDesc::texture(width, height, 1, 1, COLOR_FORMAT, RESOURCE_ALLOW_RENDER_TARGET);
        let mut place = [Footprint::default()];
        let total = device.footprints(&desc, 0, &mut place);
        let buffer = device.resource(HEAP_READBACK, &ResourceDesc::buffer(total, 0), STATE_COPY_DEST, None)?;
        Ok(Readback { buffer, footprint: place[0], size: (width, height) })
    }

    /// Records the copy of `texture` (in the copy source state) into the buffer.
    pub fn record(&self, list: &CommandList, texture: &Resource) {
        list.copy_texture(&CopyLocation::placed(&self.buffer, self.footprint), &CopyLocation::level(texture, 0));
    }

    /// The copied pixels as `0x00RRGGBB`, once the card has finished the copy.
    pub fn pixels(&self) -> Result<Vec<u32>, String> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let data = self.buffer.map(true)?;
        let pitch = self.footprint.row_pitch as usize;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            // SAFETY: the buffer holds `h` rows of `pitch` bytes, each with `w` RGBA texels.
            let row = unsafe { std::slice::from_raw_parts(data.add(y * pitch), w * 4) };
            out.extend(row.chunks_exact(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32));
        }
        self.buffer.unmap();
        Ok(out)
    }
}
