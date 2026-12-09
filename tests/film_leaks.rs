//! The film's card objects (bloom's levels, grade tables) are made and
//! dropped over and over without piling up. Alone in its own test binary:
//! the count is the whole process's.

#![cfg(windows)]

use lumel::camera::Camera;
use lumel::demo::World;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::{Film, Grade, Lens, RenderSettings, View};
use lumel::sys::com;

#[test]
fn changing_the_film_and_the_size_leaks_nothing() {
    let settings = RenderSettings { shadows: true, antialias: true, threads: 4, view: View::Lit, boxes: false };
    let mut gpu = GpuRenderer::headless(320, 180, settings, GpuOptions::default()).expect("a device opens");
    let scene = World::Demo.build(None);
    // Each round another size every other time, bloom on or off, a grade
    // never seen before (a new table) and the lens on or off.
    let mut round = |i: usize| {
        let (w, h) = if i % 2 == 0 { (320, 180) } else { (167, 93) };
        gpu.resize(w, h).expect("the size changes");
        let film = Film {
            bloom: if i % 3 == 0 { 0.0 } else { 0.2 },
            bloom_radius: 0.5 + (i % 5) as f32 * 0.1,
            grade: Grade { saturation: 1.0 + i as f32 * 0.01, ..Grade::default() },
            lens: if i % 4 == 0 {
                Lens { vignette: 0.3, grain: 0.1, distortion: [-0.1, 0.0], ..Lens::default() }
            } else {
                Lens::default()
            },
            ..Film::default()
        };
        let camera = Camera { film, ..World::Demo.default_camera() };
        gpu.render(&scene, &camera, 1.0).expect("the frame draws");
        gpu.finish().expect("the card finishes");
    };
    for i in 0..24 {
        round(i);
    }
    let warm = com::live();
    for i in 24..324 {
        round(i);
    }
    let after = com::live();
    assert!(after <= warm, "{warm} card objects alive after warming up, {after} after 300 more rounds");
}
