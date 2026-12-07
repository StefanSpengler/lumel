//! UI rectangles on the graphics card against the CPU: the same quads over
//! the same picture must give exactly the same pixels (the blend rule in
//! `ui/draw.rs`), on the card and on WARP. Prints how many pixels differ
//! with `--nocapture`.

#![cfg(windows)]

use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::RenderSettings;
use lumel::ui::{self, Quad, Ui, UiState, Values};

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

/// A pause menu over a HUD, laid out at the test's size, then many small
/// overlapping see-through quads with every 17th alpha.
fn quads() -> Vec<Quad> {
    let text = "lumel ui 1\nfont f missing.ttf\nscreen hud\n  anchor top-left 40 40\n  width 600\n  height 120\n  \
        color 0 0 0 0.5\n  font f\n  size 48\n  shown\ntext hud/score\n  label \"Score: {score}\"\n\
        screen pause\n  input ui\n  width 900\n  height 700\n  color 0.05 0.05 0.1 0.75\n  padding 40\n  gap 24\n  \
        font f\n  size 56\n  shown\nbutton pause/resume\n  label \"Resume\"\nbutton pause/quit\n  label \"Quit\"\n";
    let (file, problems) = ui::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let ui = Ui::build(&[("t.ui".into(), file)]);
    let state = UiState::start(&ui);
    let laid = ui::layout(&ui, &state, (W, H), &Values { score: 12, ..Values::default() });
    let mut quads = ui::quads(&ui, &state, &laid);
    assert!(quads.len() > 50, "panels, buttons and the boxes of letters without a font file");
    for i in 0..256 {
        let (x, y) = ((i * 37 % W) as i32, (i * 23 % H) as i32);
        let rgba = [(i * 41 % 256) as u8, (i * 97 % 256) as u8, (i * 13 % 256) as u8, (i * 17 % 256) as u8];
        quads.push(Quad { x0: x - 5, y0: y - 3, x1: x + 9, y1: y + 6, rgba });
    }
    quads
}

fn check(software: bool) {
    let (picture, quads) = (background(), quads());
    let mut cpu = picture.clone();
    ui::paint(&quads, &mut cpu, W, H);
    let mut gpu = GpuRenderer::headless(W, H, RenderSettings::default(), GpuOptions { software, debug: false })
        .expect("a device opens");
    gpu.show_pixels(&picture, W, H).expect("the picture uploads");
    gpu.draw_ui(&quads).expect("the quads draw");
    let card = gpu.pixels().expect("the pixels read back");
    let different = cpu.iter().zip(&card).filter(|(a, b)| a != b).count();
    println!("{}: {different} of {} pixels differ", gpu.adapter(), W * H);
    assert_ne!(cpu, picture, "the UI drew something");
    assert_eq!(different, 0, "{}: the card must blend exactly like the CPU", gpu.adapter());
}

#[test]
fn ui_quads_match_the_cpu_exactly_on_the_graphics_card() {
    check(false);
}

#[test]
fn ui_quads_match_the_cpu_exactly_on_warp() {
    check(true);
}
