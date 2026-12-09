//! The UI's shapes on Direct3D 12, as `gpu::ui_shapes` draws them on 11: a
//! quad per shape whose `ps_ui_shape` runs the CPU's whole-number maths,
//! reading the same 11 rows per shape (t28, written into the ring with the
//! image maps, t30), the shared tables (t29, uploaded once) and the image
//! atlas (t31, uploaded by version). Groups: a save copies the picture under
//! a group into a picture-sized texture per nesting depth, and the restore
//! reads it back (t32).

use super::text::upload_texture;
use super::ui::Pass;
use super::usage::{ResourceId, Use};
use super::D3d12Renderer;
use crate::gpu::ui_shapes::{rows, ROWS};
use crate::sys::d3d11::{
    FORMAT_R32G32B32A32_UINT, FORMAT_R32_SINT, FORMAT_R32_UINT, FORMAT_R8G8B8A8_UINT, FORMAT_R8G8B8A8_UNORM,
};
use crate::sys::d3d12::*;
use crate::ui::shape::{tables, Atlas, Shape, ShapeKind};

const SLOT: usize = 28;
/// Bytes per vertex: clip x and y, the shape's number.
const STRIDE: u32 = 12;

pub struct Shapes {
    tables: (Resource, CpuHandle),
    atlas: Option<(Resource, CpuHandle, u64)>,
    /// The rows' and the maps' views, made again on the ring for every draw.
    views: [CpuHandle; 2],
    /// One picture-sized texture per group depth, and their size.
    saved: Vec<(ResourceId, CpuHandle)>,
    saved_size: (u32, u32),
    depth: usize,
}

impl D3d12Renderer {
    fn shapes_made(&mut self) -> Result<(), String> {
        if self.ui.shapes.is_some() {
            return Ok(());
        }
        let t = tables();
        let words: Vec<u32> = t.phi.iter().chain(&t.gauss).copied().collect();
        let buffer = super::images::upload_buffer(&self.device, super::as_bytes(&words))?;
        let view = self.descriptors.views.take()?;
        self.device.shader_view(Some(&buffer), &SrvDesc::buffer(FORMAT_R32_UINT, 0, words.len() as u32), view);
        let views = [self.descriptors.views.take()?, self.descriptors.views.take()?];
        let shapes =
            Shapes { tables: (buffer, view), atlas: None, views, saved: Vec::new(), saved_size: (0, 0), depth: 0 };
        self.ui.shapes = Some(shapes);
        Ok(())
    }

    /// One part of a UI frame that isn't panels or text: shapes, a save or a restore.
    pub(super) fn draw_ui_part(&mut self, part: &crate::ui::Part, atlas: &Atlas) -> Result<(), String> {
        use crate::ui::Part;
        self.ready()?;
        self.shapes_made()?;
        match part {
            Part::Shapes(shapes) => self.draw_shapes(shapes, atlas),
            Part::Save(area) => self.save_group(*area),
            Part::Restore(restore) => {
                debug_assert_eq!(restore.kind, ShapeKind::Restore);
                let area = crate::ui::on_picture(restore.area, self.width(), self.height());
                let result = self.draw_shapes(&[Shape { area, ..restore.clone() }], atlas);
                let s = self.ui.shapes.as_mut().expect("made above");
                s.depth = s.depth.saturating_sub(1);
                result
            }
            Part::Panels(_) | Part::Text(_) => Ok(()),
        }
    }

    fn sync_shape_atlas(&mut self, atlas: &Atlas) -> Result<(), String> {
        let s = self.ui.shapes.as_mut().expect("made");
        if matches!(&s.atlas, Some((_, _, v)) if *v == atlas.version) {
            return Ok(());
        }
        if let Some((old, view, _)) = s.atlas.take() {
            self.descriptors.views.give(view);
            self.frames.retire(old.0);
        }
        let (w, h) = (atlas.width.max(1), atlas.height.max(1));
        let blank = [0u32];
        let pixels = if atlas.pixels.is_empty() { &blank[..] } else { &atlas.pixels[..] };
        let texture =
            upload_texture(&self.device, &mut self.frames, (w, h, FORMAT_R8G8B8A8_UINT, 4), super::as_bytes(pixels))?;
        let view = self.descriptors.views.take()?;
        self.device.shader_view(Some(&texture), &SrvDesc::texture(FORMAT_R8G8B8A8_UINT), view);
        self.ui.shapes.as_mut().expect("made").atlas = Some((texture, view, atlas.version));
        Ok(())
    }

