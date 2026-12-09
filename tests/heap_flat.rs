//! The running world's memory stays flat once warm: a crowd of walkers
//! walking round squares (worked out ahead on every core), and objects
//! spawned and removed thousands of times, keep the heap where it was
//! after warming up. Counts live bytes over every thread.

use lumel::camera::Camera;
use lumel::control::{Input, Player};
use lumel::game::props::{ObjectValue, Value};
use lumel::game::{advance, Ease, Game};
use lumel::math::Vec3;
use lumel::render::RenderSettings;

/// Live heap bytes over every thread.
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicIsize, Ordering};

    static LIVE: AtomicIsize = AtomicIsize::new(0);

    pub struct Counting;

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
            System.alloc(layout)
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

    pub fn live() -> isize {
        LIVE.load(Ordering::Relaxed)
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

/// Most a warm world may grow by over the measured steps, bytes: far below
/// one leaked byte per object a step (400 objects, 600 or 3,000 steps).
const ROOM: isize = 16 * 1024;

fn world(lines: &str) -> Game {
    let (scene_file, problems) = lumel::scene_file::parse(&format!("lumel scene 1\nstart 0 1 80 0 0\n{lines}"));
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap()
}

/// `n` steps; walkers turn a quarter every 60 steps, so each walks round a square.
fn step(game: &mut Game, player: &mut Player, n: usize, steps: &mut usize) {
    for _ in 0..n {
        if *steps % 60 == 0 {
            let turn = (*steps / 60) as f32 * std::f32::consts::FRAC_PI_2;
            for (k, (id, _, _)) in game.walkers().into_iter().enumerate() {
                let a = k as f32 * 0.7 + turn;
                let walk = Value::numbers(&[a.cos() * 2.0, 0.0, a.sin() * 2.0]);
                game.set_property(id, ObjectValue::Walk, walk, 0.0, Ease::Linear).unwrap();
            }
        }
        advance(player, game, &Input::default(), &mut RenderSettings::default());
        *steps += 1;
    }
}

#[test]
fn a_walking_crowd_and_spawning_keep_the_heap_flat() {
    let mut lines = String::from("object floor\n  shape box\n  at 0 -0.5 0\n  size 200 1 200\n");
    for i in 0..400 {
        let (x, z) = ((i % 20) as f32 * 3.0 - 30.0, (i / 20) as f32 * 3.0 - 30.0);
        lines += &format!("object npc {i}\n  shape box\n  size 0.7 1.8 0.7\n  at {x} 0.901 {z}\n  walker\n");
    }
    lines += "object coin\n  shape box\n  size 0.3\n  template\n";
    let mut game = world(&lines);
    let mut player = Player::new(Camera::new(Vec3::new(0.0, 1.0, 80.0)), 0.0, false);
    let mut steps = 0;
    // Round its square twice: every place it goes has been visited.
    step(&mut game, &mut player, 480, &mut steps);
    let warm = counting::live();
    step(&mut game, &mut player, 600, &mut steps);
    let walked = counting::live() - warm;
    assert!(walked < ROOM, "600 steps of 400 walkers grew the heap by {walked} bytes");

    // A copy spawned and removed every step, 3,000 times, among the walkers.
    let coin = game.find("coin").unwrap();
    let mut copy = game.get(coin).unwrap().clone();
    copy.template = false;
    // Each copy named as spawners name them ("coin #1", "coin #2", ...).
    let mut made = 0;
    let mut churn = |game: &mut Game, player: &mut Player, n: usize, steps: &mut usize| {
        for _ in 0..n {
            made += 1;
            let mut copy = copy.clone();
            copy.name = format!("coin #{made}");
            let id = game.spawn(copy);
            step(game, player, 1, steps);
            game.remove(id);
        }
    };
    churn(&mut game, &mut player, 240, &mut steps);
    let warm = counting::live();
    churn(&mut game, &mut player, 3_000, &mut steps);
    let churned = counting::live() - warm;
    assert!(churned < ROOM, "3,000 spawns and removals grew the heap by {churned} bytes");
}
