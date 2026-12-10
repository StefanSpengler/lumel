//! The leak checks' cycles on Direct3D 12, after the incidents others hit:
//! descriptors made per frame and never recycled, upload memory freed (or
//! kept) past its fence, views keeping resources alive, ray tracing scratch
//! buffers orphaned on every rebuild (Unreal 5.7), acceleration structures
//! leaked when recreated (Unity DXR). So: renderers made and dropped, many
//! frames with resizes, culling and spinners on the card, worlds switched
//! (every mesh and structure made anew), tracing turned on and off, and the
//! fog's light volume (compute buffers that grow with the grid) toggled,
//! made finer and coarser across resizes.
//! Besides the heap, the COM references held ([`lumel::sys::com::live`]) and
//! what the renderer holds on the card ([`D3d12Renderer::usage`]) must stay put.
//! On the card if Direct3D 12 opens there, else on WARP; skipped with a note.

use super::cycles::{game, Running};
use super::Check;
use lumel::control::command::{Ease, SceneValue};
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::render::{Pane, RenderSettings};
use lumel::scene::Scene;
use lumel::sys::com::live;
use lumel::text::{self, Glyphs};
use lumel::ui::{self, Ui, UiState, Values};
use std::sync::Arc;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, ..RenderSettings::default() }
}

/// A headless renderer: the card's, else WARP's; `None` if Direct3D 12 opens on neither.
fn renderer(width: usize, height: usize) -> Option<D3d12Renderer> {
    // `LEAKS_WARP=1`: WARP even with a card, to tell the driver's handles from ours.
    let warp = std::env::var_os("LEAKS_WARP").is_some();
    let make = |software| D3d12Renderer::headless(width, height, settings(), software);
    make(warp).or_else(|_| make(true)).ok()
}

/// Traced shadows on where the card can trace them (each check still runs without).
fn traced(width: usize, height: usize) -> D3d12Renderer {
    let mut gpu = renderer(width, height).expect("checked before");
    let _ = gpu.set_ray_traced_shadows(true);
    gpu
}

fn frame(gpu: &mut D3d12Renderer, run: &Running) {
    let camera = run.game.view(&run.player);
    gpu.render_panes(run.game.scene(), &[Pane::full(camera)], run.player.time()).unwrap();
}

/// One renderer's whole life: made, two frames, resized, a frame, finished, dropped.
fn lifetime(run: &Running) {
    let mut gpu = traced(320, 180);
    frame(&mut gpu, run);
    frame(&mut gpu, run);
    gpu.resize(400, 240).unwrap();
    frame(&mut gpu, run);
    gpu.finish().unwrap();
}

/// A hidden window (the built-in STATIC class, never shown) for a swap chain.
pub struct Hidden(pub lumel::sys::win32::Hwnd);

impl Hidden {
    pub fn new() -> Hidden {
        use lumel::sys::win32::{CreateWindowExW, GetModuleHandleW, WS_POPUP};
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let null = std::ptr::null_mut();
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let hwnd = unsafe {
            CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 320, 180, null, null, instance, null)
        };
        assert!(!hwnd.is_null(), "a hidden window opens");
        Hidden(hwnd)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe { lumel::sys::win32::DestroyWindow(self.0) };
    }
}

/// A window's renderer made, drawn and presented at three sizes, dropped, its window closed.
fn windowed(run: &Running, software: bool) {
    let window = Hidden::new();
    // SAFETY: `window` is closed only after the renderer drops.
    let mut gpu = unsafe { D3d12Renderer::for_window(window.0, 320, 180, settings(), software) }.unwrap();
    let _ = gpu.set_ray_traced_shadows(true);
    for (w, h) in [(320, 180), (400, 240), (256, 144)] {
        gpu.resize(w, h).unwrap();
        frame(&mut gpu, run);
        gpu.present(false).unwrap();
    }
    gpu.finish().unwrap();
    drop(gpu);
}

/// The menu and HUD (every screen shown) at three sizes, with a text block at
/// 40 sizes over the round: more than `Glyphs` keeps (32), so atlases are made,
/// grown and dropped every round, and the text targets made again per size.
fn ui_rounds() -> impl FnMut(&mut D3d12Renderer) {
    let running = Running::new(game("scenes/menu.scene"));
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    for s in 0..ui.screens.len() {
        state.show(&ui, s);
    }
    let laid = ui::layout(&ui, &state, (320, 180), &Values::default());
    let font = (ui::frame(&ui, &state, &laid).parts.iter())
        .find_map(|p| match p {
            ui::Part::Text(t) => t.first().map(|t| t.layout.font.clone()),
            _ => None,
        })
        .expect("the menu has text");
    let texts: Vec<ui::Text> = (0..40)
        .map(|k| {
            let layout = Arc::new(text::layout(&font, 9.0 + k as f32 * 1.5, "Leak 0123", None, text::Align::Left));
            let ink = ui::text_adapter::ink(&layout);
            ui::Text { layout, x: 8, y: 8, color: 0xffffff, alpha: 255, ink, clip: None }
        })
        .collect();
    let mut glyphs = Glyphs::default();
    move |gpu| {
        for (k, extra) in texts.iter().enumerate() {
            let size = [(320, 180), (400, 240), (256, 144)][k % 3];
            gpu.resize(size.0, size.1).unwrap();
            frame(gpu, &running);
            let laid = ui::layout(&ui, &state, size, &Values::default());
            let mut drawn = ui::frame(&ui, &state, &laid);
            drawn.parts.push(ui::Part::Text(vec![extra.clone()]));
            gpu.draw_ui(&drawn, &mut glyphs).unwrap();
        }
        gpu.finish().unwrap();
    }
}

