//! Recording and replaying, over and over, holds nothing more: 50 rounds of
//! recording a run's hashes, writing and reading the recording, and replaying
//! part of it from a fresh world (a jump back) keep the heap flat from round
//! 25 to 50 (bytes and blocks, counted by this binary's allocator); and 50
//! rounds of `replay --control` jumping to the end, back to the start (a
//! fresh world and UI each time), a shot and the state keep the process's
//! private bytes and handles flat. Alone in its own binary: the counts are
//! the whole process's.

use lumel::control::script::Script;
use lumel::control::Player;
use lumel::game::Game;
use lumel::render::RenderSettings;
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

struct Counting;

static BYTES: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size() as isize, Relaxed);
        BLOCKS.fetch_add(1, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        BYTES.fetch_sub(layout.size() as isize, Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.fetch_add(size as isize - layout.size() as isize, Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Heap bytes a run may still gain from round 25 to 50 (as `tests/leaks.rs` allows).
const SLACK: isize = 256;
/// Private bytes and handles that may come and go (Windows' heap and worker threads; `tests/leaks.rs`).
const COMMIT_SLACK: f64 = 8.0;
const HANDLE_SLACK: f64 = 8.0;

fn checks() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/checks")
}

/// One round: the run recorded with a hash a step, written and read back,
/// then its first 100 steps replayed from a fresh world against those hashes.
fn round(scene: &lumel::scene_file::SceneFile, steps: &Script) {
    let world = || {
        let mut game = Game::from_scene_file(scene, &checks()).unwrap();
        let mut player = Player::new(scene.start_camera(), 1.0, false);
        player.set_mode(game.mode());
        game.start(&mut player);
        (game, player, RenderSettings::default())
    };
    let (mut game, mut player, mut settings) = world();
    let mut recording = Script { steps: steps.steps.clone(), ..Script::default() };
    for input in &steps.steps {
        lumel::game::advance(&mut player, &mut game, input, &mut settings);
        recording.hashes.push(game.state_hash(&player, &settings));
    }
    let back = Script::parse(&recording.to_text()).unwrap();
    let (mut game, mut player, mut settings) = world();
    for (i, input) in back.steps[..100].iter().enumerate() {
        lumel::game::advance(&mut player, &mut game, input, &mut settings);
        assert_eq!(game.state_hash(&player, &settings), back.hashes[i], "step {}", i + 1);
    }
    assert!(!game.state_fields(&player, &settings).is_empty());
}

#[test]
fn recording_and_replaying_over_and_over_hold_nothing_more() {
    let scene = lumel::scene_file::read(&checks().join("jump.scene").to_string_lossy()).unwrap().0;
    let steps = Script::parse(&std::fs::read_to_string(checks().join("jump.txt")).unwrap()).unwrap();
    let held = || (BYTES.load(Relaxed), BLOCKS.load(Relaxed));
    for _ in 0..25 {
        round(&scene, &steps);
    }
    let warm = held();
    for _ in 25..50 {
        round(&scene, &steps);
    }
    let after = held();
    eprintln!("replay leaks: heap {:+} B {:+} blocks, rounds 25-50", after.0 - warm.0, after.1 - warm.1);
    assert!(after.0 - warm.0 <= SLACK && after.1 <= warm.1, "heap from round 25 to 50: {warm:?} -> {after:?}");
}

#[cfg(windows)]
#[test]
fn jumping_back_and_forth_in_a_replay_holds_nothing_more() {
    use std::io::Write;
    let shot = std::env::temp_dir().join(format!("lumel-replay-leaks-{}.png", std::process::id()));
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_lumel"))
        .args(["replay", "tests/checks/jump.txt", "--control", "--size", "320x180"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut commands = String::new();
    for _ in 0..50 {
        commands += &format!("frame 162\nframe 0\nstep 30\nshot {}\nstate\nmemory\n", shot.display());
    }
    child.stdin.take().unwrap().write_all(commands.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_file(&shot);
    let text = String::from_utf8_lossy(&out.stdout);
    let number = |line: &str, key: &str| -> f64 {
        line.split(&format!("\"{key}\":")).nth(1).unwrap().split([',', '}']).next().unwrap().parse().unwrap()
    };
    let rounds: Vec<(f64, f64)> = text
        .lines()
        .filter(|l| l.contains("\"memory\""))
        .map(|l| (number(l, "private_mb"), number(l, "handles")))
        .collect();
    assert_eq!(rounds.len(), 50, "{text}");
    let (warm, after) = (rounds[24], rounds[49]);
    eprintln!(
        "replay control leaks: private {:+.2} MB, handles {:+}, rounds 25-50",
        after.0 - warm.0,
        after.1 - warm.1
    );
    assert!(after.0 - warm.0 <= COMMIT_SLACK && after.1 - warm.1 <= HANDLE_SLACK, "{warm:?} -> {after:?}");
}
