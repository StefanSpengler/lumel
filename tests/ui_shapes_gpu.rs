//! The UI's look lines on the graphics card against the CPU: rounded
//! corners, borders on every side and on one, outer and inner shadows,
//! gradients, opacity groups and rounded clips (with text inside), over a
//! picture with every level of every channel. The card must give exactly
//! the CPU's pixels (`ui/shape.rs`), on the card and on WARP. One test per
//! look, so a failure names it; `--nocapture` prints the counts.

#![cfg(windows)]

use lumel::gpu12::D3d12Renderer;
use lumel::render::RenderSettings;
use lumel::text::Glyphs;
use lumel::ui::{self, Frame, Part, Ui, UiState, Values};

const W: usize = 400;
const H: usize = 240;

fn background() -> Vec<u32> {
    (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as u32, (i / W) as u32);
            ((x * 255 / (W as u32 - 1)) << 16) | ((y * 255 / (H as u32 - 1)) << 8) | ((x * 7 + y * 13) & 0xff)
        })
        .collect()
}

/// A screen of `body` (element lines under `screen s`), laid out at W x H.
fn frame(body: &str) -> Frame {
    let text = format!(
        "lumel ui 1\nfont f scenes/fonts/strokes.ttf\nscreen s\n  anchor top-left\n  width 1800\n  height 1080\n  \
         layout row\n  padding 37\n  gap 41\n  font f\n  size 90\n  shown\n{body}"
    );
    let (file, problems) = ui::parse(&text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let ui = Ui::build(&[("t.ui".into(), file)]);
    let state = UiState::start(&ui);
    let laid = ui::layout(&ui, &state, (W, H), &Values::default());
    ui::frame(&ui, &state, &laid)
}

fn check(name: &str, frame: &Frame) {
    assert!(frame.parts.iter().any(|p| !matches!(p, Part::Panels(_) | Part::Text(_))), "{name}: draws shapes");
    for software in [false, true] {
        let picture = background();
        let mut cpu = picture.clone();
        ui::draw_frame(frame, &mut cpu, W, H, &mut Glyphs::default());
        // Two WARP Direct3D 12 renderers drawing at once crash it: the tests take turns on WARP.
        static WARP: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _warp = software.then(|| WARP.lock().unwrap_or_else(|e| e.into_inner()));
        let mut gpu = D3d12Renderer::headless(W, H, RenderSettings::default(), software).expect("a device opens");
        gpu.show_pixels(&picture, W, H).expect("the picture uploads");
        gpu.draw_ui(frame, &mut Glyphs::default()).expect("the frame draws");
        let card = gpu.pixels().expect("the pixels read back");
        let different = cpu.iter().zip(&card).filter(|(a, b)| a != b).count();
        println!("{name} on {}: {different} of {} pixels differ", gpu.adapter(), W * H);
        assert_ne!(cpu, picture, "{name}: the UI drew something");
        if different > 0 {
            let first = cpu.iter().zip(&card).position(|(a, b)| a != b).unwrap();
            panic!(
                "{name} on {}: {different} pixels differ, first at ({}, {}): cpu {:06x} card {:06x}",
                gpu.adapter(),
                first % W,
                first / W,
                cpu[first],
                card[first]
            );
        }
    }
}

#[test]
fn rounded_corners_match() {
    check(
        "radius",
        &frame(
            "panel s/a\n  width 300\n  color 0.9 0.4 0.1 0.8\n  radius 60\npanel s/b\n  width 410\n  color 0.2 0.6 1 1\n  \
             radius 0 120 33.3 7\npanel s/c\n  width 200\n  height 333\n  color 1 1 1 0.5\n  radius 999\n",
        ),
    );
}

#[test]
fn borders_match() {
    check(
        "border",
        &frame(
            "panel s/a\n  width 300\n  color 0.1 0.1 0.1 0.6\n  radius 40\n  border 9 1 1 1 0.7\npanel s/b\n  width 410\n  \
             border-top 13 1 0 0\n  border-left 30 0 1 0 0.5\n  border-bottom 3 0 0 1\n  radius 20 50 0 80\n\
             panel s/c\n  width 300\n  border 2.5 1 0.8 0.2\n",
        ),
    );
}

#[test]
fn lines_match() {
    check(
        "line",
        &frame(
            "panel s/a\n  width 300\n  line 10 20 290 900 6 1 1 1\npanel s/b\n  width 410\n  \
             line 400 40 -60 41 13.5 0.2 0.9 0.4 0.6\npanel s/c\n  width 300\n  line 150 500 150 500 40 1 0 0\npanel s/e\n  width 10\n  line -800 1000 1100 300 3 0 0 1\n\
             panel s/d\n  width 200\n  color 0.1 0.1 0.1\n  line 0 1000 200 0 1.5 0.9 0.8 0.1\n",
        ),
    );
}

#[test]
fn shadows_match() {
    check(
        "shadow",
        &frame(
            "panel s/a\n  width 300\n  height 500\n  color 0.9 0.9 0.95\n  radius 30\n  shadow 20 30 60 5 0 0 0 0.6\n\
             panel s/b\n  width 410\n  color 0.3 0.3 0.4 0.5\n  shadow -10 0 0 12 1 0.2 0.2 0.9\n  \
             inner-shadow 8 12 40 -4 0 0 0 0.8\npanel s/c\n  width 300\n  radius 90 0 90 0\n  color 0.5 0.6 0.2\n  \
             inner-shadow 0 0 90 20 1 1 1 1\n",
        ),
    );
}

#[test]
fn gradients_match() {
    check(
        "gradient",
        &frame(
            "panel s/a\n  width 300\n  radius 50\n  gradient 90\n  stop 0 1 0 0\n  stop 1 0 0 1\npanel s/b\n  width 410\n  \
             gradient 217\n  stop 0 1 1 0 1\n  stop 0.3 0 1 1 0.4\n  stop 0.31 1 0 1 1\n  stop 1 0 0 0 0\n\
             panel s/c\n  width 300\n  gradient -30\n  stop 0.5 0.9 0.9 0.9\n  stop 0.5 0.1 0.1 0.1\n",
        ),
    );
}

#[test]
fn images_match_stretched_fitted_sliced_and_tinted() {
    // A 16x12 picture with every alpha somewhere and hard color steps.
    let pixels: Vec<[u8; 4]> = (0..16 * 12)
        .map(|i| {
            let (x, y) = (i % 16, i / 16);
            [(x * 16) as u8, (y * 21) as u8, if (x + y) % 2 == 0 { 255 } else { 0 }, ((x * 17 + y * 5) % 256) as u8]
        })
        .collect();
    let dir = std::env::temp_dir().join(format!("lumel-ui-image-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p.png");
    std::fs::write(&file, lumel::png::encode_rgba(16, 12, &pixels)).unwrap();
    let f = file.to_string_lossy().replace('\\', "/");
    let svg = dir.join("i.svg");
    std::fs::write(
        &svg,
        "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\"><path d=\"M4 12a8 8 0 1 0 16 0a8 8 0 1 0-16 0\"/><path d=\"M9 12l2 2 4-4\" \
         stroke=\"#e9a94f\"/></svg>",
    )
    .unwrap();
    let v = svg.to_string_lossy().replace('\\', "/");
    let body = format!(
        "image s/a\n  file {f}\n  width 300\n  radius 40\n  tint 1 0.8 0.6 0.9\nimage s/b\n  file {f}\n  width 410\n  \
         fit contain\n  color 0.2 0.2 0.2\nimage s/c\n  file {f}\n  width 300\n  slice 3 4\n  fit stretch\n\
         image s/d\n  file {f}\n  width 200\n  fit cover\n  radius 100\nimage s/e\n  file {v}\n  width 150\n  \
         tint 0.4 0.8 1\n"
    );
    let frame = frame(&body);
    let _ = std::fs::remove_dir_all(&dir);
    check("images", &frame);
}

#[test]
fn images_off_the_picture_and_inside_out_shadows_match() {
    // An image that starts above and left of the picture, and an inner shadow
    // and border wider than half their element (the box turns inside out).
    let text = "lumel ui 1\nscreen s\n  anchor top-left -150 -150\n  scale fixed\n  layout row\n  gap 10\n  shown\n\
        image s/a\n  file scenes/bricks.png\n  width 300\n  height 300\n  radius 20\n\
        panel s/b\n  width 40\n  height 40\n  color 0.5 0.5 0.5\n  inner-shadow 0 0 4 30 0 0 0\n\
        panel s/c\n  width 40\n  height 40\n  color 0.5 0.5 0.5\n  border 30 1 0 0\n";
    let (file, problems) = ui::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let ui = Ui::build(&[("t.ui".into(), file)]);
    let state = UiState::start(&ui);
    let laid = ui::layout(&ui, &state, (W, H), &Values::default());
    check("off the picture", &ui::frame(&ui, &state, &laid));
}

#[test]
fn opacity_and_rounded_clips_match_with_text_inside() {
    check(
        "groups",
        &frame(
            "panel s/a\n  width 500\n  color 0.1 0.2 0.3\n  radius 80\n  clip on\n  opacity 0.6\n  padding 0\n\
             text s/a/t\n  label \"Clipped\"\n  size 200\n  color 1 0.5 0 0.9\n  text-color 0 1 0\n\
             panel s/b\n  width 600\n  opacity 0.35\n  layout column\n  gap 20\n  shadow 0 10 30 0 0 0 0 1\n  \
             color 1 1 1 0.3\npanel s/b/in\n  height 200\n  radius 30\n  clip on\n  color 0 0 0 0.5\n\
             button s/b/in/go\n  label \"Go on\"\n  size 160\n",
        ),
    );
}