/// The city with occlusion culling on, its depth pyramid made again at each of two sizes.
fn occlusion_rounds() -> impl FnMut(&mut D3d12Renderer) {
    let run = Running::new(game("scenes/city.scene"));
    let mut scene = run.game.scene().clone();
    scene.env.occlusion_culling = true;
    let camera = run.game.view(&run.player);
    move |gpu| {
        for k in 0..8 {
            if k % 4 == 0 {
                let size = [(320, 180), (400, 240)][k / 4];
                gpu.resize(size.0, size.1).unwrap();
            }
            gpu.render_panes(&scene, &[Pane::full(camera)], k as f32 * 0.1).unwrap();
        }
        gpu.finish().unwrap();
    }
}

/// The stress world (culled on the card) with every object spinning (turned on the card).
fn spinning() -> Scene {
    let mut scene = World::Stress { objects: 1_500 }.build(None);
    for (i, o) in scene.objects.iter_mut().enumerate() {
        o.spin = Vec3::new(0.0, 0.5 + (i % 7) as f32 * 0.1, 0.2);
    }
    scene
}

pub fn checks() -> Vec<Check> {
    let Some(probe) = renderer(64, 64) else {
        println!("leaks: Direct3D 12 checks skipped: no Direct3D 12 device, not even WARP");
        return Vec::new();
    };
    let card = !probe.software();
    let rays = probe.can_trace_shadows();
    println!("leaks: Direct3D 12 checks on {} (traced shadows: {rays})", probe.adapter());
    drop(probe);
    let showcase = Running::new(game("scenes/showcase.scene"));
    let window_world = Running::new(game("scenes/demo.scene"));
    let (stress, world) = (spinning(), World::Stress { objects: 1_500 });
    let mut busy = traced(320, 180);
    let mut switching = traced(320, 180);
    let mut toggled = renderer(320, 180).expect("checked above");
    let mut temporal = renderer(320, 180).expect("checked above");
    let temporal_world = World::Demo.build(None);
    let demo = World::Demo.build(None);
    let mut step = 0usize;
    let mut screened = renderer(320, 180).expect("checked above");
    let mut shaded = demo.clone();
    let mut round = 0usize;
    let mut cutting = traced(320, 180);
    let (cutouts, plain) = (Running::new(game("scenes/cutout.scene")), Running::new(game("scenes/demo.scene")));
    let (mut ui_round, mut ui_gpu) = (ui_rounds(), renderer(320, 180).expect("checked above"));
    let (mut occl_round, mut occl_gpu) = (occlusion_rounds(), renderer(320, 180).expect("checked above"));
    let (mut misty, mut fog_gpu) = (Running::new(game("scenes/fog.scene")), traced(320, 180));
    let bouncing = Running::new(game("scenes/showcase.scene"));
    let (mut lit, bounce_camera) = (bouncing.game.scene().clone(), bouncing.game.view(&bouncing.player));
    let mut bounce = renderer(320, 180).expect("checked above");
    let mut menu = Running::new(game("scenes/menu.scene"));
    let menu_ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut menu_state = UiState::start(&menu_ui);
    for s in 0..menu_ui.screens.len() {
        menu_state.show(&menu_ui, s);
    }
    let (mut menu_glyphs, mut menu_gpu) = (Glyphs::default(), renderer(320, 180).expect("checked above"));
    let (mut sky, mut sky_gpu) = (Running::new(game("scenes/demo.scene")), renderer(320, 180).expect("checked above"));
    let checks = vec![
        Check::new("gpu12 renderer made, drawn, resized, dropped", move || lifetime(&showcase)).rounds(2, 10),
        Check::new("gpu12 window swap chain made, resized, dropped", move || windowed(&window_world, !card))
            .rounds(2, 10),
        Check::new("gpu12 frames: card culling, spinners, resizes", move || {
            // The same 10 frames each round: two sizes, an orbit, the world turning.
            for k in 0..10 {
                if k % 5 == 0 {
                    let size = [(320, 180), (400, 240)][k / 5];
                    busy.resize(size.0, size.1).unwrap();
                }
                let camera = world.orbit_camera(k as f32);
                busy.render_panes(&stress, &[Pane::full(camera)], k as f32 * 0.3).unwrap();
            }
            busy.finish().unwrap();
        }),
        Check::new("gpu12 worlds switched under one renderer", move || {
            for path in ["scenes/showcase.scene", "scenes/physics.scene", "scenes/models.scene"] {
                let run = Running::new(game(path));
                frame(&mut switching, &run);
                frame(&mut switching, &run);
            }
            switching.finish().unwrap();
        })
        .rounds(2, 8),
        Check::new("gpu12 traced shadows turned on and off", move || {
            // On for two frames (structures built, then refit), off for one, each round.
            for on in [true, true, false] {
                let _ = toggled.set_ray_traced_shadows(on);
                step += 1;
                toggled.render(&demo, &World::Demo.orbit_camera(step as f32 % 7.0), 1.0).unwrap();
            }
            toggled.finish().unwrap();
        }),
        Check::new("gpu12 ambient occlusion and contact on, off, resized", move || {
            // Their pictures are made with the targets' size and again after each resize.
            for (k, on) in [true, true, false, true].into_iter().enumerate() {
                (shaded.env.ao.on, shaded.env.contact.on) = (on, on);
                // Half and full size; the demo's floor is `shadow off`, so which surfaces cast is drawn too.
                shaded.env.ao.resolution = 1 + (k as u32 % 2);
                if k == 1 {
                    let size = [(320, 180), (400, 240)][round % 2];
                    screened.resize(size.0, size.1).unwrap();
                }
                screened.render(&shaded, &World::Demo.default_camera(), 1.0).unwrap();
            }
            round += 1;
            screened.finish().unwrap();
        }),
        Check::new("gpu12 cutouts in and out: alpha-testing pipelines, traced corners", move || {
            // The cutout scene makes the corners buffer and the cut pipelines; the demo, with
            // no cutout, releases the corners; back again makes them anew.
            for run in [&cutouts, &plain, &cutouts] {
                frame(&mut cutting, run);
                frame(&mut cutting, run);
            }
            cutting.finish().unwrap();
        })
        .rounds(2, 8),
        Check::new("gpu12 temporal anti-aliasing and depth of field on, off, resized", move || {
            // Their targets are made again at each size and kept while they are off.
            round += 1;
            let size = [(320, 180), (400, 240)][round % 2];
            temporal.resize(size.0, size.1).unwrap();
            let mut camera = World::Demo.default_camera();
            for on in [true, true, true, false] {
                camera.film.antialiasing =
                    if on { lumel::render::taa::Method::Taa } else { lumel::render::taa::Method::Fxaa };
                camera.film.dof.on = on;
                temporal.render(&temporal_world, &camera, 1.0).unwrap();
            }
            temporal.finish().unwrap();
        }),
        Check::new("gpu12 UI and text: atlases made and dropped, resizes", move || ui_round(&mut ui_gpu)).rounds(2, 6),
        Check::new("gpu12 occlusion culling: the pyramid made again on resizes", move || occl_round(&mut occl_gpu)),
        Check::new("gpu12 fog light volume on, off, finer, coarser, resized", move || {
            // The same 6 frames each round: the volume's buffers grow (finer, bigger) and are kept or remade.
            for k in 0..6 {
                let set = |run: &mut Running, name: &str, word: &str| {
                    let p = SceneValue::ALL.into_iter().find(|p| p.name() == name).expect("a scene property");
                    run.game.set_scene(p, p.read(&[word]).expect("in range"), 0.0, Ease::Linear).unwrap();
                };
                set(&mut misty, "fog-quality", ["low", "high", "medium"][k % 3]);
                set(&mut misty, "fog-light", ["1.5", "0"][k / 5]);
                set(&mut misty, "fog-noise", ["0.5", "0"][k / 5]);
                let size = [(320, 180), (400, 240)][k % 2];
                fog_gpu.resize(size.0, size.1).unwrap();
                frame(&mut fog_gpu, &misty);
            }
            // The last frame's fog needs no volume: the card memory came back.
            assert_eq!(fog_gpu.fog_held(), 0, "the fog volume's buffers are let go");
            fog_gpu.finish().unwrap();
        })
        .rounds(2, 8),
        Check::new("gpu12 bounce light: card, laid out again, resized, processor, off", move || {
            // Traced on the card where it can (twice: all, then a slice), the volume laid out
            // again, a resize, the processor tracing instead, then off: every buffer let go.
            for (on, spacing, processor) in
                [(true, 1.0, false), (true, 1.0, false), (true, 2.0, false), (true, 2.5, true), (false, 2.5, false)]
            {
                lit.env.bounce.on = on;
                lit.env.bounce.spacing = spacing;
                bounce.set_bounce_on_processor(processor);
                bounce.render(&lit, &bounce_camera, 24.0).unwrap();
            }
            bounce.resize(400, 240).unwrap();
            bounce.render(&lit, &bounce_camera, 24.0).unwrap();
            bounce.resize(320, 180).unwrap();
            bounce.finish().unwrap();
        })
        .rounds(2, 10),
        Check::new("gpu12 frames with UI (running)", move || {
            for _ in 0..10 {
                menu.steps(1);
                frame(&mut menu_gpu, &menu);
                let laid = ui::layout(&menu_ui, &menu_state, (320, 180), &Values::default());
                menu_gpu.draw_ui(&ui::frame(&menu_ui, &menu_state, &laid), &mut menu_glyphs).unwrap();
            }
            menu_gpu.finish().unwrap();
        }),
        Check::new("gpu12 physical sky and aerial perspective changed, resized", move || {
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
                frame(&mut sky_gpu, &sky);
            }
            sky_gpu.finish().unwrap();
        })
        .rounds(2, 8),
    ];
    checks.into_iter().map(|c| c.driver(card)).collect()
}

