//! Script lists and maps that hold each other are freed: a scene whose
//! script builds 10,000 cycles (a list in itself, a list and a map in each
//! other) keeps its live heap flat, measured in bytes by a counting
//! allocator, one thread's worth. A planted leak (the same cycles kept in a
//! list the script holds) shows the check sees growth of that size.
//! (Its own test binary: the counting allocator counts only this file's tests.)

use lumel::camera::Camera;
use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::math::Vec3;
use lumel::render::RenderSettings;

mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static LIVE: Cell<isize> = const { Cell::new(0) };
    }

    pub struct Counting;

    // Bytes live, per thread (a test's own world runs on its thread). `try_with`: never during thread teardown.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = LIVE.try_with(|l| l.set(l.get() + layout.size() as isize));
            System.alloc(layout)
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let _ = LIVE.try_with(|l| l.set(l.get() - layout.size() as isize));
            System.dealloc(ptr, layout)
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
            let _ = LIVE.try_with(|l| l.set(l.get() + new as isize - layout.size() as isize));
            System.realloc(ptr, layout, new)
        }
    }

    /// Bytes live on this thread now.
    pub fn live() -> isize {
        LIVE.with(|l| l.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

/// Live bytes after 25 and after 50 rounds of 2 steps (3 rounds of warm-up
/// first), each step building 100 cycles: 10,600 in all.
/// And the most lists and maps alive after any round, unsettled.
fn live_bytes(name: &str, script: &str) -> (isize, isize, usize) {
    let dir = std::env::temp_dir().join(format!("lumel-script-cycles-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s.script"), script).unwrap();
    let text = "lumel scene 1\nstart 0 1.6 8 0 0\nscript s.script\n";
    let (scene_file, problems) = lumel::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.6, 8.0)), 0.0, false);
    let (input, mut settings) = (Input::default(), RenderSettings::default());
    let mut round = || {
        for _ in 0..2 {
            advance(&mut player, &mut game, &input, &mut settings);
        }
    };
    for _ in 0..3 {
        round();
    }
    let (mut at, mut most) = ([0; 2], 0);
    for r in 1..=50 {
        round();
        most = most.max(lumel::script::value::live_lists_and_maps());
        if r == 25 || r == 50 {
            // Settled first: what the next due collection would free anyway.
            lumel::script::value::collect_cycles();
            at[r / 25 - 1] = counting::live();
        }
    }
    assert!(game.script_lines().errors.is_empty(), "{:?}", game.script_lines().errors);
    drop(game);
    let _ = std::fs::remove_dir_all(dir);
    (at[0], at[1], most)
}

const CYCLES: &str = "function on_step()\n  for i = 1, 100 do\n    local a = []\n    push(a, a)\n\
                      local m = {}\n    m.list = a\n    push(a, m)\n  end\nend\n";

#[test]
fn ten_thousand_cycles_leave_the_live_heap_flat_and_a_planted_leak_shows() {
    let (mid, end, most) = live_bytes("freed", CYCLES);
    // Slack for a buffer that doubled once; the 5,000 cycles leaked below are far more.
    let slack = 64 << 10;
    assert!(end - mid < slack, "grew {} bytes from round 25 to 50", end - mid);
    // Unsettled, the script's own collections keep it to about two rounds of 4,096 new lists and maps.
    assert!(most < 9_000, "{most} lists and maps alive at once");
    eprintln!("cycles: live bytes {mid} at round 25, {end} at round 50; at most {most} lists and maps alive");
    let planted = format!("local keep = []\n{}", CYCLES.replace("push(a, m)", "push(a, m)\n    push(keep, a)"));
    let (mid, end, _) = live_bytes("planted", &planted);
    assert!(end - mid > slack, "the planted leak grew only {} bytes", end - mid);
    eprintln!("planted leak: {} bytes over 5,000 cycles", end - mid);
}
