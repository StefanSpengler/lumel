//! What goes over the finished picture on Direct3D 12, as `gpu` draws it on
//! 11: the boxes and marks (`gpu::overlay`'s quads), the UI's rectangles
//! (`gpu::ui`), shapes and groups (`ui_shapes.rs`) and text (`text.rs`). The
//! vertices and rows are the same CPU-side lists as on Direct3D 11, written
//! into the upload ring; the shaders are the same; the pixels the same.
//!
//! These passes draw into the output after post, so a frame stays open after
//! `render_panes` until it is read, shown or the next one starts
//! (`close_frame` in `mod.rs`), and their time counts in the frame's post.
//! Their pipeline states are made up front with the others (`warm.rs`).

use super::pipelines::{build, Blend, Depth, Desc, COLOR_FORMAT};
use super::usage::Use;
use super::D3d12Renderer;
use crate::gpu::pipeline::element;
use crate::sys::d3d11::{self as d11, InputElementDesc};
use crate::sys::d3d12::*;

/// The passes drawn over the output, each with its own pipeline state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Overlay,
    Panels,
    Shapes,
    /// Text: clear the block's coverage, add its glyphs' coverage, blend over the copy under it.
    TextZero,
    TextAdd,
    TextBlend,
}

pub(super) const PASSES: usize = 6;

impl Pass {
    pub(super) const ALL: [Pass; PASSES] =
        [Pass::Overlay, Pass::Panels, Pass::Shapes, Pass::TextZero, Pass::TextAdd, Pass::TextBlend];
}

/// What the shapes and text keep between frames (the passes' pipeline states are `Pipelines::ui`).
#[derive(Default)]
pub struct Ui {
    pub shapes: Option<super::ui_shapes::Shapes>,
    pub text: super::text::Text,
    /// A picture from the processor (`views.rs`).
    pub shown: Option<super::views::Shown>,
}

fn desc(pass: Pass, input: &mut Vec<InputElementDesc>) -> (&'static str, &'static str, Blend, u32) {
    use d11::{FORMAT_R32G32B32A32_FLOAT as F4, FORMAT_R32G32B32_FLOAT as F3, FORMAT_R32G32_FLOAT as F2};
    let mut add = |name: &'static [u8], format, offset| input.push(element(name, 0, format, 0, offset));
    match pass {
        Pass::Overlay => {
            add(b"POSITION\0", F4, 0);
            add(b"COLOR\0", F3, 16);
            ("vs_overlay", "ps_overlay", Blend::None, COLOR_FORMAT)
        }
        Pass::Panels => {
            add(b"POSITION\0", F4, 0);
            add(b"COLOR\0", F4, 16);
            ("vs_ui", "ps_ui", Blend::Ui, COLOR_FORMAT)
        }
        Pass::Shapes => {
            add(b"POSITION\0", F2, 0);
            add(b"INDEX\0", d11::FORMAT_R32_UINT, 8);
            ("vs_ui_shape", "ps_ui_shape", Blend::Ui, COLOR_FORMAT)
        }
        Pass::TextZero | Pass::TextAdd | Pass::TextBlend => {
            add(b"POSITION\0", F2, 0);
            add(b"ATLAS\0", d11::FORMAT_R32G32_SINT, 8);
            add(b"COLOR\0", d11::FORMAT_R32_UINT, 16);
            match pass {
                Pass::TextZero => ("vs_text", "ps_text_zero", Blend::None, d11::FORMAT_R32_FLOAT),
                Pass::TextAdd => ("vs_text", "ps_text_add", Blend::Add, d11::FORMAT_R32_FLOAT),
                _ => ("vs_text", "ps_text", Blend::None, COLOR_FORMAT),
            }
        }
    }
}

/// Makes `pass`'s pipeline state.
pub(super) fn make(device: &Device, root: &RootSignature, pass: Pass) -> Result<PipelineState, String> {
    let mut input = Vec::new();
    let (vs, ps, blend, target) = desc(pass, &mut input);
    let targets = [target];
    let d = Desc { vs, ps: Some(ps), input: &input, cull: d11::CULL_NONE, depth: Depth::Off, blend, targets: &targets };
    build(device, root, &d).map_err(|e| format!("{e} (pass {pass:?})"))
}

