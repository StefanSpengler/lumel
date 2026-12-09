//! Text on Direct3D 12, as `gpu::text` draws it on 11: the same glyph quads
//! (`text::quads`, their vertices from `gpu::text`), blended by the same
//! integer rule in `ps_text`, so every renderer gives the same pixels. Each
//! atlas is an 8-bit integer texture, uploaded again when it has grown and
//! released when `Glyphs` drops it. Per text block, in order: clear its quads
//! in the coverage target, add its glyphs' coverage there, copy the picture
//! under the block, then blend over that copy into the output.

use super::targets::Target;
use super::ui::Pass;
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::sys::d3d11::{FORMAT_R32_FLOAT, FORMAT_R8G8B8A8_UNORM, FORMAT_R8_UINT};
use crate::sys::d3d12::*;
use crate::text::{self, Glyphs, Quad, TextDraw};

/// Bytes per text vertex: clip position (2 floats), atlas offset (2 ints), color (1 uint).
const STRIDE: u32 = 20;
const ATLAS_SLOT: usize = 18;
const COVERAGE_SLOT: usize = 19;
const UNDER_SLOT: usize = 20;

/// One uploaded atlas: which (font, size), at which version, its texture and view.
struct Uploaded {
    font: u64,
    px: u32,
    version: u64,
    texture: Resource,
    view: CpuHandle,
}

/// Picture-sized: the added-up coverage (one float a pixel) and the copy of the picture under a block.
struct Targets {
    size: (u32, u32),
    coverage: Target,
    under: (ResourceId, CpuHandle),
}

#[derive(Default)]
pub struct Text {
    atlases: Vec<Uploaded>,
    targets: Option<Targets>,
}

/// A texture of one level filled from `data` (`texel` bytes a texel, rows packed), through a
/// staging buffer recorded on the list; it ends up readable by shaders.
pub fn upload_texture(
    device: &Device,
    frames: &mut super::frames::Frames,
    (width, height, format, texel): (u32, u32, u32, usize),
    data: &[u8],
) -> Result<Resource, String> {
    let desc = ResourceDesc::texture(width, height, 1, 1, format, 0);
    let texture = device.resource(HEAP_DEFAULT, &desc, STATE_COPY_DEST, None)?;
    let mut place = [Footprint::default()];
    let total = device.footprints(&desc, 0, &mut place);
    let staging = device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(total, 0), STATE_GENERIC_READ, None)?;
    let to = staging.map(false)?;
    let row = width as usize * texel;
    for y in 0..height as usize {
        let at = place[0].offset as usize + y * place[0].row_pitch as usize;
        // SAFETY: the staging buffer holds `height` rows of `row_pitch` bytes from the footprint's offset.
        unsafe { std::ptr::copy_nonoverlapping(data[y * row..][..row].as_ptr(), to.add(at), row) };
    }
    frames.list.copy_texture(&CopyLocation::level(&texture, 0), &CopyLocation::placed(&staging, place[0]));
    let readable = STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE;
    frames.list.barriers(&[super::meshes::transition(&texture, STATE_COPY_DEST, readable)]);
    frames.retire(staging.0);
    Ok(texture)
}

/// The pixels the quads cover on the picture: (left, top, right, bottom).
fn area(quads: &[Quad], (w, h): (u32, u32)) -> Option<[u32; 4]> {
    let (x0, y0, x1, y1) = quads
        .iter()
        .filter_map(|q| text::clip(q, w as usize, h as usize))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
    Some([x0 as u32, y0 as u32, x1 as u32, y1 as u32])
}

impl D3d12Renderer {
    /// How many glyph atlases the card holds (no more than the `Glyphs` drawn last keeps).
    pub fn text_atlases(&self) -> usize {
        self.ui.text.atlases.len()
    }

