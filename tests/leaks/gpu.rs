//! The leak checks' cycles on the graphics card: renderers made, drawn,
//! resized and dropped; frames of a running world with its UI; worlds
//! switched under one renderer. Besides the heap, the COM references the
//! engine holds ([`lumel::sys::com::live`]) must come back to where they were.
//! On the card if there is one, else on WARP; skipped with a note if neither works.

use super::cycles::{game, reshape_area_lights, Running};
use super::Check;
use lumel::control::command::{Ease, SceneValue};
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::{Pane, RenderSettings};
use lumel::sys::com::live;
use lumel::text::Glyphs;
use lumel::ui::{self, Ui, UiState, Values};

/// A headless renderer: the card's, else WARP's; `None` (said once) if neither works.
fn renderer(width: usize, height: usize) -> Option<GpuRenderer> {
    let make = |software| {
        GpuRenderer::headless(width, height, RenderSettings::default(), GpuOptions { software, debug: false })
    };
    // `LEAKS_WARP=1`: WARP even with a card, to tell the driver's handles from ours.
    let warp = std::env::var_os("LEAKS_WARP").is_some();
    make(warp).or_else(|_| make(true)).ok()
}

/// Draws `run`'s world (and `ui`, if given) once.
fn frame(gpu: &mut GpuRenderer, run: &Running, ui: Option<(&Ui, &UiState, &mut Glyphs)>) {
    let camera = run.game.view(&run.player);
    gpu.render_panes(run.game.scene(), &[Pane::full(camera)], run.player.time()).unwrap();
    if let Some((ui, state, glyphs)) = ui {
        let size = (gpu.width(), gpu.height());
        let laid = ui::layout(ui, state, size, &Values::default());
        gpu.draw_ui(&ui::frame(ui, state, &laid), glyphs).unwrap();
    }
}

/// One renderer's whole life: made, two frames, resized, a frame, finished, dropped.
fn lifetime(run: &Running) {
    let mut gpu = renderer(320, 180).expect("checked before");
    frame(&mut gpu, run, None);
    frame(&mut gpu, run, None);
    gpu.resize(400, 240).unwrap();
    frame(&mut gpu, run, None);
    gpu.finish().unwrap();
}

