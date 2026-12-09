//! Channels and events never pile up: a scene whose rules start, finish and
//! cancel blends, play and stop tracks and send events every step keeps its
//! live heap flat, measured in bytes by a counting allocator (this thread's
//! world only), across 10,000+ channels and events. A planted leak (a copy
//! spawned and kept every step) shows the check sees growth. (Its own test binary: the counting allocator counts only this file.)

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

    // Bytes live, per thread. `try_with`: never during thread teardown.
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

    pub fn live() -> isize {
        LIVE.with(|l| l.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

/// 20 boxes that each step blend two properties (one replacing a running
/// blend), a track played and stopped, a scene blend and three events;
/// `extra` goes into the scene's lines.
fn scene(extra: &str) -> String {
    let mut text = String::from(
        "lumel scene 1\nstart 0 1 50 0 0\non step emit tick\non scene_finished emit dark\n\
         track bob\n  moves box 0\n  key 0 at 0 0 0\n  key 0.1 at 0 1 0\n  key 0 visible on\n  key 0.05 visible off\n",
    );
    text += extra;
    for i in 0..20 {
        text += &format!(
            "object box {i}\n  shape box\n  at {i} 0 0\n  on event tick set object self at {i} 1 0 0.05\n  \
             on event tick set object self at {i} 2 0 0.1 in-out\n  on event tick set object self color 1 0 0 0.02\n  \
             on finished at emit landed\n"
        );
    }
    text += "on event tick play-track bob\non event landed set scene fog-density 0.01 0.02\n\
             on event dark stop-track bob\n";
    text
}

/// Live bytes after 25 and after 50 rounds of 20 steps (3 rounds of warm-up first).
fn live_bytes(text: &str) -> (isize, isize, usize) {
    let (scene_file, problems) = lumel::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    let mut settings = RenderSettings::default();
    let (mut at25, mut events, mut most) = (0, 0, 0);
    for round in 0..53 {
        for _ in 0..20 {
            advance(&mut player, &mut game, &Input::default(), &mut settings);
            events += game.events().len();
            most = most.max(game.channels().len());
        }
        if round == 3 + 25 {
            at25 = counting::live();
        }
    }
    assert!(events > 10_000, "the run sent {events} events");
    assert!(most <= 20 * 2 + 3, "one channel per key: {most}");
    (at25, counting::live(), events)
}

#[test]
fn channels_and_events_keep_the_heap_flat() {
    let (at25, at50, events) = live_bytes(&scene(""));
    println!("{events} events; live bytes after 25 rounds {at25}, after 50 {at50}");
    assert!(at50 - at25 <= 4096, "the heap grew {} bytes in 25 rounds", at50 - at25);
}

#[test]
fn a_planted_leak_is_seen() {
    // Something kept every step (a spawned copy) grows past the slack the flat check allows.
    let mut text = String::from("lumel scene 1\nstart 0 1 50 0 0\non step emit tick\n");
    // The spawner's copies are plain boxes: a copy of the spawner would spawn too and double every step.
    text += "object a\n  shape box\n  on event tick spawn b\nobject b\n  shape box\n  at 0 -50 0\n";
    let (scene_file, _) = lumel::scene_file::parse(&text);
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 50.0)), 0.0, false);
    let mut settings = RenderSettings::default();
    for _ in 0..20 {
        advance(&mut player, &mut game, &Input::default(), &mut settings);
    }
    let before = counting::live();
    for _ in 0..200 {
        advance(&mut player, &mut game, &Input::default(), &mut settings);
    }
    assert!(counting::live() - before > 4096, "spawning a copy every step grows the heap, and the check sees it");
}