    /// Releases the atlases `glyphs` dropped (past its caps or not drawn for a while).
    pub(super) fn forget_dropped_atlases(&mut self, glyphs: &Glyphs) {
        let kept = |u: &Uploaded| glyphs.atlases.iter().any(|a| (a.font.id(), a.px.to_bits()) == (u.font, u.px));
        let mut i = 0;
        while i < self.ui.text.atlases.len() {
            if kept(&self.ui.text.atlases[i]) {
                i += 1;
                continue;
            }
            self.unbind_text();
            let u = self.ui.text.atlases.remove(i);
            self.descriptors.views.give(u.view);
            self.frames.retire(u.texture.0);
        }
    }

    /// Draws text over the output's finished picture (after `render` or `show_pixels`,
    /// before `present` or `pixels`): the same pixels as `Renderer::draw_text`.
    pub fn draw_text(&mut self, glyphs: &mut Glyphs, items: &[TextDraw]) -> Result<(), String> {
        let quads = text::quads(glyphs, items);
        if quads.is_empty() {
            return Ok(());
        }
        self.ready()?;
        let size = (self.width() as u32, self.height() as u32);
        self.text_targets(size)?;
        let places = self.sync_atlases(glyphs, &quads)?;
        let buffer = self.ring_vertices(&crate::gpu::text::vertices(&quads, items, size.0, size.1), STRIDE)?;
        let t = self.ui.text.targets.as_ref().expect("made by text_targets");
        let (coverage, under) = ((t.coverage.id, t.coverage.draw, t.coverage.read), t.under);
        let output = (self.targets().output.id, self.targets().output.draw);
        // Bound for every block: the passes that write the coverage never read
        // it, and one table serves blocks drawn from the same atlas.
        self.binds.srv(&self.descriptors, COVERAGE_SLOT, Some(coverage.2));
        self.binds.srv(&self.descriptors, UNDER_SLOT, Some(under.1));
        let mut start = 0;
        while start < quads.len() {
            let item = quads[start].item;
            let count = quads[start..].iter().take_while(|q| q.item == item).count();
            let mine = &quads[start..start + count];
            let (first, vertices) = (start as u32 * 6, count as u32 * 6);
            start += count;
            let Some(area) = area(mine, size) else { continue };
            // 1 and 2: this block's coverage, added up.
            self.states.need(&self.frames.list, &[(coverage.0, Use::ColorTarget)]);
            let list = &self.frames.list;
            list.render_targets(&[coverage.1], None);
            list.viewport(0, 0, size.0, size.1);
            list.vertex_buffers(0, &[buffer]);
            let atlas = places[mine[0].atlas].expect("every atlas drawn from was uploaded");
            self.binds.srv(&self.descriptors, ATLAS_SLOT, Some(self.ui.text.atlases[atlas].view));
            self.flush()?;
            self.ui_pso(Pass::TextZero)?;
            self.frames.list.draw(vertices, 1, first, 0);
            self.ui_pso(Pass::TextAdd)?;
            self.frames.list.draw(vertices, 1, first, 0);
            // 3 and 4: blend over a copy of what is under it.
            self.states.need(&self.frames.list, &[(output.0, Use::CopySource), (under.0, Use::CopyTarget)]);
            self.frames.list.copy_area(self.states.get(under.0), self.states.get(output.0), area);
            let reads = [(output.0, Use::ColorTarget), (coverage.0, Use::ShaderRead), (under.0, Use::ShaderRead)];
            self.states.need(&self.frames.list, &reads);
            self.frames.list.render_targets(&[output.1], None);
            self.ui_pso(Pass::TextBlend)?;
            self.frames.list.draw(vertices, 1, first, 0);
        }
        // They stay bound, so panels between text blocks need no new table;
        // a view given back is unbound first (`unbind_text`).
        Ok(())
    }

    /// Unbinds the text's views: one is about to be given back, and its slot may
    /// hold another view next, which a table made from the slot wouldn't show.
    fn unbind_text(&mut self) {
        for slot in [ATLAS_SLOT, COVERAGE_SLOT, UNDER_SLOT] {
            self.binds.srv(&self.descriptors, slot, None);
        }
    }

