//! The UI on the graphics card against the CPU: the same frame (panels and
//! text, interleaved) over the same picture must give exactly the same
//! pixels (the rules in `ui/draw.rs` and `text/draw.rs`), on the card and on
//! WARP. Prints how many pixels differ with `--nocapture`.

#![cfg(windows)]

use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::RenderSettings;
use lumel::text::Glyphs;
use lumel::ui::{self, Frame, Part, Quad, Ui, UiState, Values};

const W: usize = 320;
const H: usize = 180;

/// A picture with every level of every channel somewhere, so each blend meets many backgrounds.
fn background() -> Vec<u32> {
    (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as u32, (i / W) as u32);
            ((x * 255 / (W as u32 - 1)) << 16) | ((y * 255 / (H as u32 - 1)) << 8) | ((x * 7 + y * 13) & 0xff)
        })
        .collect()
}

/// A pause menu (its font file missing: boxes) over a HUD (the repo's
/// font), laid out at the test's size, then many small overlapping
/// see-through quads with every 17th alpha, then the text again over them.
fn frame() -> Frame {
    let text =
        "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nfont g missing.ttf\nscreen hud\n  anchor top-left 40 40\n  \
        width 600\n  height 120\n  color 0 0 0 0.5\n  font f\n  size 48\n  shown\ntext hud/score\n  \
        label \"Score: {score}\"\n  text-color 1 0.8 0.2 0.7\nscreen pause\n  input ui\n  width 900\n  height 700\n  \
        color 0.05 0.05 0.1 0.75\n  padding 40\n  gap 24\n  font g\n  size 56\n  shown\nbutton pause/resume\n  \
        label \"Resume\"\nbutton pause/quit\n  label \"Quit\"\n  font f\n";
    let (file, problems) = ui::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let ui = Ui::build(&[("t.ui".into(), file)]);
    let state = UiState::start(&ui);
    let laid = ui::layout(&ui, &state, (W, H), &Values { score: 12, ..Values::default() });
    let mut frame = ui::frame(&ui, &state, &laid);
    let texts: Vec<_> = frame.parts.iter().filter(|p| matches!(p, Part::Text(_))).cloned().collect();
    assert!(!texts.is_empty(), "text and panels: {}", frame.parts.len());
    let quads = (0..256)
        .map(|i| {
            let (x, y) = ((i * 37 % W) as i32, (i * 23 % H) as i32);
            let rgba = [(i * 41 % 256) as u8, (i * 97 % 256) as u8, (i * 13 % 256) as u8, (i * 17 % 256) as u8];
            Quad { x0: x - 5, y0: y - 3, x1: x + 9, y1: y + 6, rgba }
        })
        .collect();
    frame.parts.push(Part::Panels(quads));
    frame.parts.extend(texts);
    frame
}

fn check(software: bool) {
    let (picture, frame) = (background(), frame());
    let mut cpu = picture.clone();
    ui::draw_frame(&frame, &mut cpu, W, H, &mut Glyphs::default());
    let mut gpu = GpuRenderer::headless(W, H, RenderSettings::default(), GpuOptions { software, debug: false })
        .expect("a device opens");
    gpu.show_pixels(&picture, W, H).expect("the picture uploads");
    gpu.draw_ui(&frame, &mut Glyphs::default()).expect("the frame draws");
    let card = gpu.pixels().expect("the pixels read back");
    let different = cpu.iter().zip(&card).filter(|(a, b)| a != b).count();
    println!("{}: {different} of {} pixels differ", gpu.adapter(), W * H);
    assert_ne!(cpu, picture, "the UI drew something");
    assert_eq!(different, 0, "{}: the card must draw the UI exactly like the CPU", gpu.adapter());
}

#[test]
fn the_ui_matches_the_cpu_exactly_on_the_graphics_card() {
    check(false);
}

#[test]
fn the_ui_matches_the_cpu_exactly_on_warp() {
    check(true);
}

#[test]
fn the_frames_post_time_takes_in_the_ui_drawn_after_it() {
    // 200 see-through quads over the whole picture: far more work than post alone.
    let (w, h) = (640, 360);
    let quad = Quad { x0: 0, y0: 0, x1: w as i32, y1: h as i32, rgba: [40, 80, 160, 100] };
    let mut heavy = Frame::default();
    heavy.parts.push(Part::Panels(vec![quad; 200]));
    let world = lumel::demo::World::Demo;
    let (scene, camera) = (world.build(None), world.default_camera());
    let mut gpu = GpuRenderer::headless(w, h, RenderSettings::default(), GpuOptions::default()).unwrap();
    let mut post = |ui: Option<&Frame>| {
        gpu.finish().unwrap();
        gpu.take_average_times();
        for _ in 0..5 {
            gpu.render(&scene, &camera, 1.0).unwrap();
            if let Some(frame) = ui {
                gpu.draw_ui(frame, &mut Glyphs::default()).unwrap();
            }
        }
        gpu.finish().unwrap();
        gpu.take_average_times().expect("the frames were timed").post
    };
    let (alone, with_ui) = (post(None), post(Some(&heavy)));
    println!("{}: post {alone:.3} ms alone, {with_ui:.3} ms with the UI", gpu.adapter());
    assert!(with_ui > 2.0 * alone && with_ui - alone > 0.05, "post {alone} ms alone, {with_ui} ms with the UI");
}
