//! (ignored) Where a UI frame's time goes, on menu.scene's menu and HUD at
//! 1280x720: layout, building the frame, drawing it on the CPU. Median of 9
//! runs of 200 frames each. `cargo test --release --test ui_speed -- --ignored --nocapture`

use lumel::text::Glyphs;
use lumel::ui::{self, Ui, UiState, Values};
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
#[ignore]
fn ui_frame_times() {
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    state.show(&ui, ui.screen("hud").unwrap());
    let size = (1280, 720);
    let values = Values { score: 2, steps: 600, coins_left: 1, fps: 60, ..Values::default() };
    let mut pixels = vec![0x406080u32; size.0 * size.1];
    let mut glyphs = Glyphs::default();
    let (mut lay, mut build, mut draw, mut text) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..9 {
        let (mut a, mut b, mut c, mut d) = (0.0, 0.0, 0.0, 0.0);
        for _ in 0..200 {
            let t = Instant::now();
            let laid = ui::layout(&ui, &state, size, &values);
            a += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let frame = ui::frame(&ui, &state, &laid);
            b += t.elapsed().as_secs_f64();
            for part in &frame.parts {
                let t = Instant::now();
                let one = ui::Frame { parts: vec![part.clone()], atlas: frame.atlas.clone() };
                ui::draw_frame(&one, &mut pixels, size.0, size.1, &mut glyphs);
                let spent = t.elapsed().as_secs_f64();
                match part {
                    ui::Part::Text(_) => d += spent,
                    _ => c += spent,
                }
            }
        }
        lay.push(a * 5.0);
        build.push(b * 5.0);
        draw.push(c * 5.0);
        text.push(d * 5.0);
    }
    println!(
        "per frame: layout {:.3} ms, frame {:.3} ms, CPU panels {:.3} ms, CPU text {:.3} ms",
        median(lay),
        median(build),
        median(draw),
        median(text)
    );
}
