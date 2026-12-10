//! A camera's film on the graphics card against the CPU reference: exposure,
//! each tone curve, white balance and auto exposure (snapping on the first
//! frame, then adapting frame by frame), bloom, the grade, dithering and the
//! lens give the same picture within the few levels tests/gpu.rs allows, on
//! the card and on WARP. `film_step_costs` (ignored: a measurement) times
//! each step's tone pass on both at 1080p.

#![cfg(windows)]

use lumel::camera::{Camera, Viewport};
use lumel::compare::compare;
use lumel::demo::World;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{Auto, Curve, Film, Grade, Lens, Pane, RenderSettings, Renderer, View};
use lumel::scene::Scene;
use std::sync::{Mutex, MutexGuard};

const W: usize = 320;
const H: usize = 180;

fn settings() -> RenderSettings {
    RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false }
}

/// Held by every test that draws on WARP: two WARP Direct3D 12 renderers drawing at once crash it.
fn warp_alone() -> MutexGuard<'static, ()> {
    static WARP: Mutex<()> = Mutex::new(());
    WARP.lock().unwrap_or_else(|e| e.into_inner())
}

fn open(software: bool) -> D3d12Renderer {
    let gpu = D3d12Renderer::headless(W, H, settings(), software).expect("a device opens");
    if !software && std::env::var_os("LUMEL_EXPECT_GPU").is_some() {
        assert!(!gpu.software(), "LUMEL_EXPECT_GPU is set but the graphics card didn't open; got WARP");
    }
    gpu
}

fn camera(film: Film) -> Camera {
    Camera { film, ..World::Demo.default_camera() }
}

fn auto() -> Film {
    Film { auto: Auto { on: true, ..Auto::default() }, ..Film::default() }
}

/// A grade with every step in it.
fn graded() -> Grade {
    Grade {
        slope: [1.05, 1.0, 0.95],
        offset: [0.0, 0.0, 0.004],
        power: [1.0, 1.0, 1.1],
        contrast: 1.25,
        lift: [0.0, 0.01, 0.02],
        gamma: [1.0, 1.05, 1.1],
        gain: [1.1, 1.0, 0.9],
        shadows: [0.9, 1.0, 1.15],
        highlights: [1.1, 1.0, 0.9],
        split_shadows: [0.4, 0.5, 0.6],
        split_highlights: [0.6, 0.5, 0.4],
        split_balance: 10.0,
        saturation: 1.3,
        ..Grade::default()
    }
}

/// A lens with every part on.
fn everything() -> Lens {
    Lens {
        vignette: 0.4,
        vignette_center: [0.45, 0.5],
        vignette_roundness: 0.5,
        natural_vignette: true,
        chromatic_aberration: 0.8,
        grain: 0.2,
        distortion: [-0.15, 0.03],
        distortion_tangential: [0.01, -0.005],
        distortion_scale: 1.05,
        panini: 0.6,
        panini_squeeze: 0.2,
        ..Lens::default()
    }
}

/// The films to compare, each with a name.
fn films() -> Vec<(&'static str, Film)> {
    vec![
        ("one stop up", Film { exposure: 1.0, ..Film::default() }),
        ("two stops down", Film { exposure: -2.0, ..Film::default() }),
        ("aces", Film { curve: Curve::Aces, ..Film::default() }),
        ("agx", Film { curve: Curve::Agx, ..Film::default() }),
        ("none", Film { curve: Curve::None, ..Film::default() }),
        ("tungsten", Film { white_balance: 3200.0, tint: 20.0, ..Film::default() }),
        ("auto", auto()),
        ("auto, half a stop over", Film { exposure: 0.5, ..auto() }),
        // Stored 6 stops down, binned 6 back up (meter.rs's window_stops 0).
        ("auto, a wide range", Film { auto: Auto { min: -16.0, max: 4.0, ..auto().auto }, ..auto() }),
        ("graded", Film { grade: graded(), ..Film::default() }),
        // With bloom: the glow is read where the lens moves the light.
        ("lens: everything", Film { lens: everything(), bloom: 0.2, ..Film::default() }),
        ("lens: vignettes", Film { lens: Lens { vignette: 0.5, natural_vignette: true, ..Lens::default() }, ..auto() }),
        ("lens: grain", Film { lens: Lens { grain: 0.4, grain_size: 2.0, ..Lens::default() }, ..Film::default() }),
        ("lens: barrel", Film { lens: Lens { distortion: [-0.3, 0.05], ..Lens::default() }, ..Film::default() }),
        ("graded, bright and auto", Film { exposure: 3.0, grade: graded(), ..auto() }),
        // Window -2: the bins move too.
        ("auto, a bright target", Film { auto: Auto { min: -16.0, max: -10.0, target: 1.0, ..auto().auto }, ..auto() }),
    ]
}