    /// Draws `shapes` over the output, in order.
    fn draw_shapes(&mut self, shapes: &[Shape], atlas: &Atlas) -> Result<(), String> {
        let (w, h) = (self.width() as f32, self.height() as f32);
        let mut words = Vec::with_capacity(shapes.len() * ROWS * 4);
        let mut maps = Vec::new();
        let mut vertices: Vec<u32> = Vec::with_capacity(shapes.len() * 18);
        for s in shapes {
            let [x0, y0, x1, y1] = s.area.map(|v| v as f32);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            rows(s, &mut maps, &mut words);
            let index = (words.len() / (ROWS * 4) - 1) as u32;
            for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
                vertices.extend([(x / w * 2.0 - 1.0).to_bits(), (1.0 - y / h * 2.0).to_bits(), index]);
            }
        }
        if vertices.is_empty() {
            return Ok(());
        }
        if maps.is_empty() {
            maps.push(0);
        }
        self.sync_shape_atlas(atlas)?;
        let views = self.ui.shapes.as_ref().expect("made").views;
        // Each view is made right after its write, on the buffer the write went into.
        for (list, format, size, view) in
            [(&words, FORMAT_R32G32B32A32_UINT, 16, views[0]), (&maps, FORMAT_R32_SINT, 4, views[1])]
        {
            let at = self.ring.write(&self.device, &mut self.frames, super::as_bytes(list), size)?;
            let desc = SrvDesc::buffer(format, at.offset / size, (at.bytes / size) as u32);
            self.device.shader_view(Some(self.ring.buffer()), &desc, view);
        }
        let buffer = self.ring_vertices(&vertices, STRIDE)?;
        let s = self.ui.shapes.as_ref().expect("made");
        let saved = s.depth.checked_sub(1).map(|d| s.saved[d]);
        let (tables, atlas_view) = (s.tables.1, s.atlas.as_ref().expect("made by sync").1);
        if let Some((id, _)) = saved {
            self.states.need(&self.frames.list, &[(id, Use::ShaderRead)]);
        }
        let d = &self.descriptors;
        let b = &mut self.binds;
        for (k, view) in
            [Some(views[0]), Some(tables), Some(views[1]), Some(atlas_view), saved.map(|s| s.1)].into_iter().enumerate()
        {
            b.srv(d, SLOT + k, view);
        }
        // The rows' and maps' views were rewritten in place: tables made from them before are stale.
        b.changed_ui();
        self.onto_output([0, 0, w as u32, h as u32]);
        self.flush()?;
        self.ui_pso(Pass::Shapes)?;
        let list = &self.frames.list;
        list.vertex_buffers(0, &[buffer]);
        list.draw((vertices.len() / 3) as u32, 1, 0, 0);
        for k in 0..5 {
            self.binds.srv(&self.descriptors, SLOT + k, None);
        }
        Ok(())
    }

    /// Keeps the picture under `area` for the restore that ends this group.
    fn save_group(&mut self, area: [i32; 4]) -> Result<(), String> {
        let size = (self.width() as u32, self.height() as u32);
        if self.ui.shapes.as_ref().expect("made").saved_size != size {
            self.release_saved();
            self.ui.shapes.as_mut().expect("made").saved_size = size;
        }
        let depth = self.ui.shapes.as_ref().expect("made").depth;
        if self.ui.shapes.as_ref().expect("made").saved.len() <= depth {
            let desc = ResourceDesc::texture(size.0, size.1, 1, 1, FORMAT_R8G8B8A8_UNORM, 0);
            let r = self.device.resource(HEAP_DEFAULT, &desc, STATE_COPY_DEST, None)?;
            let view = self.descriptors.views.take()?;
            self.device.shader_view(Some(&r), &SrvDesc::texture(FORMAT_R8G8B8A8_UNORM), view);
            let id = self.states.add(r, STATE_COPY_DEST);
            self.ui.shapes.as_mut().expect("made").saved.push((id, view));
        }
        let [x0, y0, x1, y1] = crate::ui::on_picture(area, size.0 as usize, size.1 as usize);
        if x0 < x1 && y0 < y1 {
            let into = self.ui.shapes.as_ref().expect("made").saved[depth].0;
            let output = self.targets().output.id;
            self.states.need(&self.frames.list, &[(output, Use::CopySource), (into, Use::CopyTarget)]);
            let area = [x0, y0, x1, y1].map(|v| v as u32);
            self.frames.list.copy_area(self.states.get(into), self.states.get(output), area);
        }
        self.ui.shapes.as_mut().expect("made").depth += 1;
        Ok(())
    }

    /// Releases the groups' saved pictures (another size, or the renderer is resized).
    pub(super) fn release_saved(&mut self) {
        let Some(s) = self.ui.shapes.as_mut() else { return };
        for (id, view) in std::mem::take(&mut s.saved) {
            self.descriptors.views.give(view);
            self.states.remove(id, &mut self.frames);
        }
    }
}