/// COM references held and what one renderer holds on the card: back where
/// they were after renderers come and go, flat while one keeps drawing.
pub fn held_checks() -> Vec<(&'static str, Result<String, String>)> {
    let Some(probe) = renderer(64, 64) else { return Vec::new() };
    let software = probe.software();
    drop(probe);
    let run = Running::new(game("scenes/showcase.scene"));
    let before = live();
    for _ in 0..5 {
        lifetime(&run);
        windowed(&run, software);
    }
    let after = live();
    let line = format!("{before} COM references held before 5 renderers and 5 windows' ones, {after} after");
    let lives = ("gpu12 COM references after renderers", if after == before { Ok(line) } else { Err(line) });
    let (stress, world) = (spinning(), World::Stress { objects: 1_500 });
    let mut gpu = traced(320, 180);
    // The same 6 frames over and over: both sizes, both worlds, six views.
    let mut round = |i: usize| {
        let k = i % 6;
        let size = [(320, 180), (400, 240)][k % 2];
        gpu.resize(size.0, size.1).unwrap();
        let scene = if k % 3 == 0 { run.game.scene() } else { &stress };
        gpu.render_panes(scene, &[Pane::full(world.orbit_camera(k as f32))], k as f32).unwrap();
        gpu.finish().unwrap();
        gpu.usage()
    };
    // Warm: three passes over the six. The ring doubles until the biggest frame fits, a few
    // writes into each grown part: measured 64 KB, 256 KB, 512 KB, then 1 MB from frame 7 on.
    let warm = (0..18).map(&mut round).last().unwrap();
    let start = live();
    let end_usage = (18..72).map(&mut round).last().unwrap();
    let end = live();
    let line = format!(
        "{start} COM references, {} resources, {} views, {} structures, {} KB ring held; after 54 resizes and \
         frames {end}, {}, {}, {}, {} KB",
        warm.resources,
        warm.views,
        warm.structures,
        warm.ring_bytes >> 10,
        end_usage.resources,
        end_usage.views,
        end_usage.structures,
        end_usage.ring_bytes >> 10
    );
    let flat = end == start && end_usage == warm;
    let drawing = ("gpu12 COM references and card objects while drawing", if flat { Ok(line) } else { Err(line) });
    vec![lives, drawing, ui_and_occlusion_held()]
}

/// The same for the UI's and text's objects and the occlusion pyramid: after
/// three warm rounds of [`ui_rounds`] and [`occlusion_rounds`], four more change nothing.
fn ui_and_occlusion_held() -> (&'static str, Result<String, String>) {
    let mut gpu = renderer(320, 180).expect("checked above");
    let (mut ui_round, mut occl_round) = (ui_rounds(), occlusion_rounds());
    let mut round = |_| {
        ui_round(&mut gpu);
        occl_round(&mut gpu);
        (gpu.usage(), gpu.text_atlases())
    };
    // Warm: the ring doubles until the biggest frame fits (measured: 128 KB, 4 MB, then 8 MB from round 3 on).
    let warm = (0..3).map(&mut round).last().unwrap();
    let start = live();
    let end_usage = (3..7).map(&mut round).last().unwrap();
    let end = live();
    let line = format!(
        "{start} COM references, {:?}, {} text atlases held; after 4 rounds of 40 UI frames and 8 occlusion \
         frames {end}, {:?}, {}",
        warm.0, warm.1, end_usage.0, end_usage.1
    );
    let flat = end == start && end_usage == warm;
    ("gpu12 COM references and card objects with UI, text and occlusion", if flat { Ok(line) } else { Err(line) })
}
