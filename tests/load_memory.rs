//! Memory that loading and drawing hold stays flat: live heap bytes (a
//! counting allocator over every thread) after warm-up rounds, then again
//! after many more, for loading a textured scene and dropping it, decoding
//! PNGs, preparing a big particle swarm frame after frame, and laying out
//! and drawing ever-new strings and text sizes. A cache that never evicts,
//! a scratch buffer that only grows or a list never pruned makes the live
//! bytes climb with the rounds and fails here.

use lumel::camera::Camera;
use lumel::math::{Mat4, Vec3};
use lumel::particles::{Emitter, Swarm};
use lumel::render::particles::Prepared;
use lumel::text::{self, Align, Glyphs, TextDraw};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

/// Live heap bytes, all threads.
static LIVE: AtomicIsize = AtomicIsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        System.alloc_zeroed(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        LIVE.fetch_add(new as isize - layout.size() as isize, Ordering::Relaxed);
        System.realloc(ptr, layout, new)
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// One test at a time: the count is the whole process's.
static ONE: Mutex<()> = Mutex::new(());

fn live() -> isize {
    LIVE.load(Ordering::Relaxed)
}

/// Runs `round` `warm` times to warm up (caches full), then `rounds` more;
/// the live bytes after the last must be within `slack` of those after the
/// middle one. Prints both.
fn flat(what: &str, (warm, rounds): (usize, usize), slack: isize, mut round: impl FnMut(usize)) {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    for i in 0..warm {
        round(i);
    }
    let start = live();
    let mut middle = 0;
    for i in 0..rounds {
        round(warm + i);
        if i == rounds / 2 {
            middle = live();
        }
    }
    let end = live();
    println!(
        "{what}: live heap {} KB after warm-up, {} KB half way, {} KB at the end",
        start / 1024,
        middle / 1024,
        end / 1024
    );
    assert!(end <= middle + slack, "{what}: live bytes climbed from {middle} to {end} over {rounds} rounds");
}

#[test]
fn loading_the_showcase_again_and_again_holds_nothing_more() {
    flat("showcase load + drop", (3, 8), 64 << 10, |_| {
        let (scene_file, _, textures) = lumel::scene_file::read_with_images("scenes/showcase.scene").unwrap();
        let dir = std::path::Path::new("scenes");
        drop(scene_file.build_objects_with(dir, &textures).unwrap());
    });
}

#[test]
fn decoding_pngs_holds_nothing_after() {
    let bytes = std::fs::read("scenes/showcase/granite-arm.png").unwrap();
    flat("png decode", (3, 20), 16 << 10, |_| drop(lumel::png::decode_rgba(&bytes).unwrap()));
}

#[test]
fn a_big_swarm_prepared_every_frame_holds_steady() {
    let emitter =
        Emitter { on: true, rate: 20_000.0, life: [1.0, 2.0], speed: [0.5, 1.0], max: 30_000, ..Emitter::default() };
    let mut swarm = Swarm::new("smoke", emitter);
    let frame = Mat4::translation(Vec3::new(0.0, 0.0, -6.0));
    let mut scene = lumel::scene::Scene::default();
    let camera = Camera::new(Vec3::ZERO);
    let mut prepared = Prepared::default();
    // 20,000 a second living up to 2 s reach the cap of 30,000 within 2 s (120 steps).
    flat("particles step + prepare", (180, 200), 16 << 10, |i| {
        let t = i as f32 / 60.0;
        swarm.step(frame, t, 1.0 / 60.0);
        scene.particles = vec![swarm.clone()];
        prepared.prepare(&scene, &camera, (640, 360), t, 0, &Default::default());
    });
}

#[test]
fn ever_new_strings_and_sizes_hold_bounded_memory() {
    let font = lumel::font::Font::load("scenes/fonts/strokes.ttf").unwrap();
    let ui_font = lumel::ui::text_adapter::Font::load("strokes", "scenes/fonts/strokes.ttf".into());
    let blocks = lumel::ui::text_adapter::Blocks::default();
    let mut glyphs = Glyphs::default();
    // Every frame a new score, a timer and a text whose size changes: the
    // layout cache, the atlases and their count must all stay bounded.
    flat("ever-new strings and sizes", (200, 2000), 256 << 10, |i| {
        let score = lumel::ui::text_adapter::block(&blocks, Some(&ui_font), 18.0, &format!("Score {i}"));
        // A size never drawn before, between 20 and 24 px.
        let px = 20.0 + (i as f32 * 0.618_034).fract() * 4.0 + i as f32 * 1e-4;
        let moving = text::layout(&font, px, &format!("t = {}", i * 7), None, Align::Left);
        text::quads(&mut glyphs, &[TextDraw::new(&score, 0, 0, 0xffffff), TextDraw::new(&moving, 0, 30, 0xffffff)]);
    });
    println!("2200 text sizes drawn: {} atlases kept, {} KB of coverage", glyphs.atlases.len(), glyphs.bytes() / 1024);
    assert!(glyphs.atlases.len() <= text::MOST_ATLASES + 1);
}

#[test]
fn a_window_resized_every_frame_keeps_only_the_sizes_it_still_draws() {
    use lumel::ui::{self, Ui, UiState, Values};
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let mut state = UiState::start(&ui);
    for s in 0..ui.screens.len() {
        state.show(&ui, s);
    }
    let values = Values { score: 3, steps: 600, fps: 60, ..Values::default() };
    let mut glyphs = Glyphs::default();
    // Each frame at a new window size, so every text at a new pixel size (one
    // that doesn't trend bigger: bigger text may rightly take a taller atlas).
    let frame = |ui: &Ui, i: usize, glyphs: &mut Glyphs| {
        let size = (640 + i * 37 % 97, 360 + i * 53 % 89);
        let frame = ui::frame(ui, &state, &ui::layout(ui, &state, size, &values));
        let mut pixels = vec![0u32; size.0 * size.1];
        ui::draw_frame(&frame, &mut pixels, size.0, size.1, glyphs);
    };
    // Kept atlases and layouts reach their steady count by frame 16; a hash
    // table grows once more by frame 30. Then nothing may grow.
    flat("ui at a new window size each frame", (30, 200), 256, |i| frame(&ui, i, &mut glyphs));
    let after_resizing = glyphs.atlases.len();
    // The window stops changing: soon only its own sizes are kept, as many
    // as one frame of a fresh UI at that size makes.
    for _ in 0..=text::KEEP_FRAMES {
        frame(&ui, 60, &mut glyphs);
    }
    let (still, layouts) = (glyphs.atlases.len(), ui.blocks.held());
    let (fresh, mut alone) =
        (Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap(), Glyphs::default());
    frame(&fresh, 60, &mut alone);
    println!(
        "atlases: {after_resizing} while resizing, {still} once still; layouts {layouts} once still (one frame: {})",
        fresh.blocks.held()
    );
    assert_eq!(still, alone.atlases.len(), "atlases at sizes no longer drawn are let go");
    assert_eq!(layouts, fresh.blocks.held(), "layouts at sizes no longer laid out are let go");
}