/// At most `most.0` pixels (of 57,600) off by more than 3 levels, and a mean difference of at
/// most `most.1`: each test's is the worst it measured, on the RTX 3060 Ti and on WARP
/// (2026-12-10), with about 10% over.
fn close(a: &[u32], b: &[u32], what: &str, most: (usize, f64)) {
    let d = compare(a, b, W, 3);
    println!("{what}: {} pixels differ, mean {:.3}", d.different, d.mean);
    let ok = d.different <= most.0 && d.mean <= most.1;
    assert!(ok, "{what}: {} pixels differ, mean {:.3} (at most {most:?})", d.different, d.mean);
}

fn check(software: bool) {
    let scene = World::Demo.build(None);
    let mut plain = Renderer::with_settings(W, H, settings());
    plain.render(&scene, &camera(Film::default()), 1.0);
    for (name, film) in films() {
        let mut cpu = Renderer::with_settings(W, H, settings());
        cpu.render(&scene, &camera(film), 1.0);
        let mut gpu = open(software);
        gpu.render(&scene, &camera(film), 1.0).expect("the frame draws");
        let most = if software { (52, 0.213) } else { (49, 0.181) };
        close(cpu.pixels(), &gpu.pixels().unwrap(), &format!("{} {name}", gpu.adapter()), most);
        let changed = compare(plain.pixels(), cpu.pixels(), W, 3).different;
        assert!(changed > W * H / 10, "{name} changes the picture ({changed} pixels)");
    }
}

#[test]
fn every_film_matches_the_cpu_on_the_graphics_card() {
    check(false);
}

#[test]
fn every_film_matches_the_cpu_on_warp() {
    let _warp = warp_alone();
    check(true);
}

/// The demo with a lamp of 200 just off the red ball: a hot spot far above 1 to glow.
fn hot() -> Scene {
    let text = "lumel scene 1\nstart 0 3.2 9.5 look 0 1 0\nambient-brightness 0.3\n\nobject lamp\n  at 0.6 1.6 1.2\n  \
                light point\n  light-color 1 0.4 0.2\n  brightness 200\n  range 3\n\nobject ball\n  shape ball\n  \
                at 0 1 0\n  size 2\n  color 0.9 0.2 0.1\n\nobject floor\n  shape box\n  at 0 -0.1 0\n  size 20 0.2 20\n";
    let (file, problems) = lumel::scene_file::parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    file.build(std::path::Path::new(".")).expect("the scene builds")
}

#[test]
fn bloom_matches_the_cpu_and_off_is_off() {
    let _warp = warp_alone();
    let scene = hot();
    let film = |bloom: f32, bloom_radius: f32| Film { bloom, bloom_radius, ..Film::default() };
    let mut cpu_off = Renderer::with_settings(W, H, settings());
    cpu_off.render(&scene, &camera(film(0.0, 0.75)), 1.0);
    for software in [false, true] {
        let mut gpu = open(software);
        for (bloom, radius) in [(0.0, 0.75), (0.04, 0.75), (0.3, 0.0), (0.3, 1.0), (1.0, 0.75)] {
            let what = format!("{} bloom {bloom} radius {radius}", gpu.adapter());
            let mut cpu = Renderer::with_settings(W, H, settings());
            cpu.render(&scene, &camera(film(bloom, radius)), 1.0);
            gpu.render(&scene, &camera(film(bloom, radius)), 1.0).expect("the frame draws");
            close(cpu.pixels(), &gpu.pixels().unwrap(), &what, if software { (4, 0.154) } else { (4, 0.193) });
            let glowing = compare(cpu_off.pixels(), cpu.pixels(), W, 3).different;
            if bloom == 0.0 {
                assert!(cpu.pixels() == cpu_off.pixels(), "{what}: off is off");
            } else if bloom >= 0.3 {
                // Measured: 4.5% of the pixels move by more than 3 levels at radius 0, more when wider.
                assert!(glowing > W * H / 50, "{what}: the hot spot glows ({glowing} pixels)");
            }
        }
    }
}

