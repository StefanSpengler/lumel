//! A busy UI on Direct3D 12: hundreds of text blocks, each between panels
//! (as the studio draws, a few hundred runs a frame), draw in one frame and
//! give the CPU's UI over the card's frame. Each block's passes bind views, and a frame has
//! room for a set number of them (`src/gpu12/descriptors.rs`). A PC without
//! a graphics card with Direct3D 12 skips.

#![cfg(windows)]

use lumel::demo::World;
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
        let (x, y) = ((i % 20) * 32, (i / 20) * 18);
        let rgba = [(i * 7 % 256) as u8, 60, 90, 200];
        frame.parts.push(Part::Panels(vec![Quad { x0: x, y0: y, x1: x + 30, y1: y + 16, rgba }]));
        let layout = Arc::new(text::layout(&font, 11.0 + (i % 3) as f32, &format!("{i}"), None, text::Align::Left));
        let ink = ui::text_adapter::ink(&layout);
        let t = ui::Text { layout, x: x + 2, y: y + 1, color: 0xffffff, alpha: 255, ink, clip: None };
        frame.parts.push(Part::Text(vec![t]));
    }
    frame
}

/// 1,200 rounded boxes, each its own run of shapes with a label on it at one of
/// three sizes (so each label switches text atlas): 2,400 runs.
fn shapes_and_labels() -> ui::Frame {
    let bytes = std::fs::read("scenes/fonts/SourceSans3-Regular.ttf").unwrap();
    let font = lumel::font::Font::parse(&bytes).unwrap();
    let mut frame = ui::Frame::default();
    for i in 0..1200 {
        let (x, y) = ((i % 40) * 16, (i / 40) * 12);
        let r = [x as f32, y as f32, x as f32 + 15.0, y as f32 + 11.0];
        let a = ui::shape::RoundBox::from_px(r, [3.0; 4]);
        let paint = ui::shape::Paint::Solid([(i * 5 % 256) as u8, 70, 120, 230]);
        frame.parts.push(Part::Shapes(vec![ui::shape::Shape::new(
            ui::shape::ShapeKind::Fill,
            [x, y, x + 15, y + 11],
            a,
            paint,
        )]));
        let layout =
            Arc::new(text::layout(&font, 8.0 + (i % 3) as f32, &format!("{}", i % 10), None, text::Align::Left));
        let ink = ui::text_adapter::ink(&layout);
        let t = ui::Text { layout, x: x + 4, y, color: 0xffffff, alpha: 255, ink, clip: None };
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

/// Direct3D 12 on the graphics card, or `None` (said) where there is none.
fn card() -> Option<D3d12Renderer> {
    match D3d12Renderer::headless(W, H, RenderSettings::default(), false) {
        Ok(gpu) if !gpu.software() => Some(gpu),
        _ => {
            eprintln!("skipped: no graphics card with Direct3D 12 here");
            None
        }
    }
}

#[test]
fn a_thousand_processor_pictures_shown_hold_the_card_steady() {
    // The `--cpu` window: each frame a picture from the processor, shown and presented.
    let Some(mut gpu) = card() else { return };
    let picture: Vec<u32> = (0..W * H).map(|i| (i as u32).wrapping_mul(2_654_435_761) >> 8).collect();
    let show = |gpu: &mut D3d12Renderer| {
        gpu.show_pixels(&picture, W, H).unwrap();
        gpu.present(false).unwrap();
    };
    (0..10).for_each(|_| show(&mut gpu));
    let warm = gpu.usage();
    (0..1000).for_each(|_| show(&mut gpu));
    assert_eq!(gpu.usage(), warm, "what the card holds after 1,000 more pictures");
    assert_eq!(gpu.pixels().unwrap(), picture, "the last picture is shown as it is");
}

/// The CPU's UI rule (`ui/draw.rs`) applied to the card's frame without the UI.
fn cpu_over_the_cards_frame(gpu: &mut D3d12Renderer, frame: &ui::Frame) -> Vec<u32> {
    let scene = World::Demo.build(None);
    gpu.render_panes(&scene, &[Pane::full(World::Demo.orbit_camera(1.0))], 1.0).unwrap();
    let mut pixels = gpu.pixels().unwrap();
    ui::draw_frame(frame, &mut pixels, W, H, &mut Glyphs::default());
    pixels
}

#[test]
fn hundreds_of_text_blocks_between_panels_draw_as_on_the_cpu() {
    let Some(mut d12) = card() else { return };
    let frame = busy();
    let (a, b) = (cpu_over_the_cards_frame(&mut d12, &frame), draw(&mut d12, &frame));
    let d = lumel::compare::compare(&a, &b, W, 3);
    assert_eq!(d.different, 0, "Direct3D 12 drew the busy UI differently: {d:?}");
}

#[test]
fn twelve_hundred_shapes_with_labels_at_three_sizes_draw_as_on_the_cpu() {
    // Each run binds other views: past a frame's room for them, Direct3D 12 must still draw.
    let Some(mut d12) = card() else { return };
    let frame = shapes_and_labels();
    let (a, b) = (cpu_over_the_cards_frame(&mut d12, &frame), draw(&mut d12, &frame));
    let d = lumel::compare::compare(&a, &b, W, 3);
    assert_eq!(d.different, 0, "Direct3D 12 drew the shapes and labels differently: {d:?}");
    // And again, frame after frame: what a frame bound is free again the next
    // (the first frame outgrew the views' room and went on in a bigger heap).
    draw(&mut d12, &frame);
    let warm = d12.usage();
    for _ in 0..3 {
        assert_eq!(draw(&mut d12, &frame), b, "the same frame draws the same");
    }
    assert_eq!(d12.usage(), warm, "what the card holds after three more frames");
}