    /// The coverage and under targets at the picture's size, made again when it changed.
    fn text_targets(&mut self, size: (u32, u32)) -> Result<(), String> {
        if matches!(&self.ui.text.targets, Some(t) if t.size == size) {
            return Ok(());
        }
        self.release_text_targets();
        let desc = ResourceDesc::texture(size.0, size.1, 1, 1, FORMAT_R32_FLOAT, RESOURCE_ALLOW_RENDER_TARGET);
        let clear = ClearValue { format: FORMAT_R32_FLOAT, color: [0.0; 4] };
        let r = self.device.resource(HEAP_DEFAULT, &desc, STATE_RENDER_TARGET, Some(&clear))?;
        let (draw, read) = (self.descriptors.rtvs.take()?, self.descriptors.views.take()?);
        self.device.render_view(&r, draw);
        self.device.shader_view(Some(&r), &SrvDesc::texture(FORMAT_R32_FLOAT), read);
        let coverage = Target { id: self.states.add(r, STATE_RENDER_TARGET), draw, read };
        let desc = ResourceDesc::texture(size.0, size.1, 1, 1, FORMAT_R8G8B8A8_UNORM, 0);
        let r = self.device.resource(HEAP_DEFAULT, &desc, STATE_COPY_DEST, None)?;
        let view = self.descriptors.views.take()?;
        self.device.shader_view(Some(&r), &SrvDesc::texture(FORMAT_R8G8B8A8_UNORM), view);
        let under = (self.states.add(r, STATE_COPY_DEST), view);
        self.ui.text.targets = Some(Targets { size, coverage, under });
        Ok(())
    }

    pub(super) fn release_text_targets(&mut self) {
        self.unbind_text();
        if let Some(t) = self.ui.text.targets.take() {
            self.descriptors.rtvs.give(t.coverage.draw);
            self.descriptors.views.give(t.coverage.read);
            self.states.remove(t.coverage.id, &mut self.frames);
            self.descriptors.views.give(t.under.1);
            self.states.remove(t.under.0, &mut self.frames);
        }
    }

    /// Uploads every atlas `quads` use that is new or has grown; per atlas of
    /// `glyphs`, its place in the uploaded list (None if not drawn now).
    fn sync_atlases(&mut self, glyphs: &Glyphs, quads: &[Quad]) -> Result<Vec<Option<usize>>, String> {
        self.forget_dropped_atlases(glyphs);
        let mut places = Vec::with_capacity(glyphs.atlases.len());
        for (i, a) in glyphs.atlases.iter().enumerate() {
            if !quads.iter().any(|q| q.atlas == i) {
                places.push(None);
                continue;
            }
            let key = (a.font.id(), a.px.to_bits());
            let at = self.ui.text.atlases.iter().position(|u| (u.font, u.px) == key);
            if let Some(u) = at.filter(|&u| self.ui.text.atlases[u].version == a.version) {
                places.push(Some(u));
                continue;
            }
            let blank = vec![0u8; a.width as usize];
            let data = if a.height == 0 { &blank[..] } else { &a.pixels[..] };
            let shape = (a.width, a.height.max(1), FORMAT_R8_UINT, 1);
            let texture = upload_texture(&self.device, &mut self.frames, shape, data)?;
            let view = self.descriptors.views.take()?;
            self.device.shader_view(Some(&texture), &SrvDesc::texture(FORMAT_R8_UINT), view);
            let fresh = Uploaded { font: key.0, px: key.1, version: a.version, texture, view };
            let place = match at {
                Some(u) => {
                    self.unbind_text();
                    let old = std::mem::replace(&mut self.ui.text.atlases[u], fresh);
                    self.descriptors.views.give(old.view);
                    self.frames.retire(old.texture.0);
                    u
                }
                None => {
                    self.ui.text.atlases.push(fresh);
                    self.ui.text.atlases.len() - 1
                }
            };
            places.push(Some(place));
        }
        Ok(places)
    }
}