/// The demo with its sun and sky light turned down 16 times: walking into the dark.
fn dark() -> Scene {
    let mut scene = World::Demo.build(None);
    scene.env.sun_color = scene.env.sun_color * (1.0 / 16.0);
    scene.env.ambient = scene.env.ambient * (1.0 / 16.0);
    scene
}

#[test]
fn auto_exposure_adapts_the_same_way_on_both() {
    let (lit, dark) = (World::Demo.build(None), dark());
    let mut cpu = Renderer::with_settings(W, H, settings());
    let mut gpu = open(false);
    let cam = camera(auto());
    // Frame 0 snaps in the light; then it goes dark and brightens step by step.
    let mut pictures = Vec::new();
    for (frame, time) in [0.0f32, 1.0 / 60.0, 0.25, 0.5, 1.0, 3.0].into_iter().enumerate() {
        let scene = if frame == 0 { &lit } else { &dark };
        cpu.render(scene, &cam, time);
        gpu.render(scene, &cam, time).expect("the frame draws");
        close(cpu.pixels(), &gpu.pixels().unwrap(), &format!("frame {frame} at {time} s"), (150, 0.218));
        pictures.push(cpu.pixels().to_vec());
    }
    let brightness = |p: &[u32]| p.iter().map(|&c| ((c >> 8) & 0xff) as u64).sum::<u64>();
    let b: Vec<u64> = pictures.iter().map(|p| brightness(p)).collect();
    assert!(b[1] < b[0] * 3 / 4, "going dark darkens the picture at first: {b:?}");
    assert!(b.windows(2).skip(1).all(|w| w[1] > w[0]), "then it brightens every frame: {b:?}");
    // A fresh renderer snaps: the same as the last frame only once adapted.
    let mut fresh = Renderer::with_settings(W, H, settings());
    fresh.render(&dark, &cam, 3.0);
    close(fresh.pixels(), &pictures[5], "three seconds in, it has caught up with a fresh shot", (3, 0.01));
}

/// Small panes in a grid of `columns` by `rows`, each with auto exposure on and
/// turned a little further, after the whole demo through the plain camera.
fn grid(columns: usize, rows: usize) -> Vec<Pane> {
    let mut panes = vec![Pane::full(camera(Film::default()))];
    for k in 0..columns * rows {
        let (c, r) = ((k % columns) as f32, (k / columns) as f32);
        let mut cam = camera(auto());
        cam.yaw += k as f32 * 0.35;
        let (w, h) = (1.0 / columns as f32, 1.0 / rows as f32);
        panes.push(Pane { camera: cam, viewport: Viewport { x: c * w, y: r * h, width: w, height: h }, hide: 0 });
    }
    panes
}

#[test]
fn dither_matches_the_cpu_on_both_cards() {
    // The same noise in the same pixels: CPU and card within the usual
    // tolerance, most pixels moved off the plain picture by a level or two.
    let _warp = warp_alone();
    let scene = World::Demo.build(None);
    let film = |dither: f32| Film { dither, ..Film::default() };
    let mut plain = Renderer::with_settings(W, H, settings());
    plain.render(&scene, &camera(film(0.0)), 1.0);
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render(&scene, &camera(film(2.0)), 1.0);
    let moved = compare(plain.pixels(), cpu.pixels(), W, 0).different;
    assert!(moved > W * H / 3 && compare(plain.pixels(), cpu.pixels(), W, 2).different < W * H / 50, "{moved}");
    for software in [false, true] {
        let mut gpu = open(software);
        gpu.render(&scene, &camera(film(2.0)), 1.0).expect("the frame draws");
        let card = gpu.pixels().unwrap();
        let most = if software { (18, 0.011) } else { (20, 0.048) };
        close(cpu.pixels(), &card, &format!("{} dither 2", gpu.adapter()), most);
        // The noise itself lines up: far fewer pixels differ than between dithered and plain.
        let off = compare(cpu.pixels(), &card, W, 0).different;
        assert!(off < moved / 4, "{}: {off} of {moved}", gpu.adapter());
    }
}

