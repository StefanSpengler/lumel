//! (ignored) How long saving a picture as PNG takes: the demo world drawn at
//! 1280x720 (what `shot` writes), encoded, median and spread of 15 runs.
//! The file's bytes are hashed, so a speedup that changes them shows.
//! `cargo test --release --test png_speed -- --ignored --nocapture`

use lumel::camera::Camera;
use lumel::math::Vec3;
use lumel::png;
use lumel::render::Renderer;
use std::time::Instant;

#[test]
#[ignore]
fn encode_time_for_a_rendered_frame() {
    let scene = lumel::demo::build_scene(None);
    let mut renderer = Renderer::new(1280, 720);
    let camera = Camera::new(Vec3::new(0.0, 3.2, 9.5)).looking_at(Vec3::new(0.0, 1.0, 0.0));
    renderer.render(&scene, &camera, 1.0);
    let rgb: Vec<u8> = renderer.pixels().iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
    let (mut times, mut cpu) = (Vec::new(), Vec::new());
    let mut bytes = Vec::new();
    for _ in 0..15 {
        let (t, c) = (Instant::now(), cpu_seconds());
        bytes = png::encode_rgb(1280, 720, &rgb);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        cpu.push((cpu_seconds() - c) * 1000.0); // millions of cycles
    }
    times.sort_by(f64::total_cmp);
    cpu.sort_by(f64::total_cmp);
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    println!(
        "1280x720 frame to PNG: {:.1} ms (from {:.1} to {:.1}), {:.1} M cycles (from {:.1}), {} KB, bytes hash {hash:016x}",
        times[7],
        times[0],
        times[14],
        cpu[7],
        cpu[0],
        bytes.len() / 1024
    );
}

/// This thread's processor cycles in millions, which other programs
/// running at the same time disturb far less than the clock on the wall.
fn cpu_seconds() -> f64 {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> isize;
            fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
        }
        let mut cycles = 0u64;
        // SAFETY: the pseudo handle of this thread and a valid place for the count.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles as f64 / 1e9
    }
    #[cfg(not(windows))]
    0.0
}