impl D3d12Renderer {
    /// Sets `pass`'s pipeline state (made now if it wasn't up front) and the triangle list.
    pub(super) fn ui_pso(&mut self, pass: Pass) -> Result<(), String> {
        let slot = &mut self.pipes.ui[pass as usize];
        if slot.is_none() {
            *slot = Some(make(&self.device, &self.pipes.root, pass)?);
        }
        let list = &self.frames.list;
        list.pipeline(slot.as_ref().expect("made above"));
        list.topology(4);
        Ok(())
    }

    /// Puts `floats` into the ring as a vertex buffer of `stride` bytes per vertex.
    pub(super) fn ring_vertices<T: Copy>(&mut self, items: &[T], stride: u32) -> Result<VertexBufferView, String> {
        let w = self.ring.write(&self.device, &mut self.frames, super::as_bytes(items), 16)?;
        Ok(VertexBufferView { location: w.address, size: w.bytes as u32, stride })
    }

    /// Binds the output as the only target, over `area` (x, y, width, height).
    pub(super) fn onto_output(&mut self, area: [u32; 4]) {
        let output = (self.targets().output.id, self.targets().output.draw);
        self.states.need(&self.frames.list, &[(output.0, Use::ColorTarget)]);
        let list = &self.frames.list;
        list.render_targets(&[output.1], None);
        list.viewport(area[0], area[1], area[2], area[3]);
    }

    /// A pane's boxes (`--boxes`) and the scene's marks over `area`, as `GpuRenderer::draw_pane` draws them.
    pub(super) fn pane_overlay(
        &mut self,
        scene: &crate::scene::Scene,
        view_proj: &crate::math::Mat4,
        time: f32,
        area: [u32; 4],
    ) -> Result<(), String> {
        let (w, h) = (area[2] as usize, area[3] as usize);
        if self.settings.boxes {
            let boxes = crate::render::overlay::boxes(scene, view_proj, time, w, h);
            self.draw_overlay(&crate::gpu::overlay::vertices(&boxes, w, h), area)?;
        }
        if !scene.marks.is_empty() {
            let marks = crate::render::overlay::marks(&scene.marks, view_proj, w, h);
            self.draw_overlay(&crate::gpu::overlay::vertices(&marks, w, h), area)?;
        }
        Ok(())
    }

    /// The boxes and labels (or marks) as quads over the output's `area`, in its pixels.
    fn draw_overlay(&mut self, vertices: &[f32], area: [u32; 4]) -> Result<(), String> {
        if vertices.is_empty() {
            return Ok(());
        }
        let buffer = self.ring_vertices(vertices, crate::gpu::pipeline::OVERLAY_STRIDE)?;
        self.onto_output(area);
        self.flush()?;
        self.ui_pso(Pass::Overlay)?;
        let list = &self.frames.list;
        list.vertex_buffers(0, &[buffer]);
        list.draw(crate::gpu::overlay::count(vertices), 1, 0, 0);
        Ok(())
    }

    /// Draws a UI frame over the picture in the output, its parts in order (after
    /// `render` or `show_pixels`, before `pixels` or `present`): the same pixels as
    /// `ui::draw_frame` on the CPU and `GpuRenderer::draw_ui`.
    pub fn draw_ui(&mut self, frame: &crate::ui::Frame, glyphs: &mut crate::text::Glyphs) -> Result<(), String> {
        glyphs.next_frame();
        self.forget_dropped_atlases(glyphs);
        for part in &frame.parts {
            match part {
                crate::ui::Part::Panels(quads) => self.draw_ui_panels(quads)?,
                crate::ui::Part::Text(texts) => {
                    let items: Vec<crate::text::TextDraw> = texts.iter().map(crate::ui::Text::draw).collect();
                    self.draw_text(glyphs, &items)?;
                }
                other => self.draw_ui_part(other, &frame.atlas)?,
            }
        }
        Ok(())
    }

    /// Draws UI rectangles over the output, in order, blended as `ui::paint` does on the CPU.
    pub fn draw_ui_panels(&mut self, quads: &[crate::ui::Quad]) -> Result<(), String> {
        let vertices = crate::gpu::ui::vertices(quads, self.width(), self.height());
        if vertices.is_empty() {
            return Ok(());
        }
        self.ready()?;
        let buffer = self.ring_vertices(&vertices, crate::gpu::pipeline::UI_STRIDE)?;
        self.onto_output([0, 0, self.width() as u32, self.height() as u32]);
        self.flush()?;
        self.ui_pso(Pass::Panels)?;
        let list = &self.frames.list;
        list.vertex_buffers(0, &[buffer]);
        list.draw((vertices.len() / crate::gpu::ui::FLOATS) as u32, 1, 0, 0);
        Ok(())
    }
}