#[test]
fn each_pane_glows_from_its_own_corner() {
    // Bloom at full strength in a 3x2 grid over a full view: a glow read
    // from the wrong place in the window's light would move by a pane.
    let scene = hot();
    let mut panes = grid(3, 2);
    for (k, pane) in panes.iter_mut().enumerate() {
        pane.camera.film = Film { bloom: 1.0, bloom_radius: 0.3 + 0.1 * k as f32, ..pane.camera.film };
        pane.camera.yaw = 0.0;
    }
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render_panes(&scene, &panes, 1.0);
    let mut gpu = open(false);
    gpu.render_panes(&scene, &panes, 1.0).expect("the frame draws");
    close(cpu.pixels(), &gpu.pixels().unwrap(), "6 panes at bloom 1", (3, 0.061));
}

#[test]
fn panes_keep_their_own_auto_exposure_on_both() {
    let (lit, dark) = (World::Demo.build(None), dark());
    let mut cpu = Renderer::with_settings(W, H, settings());
    let mut gpu = open(false);
    let (two, many) = (grid(2, 1), grid(6, 3));
    // Frames between world steps; the list shrinks to the plain view, then
    // grows back (the panes that come back snap); then more panes than
    // have auto exposure of their own.
    let frames: [(&Scene, &[Pane], f32); 7] = [
        (&lit, &two, 0.0),
        (&dark, &two, 0.31),
        (&dark, &two[..1], 0.52),
        (&lit, &two, 0.77),
        (&lit, &many, 1.0),
        (&dark, &many, 1.43),
        (&dark, &many, 2.11),
    ];
    for (frame, (scene, panes, time)) in frames.into_iter().enumerate() {
        cpu.render_panes(scene, panes, time);
        gpu.render_panes(scene, panes, time).expect("the frame draws");
        let what = format!("frame {frame}: {} panes at {time} s", panes.len());
        // At worst 279 pixels (19 panes, many pane edges), mean 0.180: held to the 288 (0.5%) it
        // had before, 3% over, not 10%, so no limit is looser than it was.
        close(cpu.pixels(), &gpu.pixels().unwrap(), &what, (288, 0.198));
    }
}

/// The light both renderers store before the tone map, channel by channel:
/// how many halves are the same, one step above or below on the card, or further.
fn half_steps(cpu: &[u64], card: &[u64]) -> [usize; 4] {
    let mut counts = [0; 4];
    for (a, b) in cpu.iter().zip(card) {
        for shift in [0, 16, 32] {
            let (x, y) = (((a >> shift) & 0xffff) as i32, ((b >> shift) & 0xffff) as i32);
            counts[match y - x {
                0 => 0,
                1 => 1,
                -1 => 2,
                _ => 3,
            }] += 1;
        }
    }
    counts
}

#[test]
fn the_light_is_rounded_toward_zero_on_both() {
    let _warp = warp_alone();
    let scene = World::Demo.build(None);
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render(&scene, &camera(Film::default()), 1.0);
    for software in [false, true] {
        let mut gpu = open(software);
        gpu.render(&scene, &camera(Film::default()), 1.0).expect("the frame draws");
        let [same, up, down, far] = half_steps(cpu.light(), &gpu.light().unwrap());
        let total = (W * H * 3) as f64;
        eprintln!("{}: same {same}, card one up {up}, one down {down}, further {far}", gpu.adapter());
        // Shading differs in the last bits of a float32 now and then, both ways.
        // Measured: 98% the same, under 1% a step either way. Rounding to
        // nearest on one side only would put about half of them a step up there.
        assert!(same as f64 >= 0.95 * total, "{}: only {same} of {total} halves match", gpu.adapter());
        assert!((up.max(down) as f64) < 0.05 * total, "{}: {up} up, {down} down on the card", gpu.adapter());
    }
}

/// The demo with its sun and sky 2^16 times brighter: the sun at about
/// 200,000, far past the largest half (65504), as real sunlight in real units would be.
fn blazing() -> Scene {
    let mut scene = World::Demo.build(None);
    let k = 65536.0;
    let env = &mut scene.env;
    (env.sun_color, env.zenith, env.horizon, env.ground_bounce) =
        (env.sun_color * k, env.zenith * k, env.horizon * k, env.ground_bounce * k);
    scene
}

