//! Pictures in and out besides a frame's own: a picture drawn on the
//! processor shown in the output (`--cpu` in the window, text over a given
//! backdrop), and the light read back before the tone map (tests compare it
//! with the CPU's), as `GpuRenderer::show_pixels` and `GpuRenderer::light` do.

use super::frame::LIGHT_SLOT;
use super::pipelines::{Pso, LIGHT_FORMAT};
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::sys::d3d11::FORMAT_B8G8R8A8_UNORM;
use crate::sys::d3d12::*;

/// Copies from a buffer into a texture start on 512-byte boundaries, each row on 256.
const PLACEMENT: u64 = 512;
const ROW_PITCH: u32 = 256;

/// A picture from the processor, its texture kept at its size.
pub struct Shown {
    id: ResourceId,
    view: CpuHandle,
    size: (u32, u32),
}

impl D3d12Renderer {
    /// Shows a finished picture made elsewhere (the CPU renderer's `0x00RRGGBB`
    /// pixels, `width` x `height`) in the output; UI and text can go over it.
    pub fn show_pixels(&mut self, pixels: &[u32], width: usize, height: usize) -> Result<(), String> {
        assert_eq!(pixels.len(), width * height, "picture has the wrong size");
        self.close_frame()?;
        // A frame of its own, as `render_panes` begins one: the window shows one each time.
        self.begin_frame()?;
        let size = (width as u32, height as u32);
        if !matches!(&self.ui.shown, Some(s) if s.size == size) {
            self.release_shown();
            let desc = ResourceDesc::texture(size.0, size.1, 1, 1, FORMAT_B8G8R8A8_UNORM, 0);
            let r = self.device.resource(HEAP_DEFAULT, &desc, STATE_COPY_DEST, None)?;
            let view = self.descriptors.views.take()?;
            self.device.shader_view(Some(&r), &SrvDesc::texture(FORMAT_B8G8R8A8_UNORM), view);
            self.ui.shown = Some(Shown { id: self.states.add(r, STATE_COPY_DEST), view, size });
        }
        let (id, view) = self.ui.shown.as_ref().map(|s| (s.id, s.view)).expect("made above");
        let pitch = (size.0 * 4).next_multiple_of(ROW_PITCH);
        let mut bytes = vec![0u8; pitch as usize * height];
        for (y, row) in pixels.chunks_exact(width).enumerate() {
            bytes[y * pitch as usize..][..width * 4].copy_from_slice(super::as_bytes(row));
        }
        let at = self.ring.write(&self.device, &mut self.frames, &bytes, PLACEMENT)?;
        let place = Footprint {
            offset: at.offset,
            format: FORMAT_B8G8R8A8_UNORM,
            width: size.0,
            height: size.1,
            depth: 1,
            row_pitch: pitch,
        };
        self.states.need(&self.frames.list, &[(id, Use::CopyTarget)]);
        let from = CopyLocation::placed(self.ring.buffer(), place);
        self.frames.list.copy_texture(&CopyLocation::level(self.states.get(id), 0), &from);
        self.states.need(&self.frames.list, &[(id, Use::ShaderRead)]);
        self.onto_output([0, 0, size.0, size.1]);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, Some(view));
        self.flush()?;
        self.pso(Pso::Copy)?;
        self.frames.list.topology(4);
        self.frames.list.draw(3, 1, 0, 0);
        self.binds.srv(&self.descriptors, LIGHT_SLOT, None);
        self.frame_open = Some(false);
        Ok(())
    }

    fn release_shown(&mut self) {
        if let Some(s) = self.ui.shown.take() {
            self.descriptors.views.give(s.view);
            self.states.remove(s.id, &mut self.frames);
        }
    }

    /// The last lit frame's light before the tone map, four halves a pixel,
    /// pre-exposed (as `Renderer::light`). Waits for the card.
    pub fn light(&mut self) -> Result<Vec<u64>, String> {
        self.close_frame()?;
        self.ready()?;
        let (w, h) = (self.width() as u32, self.height() as u32);
        let desc = ResourceDesc::texture(w, h, 1, 1, LIGHT_FORMAT, RESOURCE_ALLOW_RENDER_TARGET);
        let mut place = [Footprint::default()];
        let total = self.device.footprints(&desc, 0, &mut place);
        let back = self.device.resource(HEAP_READBACK, &ResourceDesc::buffer(total, 0), STATE_COPY_DEST, None)?;
        let light = self.targets().light.id;
        self.states.need(&self.frames.list, &[(light, Use::CopySource)]);
        let from = CopyLocation::level(self.states.get(light), 0);
        self.frames.list.copy_texture(&CopyLocation::placed(&back, place[0]), &from);
        self.frames.wait_idle(&self.device)?;
        let data = back.map(true)?;
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            // SAFETY: the buffer holds `h` rows of `row_pitch` bytes, each with `w` 8-byte texels.
            let row = unsafe { std::slice::from_raw_parts(data.add(y * place[0].row_pitch as usize), w as usize * 8) };
            out.extend(row.chunks_exact(8).map(|t| u64::from_le_bytes(t.try_into().expect("8 bytes"))));
        }
        back.unmap();
        Ok(out)
    }
}
