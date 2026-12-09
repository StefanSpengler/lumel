//! The leak checks' cycles on Direct3D 12, after the incidents others hit:
//! descriptors made per frame and never recycled, upload memory freed (or
//! kept) past its fence, views keeping resources alive, ray tracing scratch
//! buffers orphaned on every rebuild (Unreal 5.7), acceleration structures
//! leaked when recreated (Unity DXR). So: renderers made and dropped, many
//! frames with resizes, culling and spinners on the card, worlds switched
//! (every mesh and structure made anew), and tracing turned on and off.
//! Besides the heap, the COM references held ([`lumel::sys::com::live`]) and
//! what the renderer holds on the card ([`D3d12Renderer::usage`]) must stay put.
//! On the card if Direct3D 12 opens there, else on WARP; skipped with a note.

use super::cycles::{game, Running};
use super::Check;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::math::Vec3;
use lumel::render::{Pane, RenderSettings};
use lumel::scene::Scene;
use lumel::sys::com::live;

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
    vec![lives, ("gpu12 COM references and card objects while drawing", if flat { Ok(line) } else { Err(line) })]
}