#[test]
fn light_past_the_halves_fits_once_the_film_brings_it_down() {
    // Pre-exposure: 16 stops down are stored with the light, so nothing
    // overflows and the picture is the plain demo's, to the bit, on both.
    let _warp = warp_alone();
    let (plain, bright) = (World::Demo.build(None), blazing());
    let down = camera(Film { exposure: -16.0, ..Film::default() });
    let mut want = Renderer::with_settings(W, H, settings());
    want.render(&plain, &camera(Film::default()), 1.0);
    let mut cpu = Renderer::with_settings(W, H, settings());
    cpu.render(&bright, &down, 1.0);
    assert!(cpu.pixels() == want.pixels(), "the CPU's picture is the plain one");
    // Auto exposure ranging 10 to 22 stops down stores the middle of its
    // range, meters the stored light and lands 16 stops below the plain one.
    let auto_down = camera(Film { auto: Auto { on: true, min: -22.0, max: -10.0, ..Auto::default() }, ..auto() });
    let mut auto_cpu = Renderer::with_settings(W, H, settings());
    auto_cpu.render(&bright, &auto_down, 1.0);
    let mut auto_plain = Renderer::with_settings(W, H, settings());
    auto_plain.render(&plain, &camera(auto()), 1.0);
    let d = compare(auto_cpu.pixels(), auto_plain.pixels(), W, 0);
    assert!(d.different * 1000 <= W * H, "auto exposure meters the same light: {} pixels differ", d.different);
    let mut gpu = open(false);
    gpu.render(&bright, &auto_down, 1.0).expect("the frame draws");
    close(&gpu.pixels().unwrap(), auto_cpu.pixels(), "auto exposure on the card", (37, 0.104));
    for software in [false, true] {
        let mut gpu = open(software);
        gpu.render(&plain, &camera(Film::default()), 1.0).expect("the frame draws");
        let card_plain = gpu.pixels().unwrap();
        gpu.render(&bright, &down, 1.0).expect("the frame draws");
        let card = gpu.pixels().unwrap();
        assert!(card == card_plain, "{}: the card's picture is its plain one", gpu.adapter());
        let most = if software { (29, 0.062) } else { (23, 0.043) };
        close(&card, want.pixels(), &format!("{} pre-exposed", gpu.adapter()), most);
    }
}

/// The tone pass's time (post: tone map and FXAA) at 1080p for each new
/// film step alone, on the card and the CPU, the films taking turns: median
/// and spread of 9 rounds. `cargo test --release --test gpu_film
/// film_step_costs -- --ignored --nocapture`.
#[test]
#[ignore]
fn film_step_costs() {
    let (w, h) = (1920, 1080);
    let off = Film::default();
    let films = [
        ("nothing new", off),
        ("bloom 0.04", Film { bloom: 0.04, ..off }),
        ("grade", Film { grade: graded(), ..off }),
        ("dither 1.5", Film { dither: 1.5, ..off }),
        ("vignette and grain", Film { lens: Lens { vignette: 0.3, grain: 0.1, ..Lens::default() }, ..off }),
        ("whole lens", Film { lens: everything(), ..off }),
    ];
    let scene = World::Demo.build(None);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let settings = RenderSettings { threads, ..settings() };
    let mut gpu = D3d12Renderer::headless(w, h, settings, false).expect("a device opens");
    let mut cpu = Renderer::with_settings(w, h, settings);
    let (mut card, mut processor) = (vec![Vec::new(); films.len()], vec![Vec::new(); films.len()]);
    for _ in 0..9 {
        for (k, (_, film)) in films.iter().enumerate() {
            for i in 0..40 {
                gpu.render(&scene, &camera(*film), 1.0 + i as f32 / 60.0).expect("the frame draws");
            }
            gpu.finish().expect("the card finishes");
            gpu.take_average_times();
            for i in 0..40 {
                gpu.render(&scene, &camera(*film), 1.0 + i as f32 / 60.0).expect("the frame draws");
            }
            gpu.finish().expect("the card finishes");
            card[k].push(gpu.take_average_times().expect("times").post);
            let mut post = Vec::new();
            for i in 0..3 {
                post.push(cpu.render(&scene, &camera(*film), 1.0 + i as f32 / 60.0).ms.post);
            }
            processor[k].push(post.iter().sum::<f32>() / 3.0);
        }
    }
    let stats = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        (v[v.len() / 2], v[0], v[v.len() - 1])
    };
    for (k, (name, _)) in films.iter().enumerate() {
        let (cm, c0, c1) = stats(&mut card[k]);
        let (pm, p0, p1) = stats(&mut processor[k]);
        println!("{name}: card {cm:.3} ms [{c0:.3}-{c1:.3}], cpu {pm:.2} ms [{p0:.2}-{p1:.2}]");
    }
}
