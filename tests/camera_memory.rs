//! Cameras and noise keep no memory they don't need: blending and switching
//! cameras, riding and dropping paths, framing groups, and noise blocks
//! going on, off and decaying, many times over, and loading and dropping
//! scenes full of them. After a warm-up the live heap (bytes and blocks)
//! stays flat. A counting allocator measures this thread's heap.
//! `cargo test --release --test camera_memory -- --nocapture` prints the numbers.

use lumel::control::command::Command;
use lumel::control::{Input, Player};
use lumel::game::{advance, Game};
use lumel::render::RenderSettings;

mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        /// Live bytes and blocks this thread holds, and the most bytes it held.
        static LIVE: Cell<(isize, isize, isize)> = const { Cell::new((0, 0, 0)) };
    }

    pub struct Counting;

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = LIVE.try_with(|l| {
                let (bytes, blocks, peak) = l.get();
                let bytes = bytes + layout.size() as isize;
                l.set((bytes, blocks + 1, peak.max(bytes)));
            });
            System.alloc(layout)
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let _ = LIVE.try_with(|l| {
                let (bytes, blocks, peak) = l.get();
                l.set((bytes - layout.size() as isize, blocks - 1, peak));
            });
            System.dealloc(ptr, layout)
        }
    }

    /// (live bytes, live blocks, most bytes so far) on this thread.
    pub fn live() -> (isize, isize, isize) {
        LIVE.with(|l| l.get())
    }
}

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

const SCENE: &str = "lumel scene 1
start 0 1.6 12 0 0
blend 0.3
blend * b 0.4 out
path rail
  point -6 3 8
  point 0 4 6
  point 6 3 8 10
noise hit
  drives camera a rotate
  amount 0
  scale 2 2 4
  frequency 12
  decay 0.2
noise sway
  drives object cart turn
  scale 0 0 5
  frequency 1
noise zoom
  drives camera c fov
  scale 3
  frequency 2
camera a
  mode orbit
  target cart
  smooth 0.1 0.3 0.1
  smooth-turn 0.1
camera b
  mode fixed
  path rail
  path-follow speed
  path-speed 2
  look-at cart
  screen 0.2 0
camera c
  mode orbit
  group cart, post
  framing-adjust dolly-fov
object floor
  shape box
  at 0 -0.5 0
  size 40 1 40
object cart
  shape box
  at -6 0.5 0
  mover 6 0.5 0 2
object post
  shape box
  at 0 1.5 -6
  size 0.4 3 0.4
";

fn start() -> (Game, Player) {
    let (scene_file, problems) = lumel::scene_file::parse(SCENE);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

fn steps(game: &mut Game, player: &mut Player, n: usize) {
    let mut settings = RenderSettings::default();
    for _ in 0..n {
        advance(player, game, &Input::default(), &mut settings);
    }
}

fn run(game: &mut Game, line: &str) {
    game.run(&Command::parse_line(line).unwrap()).unwrap_or_else(|e| panic!("{line}: {e}"));
}

/// One round: every camera goes live with a blend, the hit lands and decays,
/// the rail is dropped and taken again, the group changes, sway eases off and on.
fn round(game: &mut Game, player: &mut Player) {
    game.use_camera("a").unwrap();
    run(game, "add noise hit amount 1");
    steps(game, player, 20);
    game.use_camera("b").unwrap();
    steps(game, player, 10);
    run(game, "set camera b path none");
    steps(game, player, 5);
    run(game, "set camera b path rail");
    run(game, "set camera b path-at 0");
    steps(game, player, 10);
    game.use_camera("c").unwrap();
    run(game, "set camera c group post");
    run(game, "set noise sway amount 0 0.3");
    steps(game, player, 10);
    run(game, "set camera c group cart, post");
    run(game, "set noise sway amount 1 0.3 out");
    run(game, "set noise zoom amount 0.5");
    steps(game, player, 10);
}

/// (bytes, blocks) the heap grew by from `before`.
fn grew(before: (isize, isize, isize)) -> (isize, isize) {
    let now = counting::live();
    (now.0 - before.0, now.1 - before.1)
}

#[test]
fn switching_blending_and_noise_keep_the_heap_flat() {
    let (mut game, mut player) = start();
    for _ in 0..40 {
        round(&mut game, &mut player);
    }
    let warm = counting::live();
    let rounds = 400;
    for _ in 0..rounds {
        round(&mut game, &mut player);
    }
    let (bytes, blocks) = grew(warm);
    println!(
        "{rounds} rounds ({} steps) after warm-up: heap {} bytes in {} blocks, grew {bytes} bytes and {blocks} \
         blocks; most held {} bytes",
        rounds * 65,
        warm.0,
        warm.1,
        counting::live().2
    );
    assert!(bytes <= 1024 && blocks <= 4, "the heap grew by {bytes} bytes in {blocks} blocks");
}

#[test]
fn loading_and_dropping_scenes_with_noise_and_paths_frees_them() {
    let once = || {
        let (mut game, mut player) = start();
        round(&mut game, &mut player);
    };
    for _ in 0..10 {
        once();
    }
    let warm = counting::live();
    for _ in 0..100 {
        once();
    }
    let (bytes, blocks) = grew(warm);
    println!("100 loads after warm-up: the heap grew {bytes} bytes and {blocks} blocks");
    assert!(bytes <= 1024 && blocks <= 4, "the heap grew by {bytes} bytes in {blocks} blocks");
}