pub fn checks() -> Vec<Check> {
    let Some(probe) = renderer(64, 64) else {
        println!("leaks: graphics card checks skipped: no Direct3D 11 device, not even WARP");
        return Vec::new();
    };
    let card = !probe.adapter().contains("Basic Render");
    let options = GpuOptions { software: !card, debug: true };
    if GpuRenderer::headless(64, 64, RenderSettings::default(), options).is_err() {
        println!(
            "leaks: SETUP GAP: no Direct3D debug layer (Windows' optional feature Graphics Tools), so the \
             device's live objects can't be listed; the COM references the engine holds are counted instead"
        );
    }
    println!("leaks: graphics card checks on {}", probe.adapter());
    if card {
        println!("leaks: (private bytes and handles are the card driver's: run with LEAKS_WARP=1 to judge them)");
    }
    drop(probe);
    let showcase = Running::new(game("scenes/showcase.scene"));
    let mut running = Running::new(game("scenes/menu.scene"));
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    for s in 0..ui.screens.len() {
        state.show(&ui, s);
    }
    let mut glyphs = Glyphs::default();
    let mut gpu = renderer(320, 180).expect("checked above");
    let mut switching = renderer(320, 180).expect("checked above");
    let (mut sky, mut sky_gpu) = (Running::new(game("scenes/demo.scene")), renderer(320, 180).expect("checked above"));
    let (mut lit, mut lit_gpu) = (Running::new(game("scenes/area.scene")), renderer(320, 180).expect("checked above"));
    let (plain, mut lit_step) = (Running::new(game("scenes/demo.scene")), 0usize);
    let checks = vec![
        Check::new("gpu renderer made, drawn, resized, dropped", move || lifetime(&showcase)).rounds(2, 10),
        Check::new("gpu area lights: shapes and sizes changed, resized, scene switched", move || {
            // Eight frames a round: every shape and size on the lamps, two sizes of picture, then a
            // world without lights between (the soft shadow's tile and the lamp rows stay or go).
            for k in 0..8 {
                lit_step += 1;
                reshape_area_lights(&mut lit, lit_step);
                let size = [(320, 180), (400, 240)][k % 2];
                lit_gpu.resize(size.0, size.1).unwrap();
                frame(&mut lit_gpu, if k % 4 == 3 { &plain } else { &lit }, None);
            }
            lit_gpu.finish().unwrap();
        }),
        Check::new("gpu frames with UI (running)", move || {
            for _ in 0..10 {
                running.steps(1);
                frame(&mut gpu, &running, Some((&ui, &state, &mut glyphs)));
            }
            gpu.finish().unwrap();
        }),
        Check::new("gpu worlds switched under one renderer", move || {
            for path in ["scenes/showcase.scene", "scenes/physics.scene", "scenes/models.scene"] {
                let run = Running::new(game(path));
                frame(&mut switching, &run, None);
                frame(&mut switching, &run, None);
            }
            switching.finish().unwrap();
        })
        .rounds(2, 8),
        Check::new("gpu physical sky and aerial perspective changed, resized", move || {
            // The same 6 changes each round: the sun climbs, the air and aerial-scale change, the gradient once.
            for k in 0..6 {
                let set = |run: &mut Running, name: &str, words: &[&str]| {
                    let p = SceneValue::ALL.into_iter().find(|p| p.name() == name).expect("a scene property");
                    let value = p.read(words).expect("in range");
                    run.game.set_scene(p, value, 0.0, Ease::Linear).unwrap();
                };
                let model = if k == 5 { "gradient" } else { "physical" };
                set(&mut sky, "sky-model", &[model]);
                set(&mut sky, "sun-angle", &["-40", &format!("{}", 3 + 7 * k)]);
                set(&mut sky, "aerial-scale", &[["1", "300", "0"][k % 3]]);
                set(&mut sky, "mie-anisotropy", &[["0.8", "0.6"][k % 2]]);
                set(&mut sky, "rayleigh-scattering", &[["5.802", "11"][k / 3], "13.558", "33.1"]);
                let size = [(320, 180), (400, 240)][k % 2];
                sky_gpu.resize(size.0, size.1).unwrap();
                frame(&mut sky_gpu, &sky, None);
            }
            sky_gpu.finish().unwrap();
        })
        .rounds(2, 8),
    ];
    checks.into_iter().map(|c| c.driver(card)).collect()
}

/// COM references held: back where they were after renderers come and go,
/// and flat while one keeps drawing and resizing.
pub fn held_checks() -> Vec<(&'static str, Result<String, String>)> {
    if renderer(64, 64).is_none() {
        return Vec::new();
    }
    let run = Running::new(game("scenes/showcase.scene"));
    let before = live();
    for _ in 0..5 {
        lifetime(&run);
    }
    let after = live();
    let line = format!("{before} COM references held before 5 renderers, {after} after");
    let lives = ("gpu COM references after renderers", if after == before { Ok(line) } else { Err(line) });
    let mut gpu = renderer(320, 180).expect("checked above");
    let mut round = |i: usize| {
        let size = [(320, 180), (400, 240)][i % 2];
        gpu.resize(size.0, size.1).unwrap();
        frame(&mut gpu, &run, None);
        gpu.finish().unwrap();
    };
    (0..3).for_each(&mut round);
    let start = live();
    (3..23).for_each(&mut round);
    let end = live();
    let line = format!("{start} COM references held, {end} after 20 resizes and frames");
    vec![lives, ("gpu COM references while drawing", if end == start { Ok(line) } else { Err(line) })]
}
