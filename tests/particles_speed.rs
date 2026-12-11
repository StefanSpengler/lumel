//! (ignored) What particles cost on the processor: one fixed step of
//! 100,000 live particles, preparing their sprites for a view (place,
//! curves, light, fog, projection, far-to-near sort), and a whole CPU frame
//! with them against the same frame without. Median of 7.
//! `cargo test --release --test particles_speed -- --ignored --nocapture`

use lumel::camera::Camera;
use lumel::math::{Mat4, Vec3};
use lumel::particles::{Emitter, Swarm};
use lumel::render::particles::Prepared;
use lumel::render::Renderer;
use lumel::scene::Scene;
use std::time::Instant;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn QueryProcessCycleTime(p: isize, cycles: *mut u64) -> i32;
}

/// Processor cycles of the whole process so far (every thread), in millions.
#[cfg(windows)]
fn mega_cycles() -> f64 {
    let mut cycles = 0;
    unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    cycles as f64 / 1e6
}

#[cfg(not(windows))]
fn mega_cycles() -> f64 {
    f64::NAN
}

/// Median, lowest and highest wall time of 7 runs, and the median processor time (all threads).
fn median_ms(mut run: impl FnMut()) -> (f64, f64, f64, f64) {
    let mut runs: Vec<(f64, f64)> = (0..7)
        .map(|_| {
            let (start, cpu) = (Instant::now(), mega_cycles());
            run();
            (start.elapsed().as_secs_f64() * 1000.0, mega_cycles() - cpu)
        })
        .collect();
    let mut cpu: Vec<f64> = runs.iter().map(|r| r.1).collect();
    cpu.sort_by(f64::total_cmp);
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    (runs[3].0, runs[0].0, runs[6].0, cpu[3])
}

fn report(what: &str, (median, low, high, cpu): (f64, f64, f64, f64)) {
    println!("{what}: {median:.2} ms (range {low:.2} to {high:.2}), {cpu:.1} M cycles on all threads");
}

/// A scene with one smoke-like swarm (covers, sorted far to near) of `count` live particles.
fn smoky(count: u32) -> Scene {
    let emitter = Emitter {
        on: true,
        rate: count as f32 / 2.5,
        life: [3.0, 4.0],
        speed: [0.5, 2.0],
        spread: 60.0,
        size: [0.05, 0.08, 0.1, 0.12],
        opacity: [0.0, 0.5, 0.4, 0.0],
        blend: 0.3,
        lit: 1.0,
        area: Vec3::new(6.0, 1.0, 6.0),
        max: count,
        ..Emitter::default()
    };
    let mut swarm = Swarm::new("smoke", emitter);
    let frame = Mat4::translation(Vec3::new(0.0, 0.5, -4.0));
    let step = 1.0 / 60.0;
    for i in 0..60 * 4 {
        swarm.step(frame, i as f32 * step, step);
    }
    let mut scene = lumel::demo::World::Demo.build(None);
    scene.particles = vec![swarm];
    scene
}

#[test]
#[ignore]
fn particle_costs() {
    let mut scene = smoky(100_000);
    println!("{} live particles", scene.particles[0].particles.len());
    let frame = Mat4::translation(Vec3::new(0.0, 0.5, -4.0));
    let mut t = 4.0;
    report(
        "one step",
        median_ms(|| {
            t += 1.0 / 60.0;
            scene.particles[0].step(frame, t, 1.0 / 60.0);
        }),
    );
    let camera = Camera::new(Vec3::new(0.0, 1.6, 6.0));
    let mut prepared = Prepared::default();
    let time = t + 0.005;
    report(
        "prepare sprites (1280x720)",
        median_ms(|| prepared.prepare(&scene, &camera, (1280, 720), time, 0, &Default::default())),
    );
    println!("{} sprites", prepared.sprites.len());
    let mut renderer = Renderer::new(1280, 720);
    report("CPU frame with them", median_ms(|| _ = renderer.render(&scene, &camera, time)));
    let mut bare = scene.clone();
    bare.particles.clear();
    report("CPU frame without", median_ms(|| _ = renderer.render(&bare, &camera, time)));
}
