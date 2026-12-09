//! A busy UI on Direct3D 12: hundreds of text blocks, each between panels
//! (as the studio draws, a few hundred runs a frame), draw in one frame and
//! give Direct3D 11's pixels. Each block's passes bind views, and a frame has
//! room for a set number of them (`src/gpu12/descriptors.rs`). A PC without
//! a graphics card with Direct3D 12 skips.

#![cfg(windows)]

use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::{Card, D3d12Renderer};
use lumel::render::{Pane, RenderSettings};
use lumel::text::{self, Glyphs};
use lumel::ui::{self, Part, Quad};
use std::sync::Arc;

const W: usize = 640;
const H: usize = 360;

/// 400 panels, each with a label on it, as 800 runs.
fn busy() -> ui::Frame {
    let bytes = std::fs::read("scenes/fonts/SourceSans3-Regular.ttf").unwrap();
    let font = lumel::font::Font::parse(&bytes).unwrap();
    let mut frame = ui::Frame::default();
    for i in 0..400 {
        let (x, y) = ((i % 20) as i32 * 32, (i / 20) as i32 * 18);
        let rgba = [(i * 7 % 256) as u8, 60, 90, 200];
        frame.parts.push(Part::Panels(vec![Quad { x0: x, y0: y, x1: x + 30, y1: y + 16, rgba }]));
        let layout = Arc::new(text::layout(&font, 11.0 + (i % 3) as f32, &format!("{i}"), None, text::Align::Left));
        let ink = ui::text_adapter::ink(&layout);
        let t = ui::Text { layout, x: x + 2, y: y + 1, color: 0xffffff, alpha: 255, ink, clip: None };
        frame.parts.push(Part::Text(vec![t]));
    }
    frame
}

fn draw(gpu: &mut dyn Card, frame: &ui::Frame) -> Vec<u32> {
    let scene = World::Demo.build(None);
    gpu.render_panes(&scene, &[Pane::full(World::Demo.orbit_camera(1.0))], 1.0).unwrap();
    gpu.draw_ui(frame, &mut Glyphs::default()).unwrap();
    gpu.pixels().unwrap()
}

#[test]
fn hundreds_of_text_blocks_between_panels_draw_as_on_direct3d_11() {
    let Ok(mut d12) = D3d12Renderer::headless(W, H, RenderSettings::default(), false) else {
        eprintln!("skipped: no Direct3D 12 here");
        return;
    };
    if d12.software() {
        eprintln!("skipped: no graphics card with Direct3D 12 here");
        return;
    }
    let mut d11 = GpuRenderer::headless(W, H, RenderSettings::default(), GpuOptions::default()).unwrap();
    let frame = busy();
    let (a, b) = (draw(&mut d11, &frame), draw(&mut d12, &frame));
    let d = lumel::compare::compare(&a, &b, W, 3);
    assert_eq!(d.different, 0, "Direct3D 12 drew the busy UI differently: {d:?}");
}
