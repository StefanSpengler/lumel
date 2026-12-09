//! Emitters and sound commands never pile up (`brainstorms/memory.md`): a
//! game spawns 20,000 copies of an object with an `emitter` line (50 a step,
//! each destroyed a step later) and fires 20,000 `play-sound` commands (50 a
//! step), carried out as the session does. After a warm-up the sound side's
//! live heap (bytes and blocks, counted by this binary's allocator while the
//! sound and the commands run; the world's own spawn and step are not
//! counted, they have their own checks), its voices, handles and events stay
//! flat. One test in its own binary, so nothing else allocates on its thread.

use lumel::audio::encode_wav;
use lumel::camera::Camera;
use lumel::control::command::Command;
use lumel::control::Player;
use lumel::game::outside::Ask;
use lumel::game::Game;
use lumel::math::Vec3;
use lumel::sound::GameSound;
use lumel::ui::{Stepped, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

struct Counting;

static BYTES: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

fn count(bytes: isize, blocks: isize) {
    if ON.with(Cell::get) {
        BYTES.fetch_add(bytes, Relaxed);
        BLOCKS.fetch_add(blocks, Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize, 1);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(-(layout.size() as isize), -1);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size as isize - layout.size() as isize, 0);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Runs `f` with the counter on.
fn counted<T>(f: impl FnOnce() -> T) -> T {
    ON.with(|on| on.set(true));
    let out = f();
    ON.with(|on| on.set(false));
    out
}

const SCENE: &str = "\
lumel scene 1
bus world effects
sound hum hum.wav loop
sound chime chime.wav bus world

object engine
  shape box
  template
  emitter hum volume 0.5 range 2 20 bus world
";

const PER_STEP: usize = 50;
/// 20,000 of each; the heap at step 200 and step 400 is compared.
const STEPS: usize = 400;

#[test]
fn emitters_and_play_sounds_never_pile_up() {
    let dir = std::env::temp_dir().join(format!("lumel-sound-leaks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hum.wav"), encode_wav(&vec![0.1; 4000])).unwrap();
    std::fs::write(dir.join("chime.wav"), encode_wav(&vec![0.1; 1600])).unwrap();
    let (scene_file, problems) = lumel::scene_file::parse(SCENE);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    let mut sound = GameSound::new();
    sound.follow(false);
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let play = Command::parse_line("play-sound chime at 1 0 -2 pitch 1.5").unwrap();
    let camera = Camera::new(Vec3::ZERO);
    let mut alive: Vec<String> = Vec::new();
    // (live bytes, live blocks, mixer voices, script sounds, emitters alive) after each step.
    let mut samples = Vec::new();
    for step in 0..STEPS {
        // The world's part, not counted: last step's copies go, new ones come, the step runs.
        for name in alive.drain(..) {
            game.run(&Command::Destroy(name)).unwrap();
        }
        for i in 0..PER_STEP {
            let spawn = Command::parse_line(&format!("spawn engine at {} 0 -3", i as f32 * 0.1)).unwrap();
            game.run(&spawn).unwrap();
            alive.push(format!("engine #{}", step * PER_STEP + i + 1));
        }
        assert!(alive.iter().all(|n| game.find(n).is_some()), "copies are named engine #N");
        // The sound's part, counted: commands, their asks carried out, the step's sound.
        let stepped = counted(|| {
            for _ in 0..PER_STEP {
                game.run(&play).unwrap();
            }
            for ask in game.take_asks() {
                if let Ask::Sound { handle, cue, start } = ask {
                    sound.play_handle(handle, &cue, start).unwrap();
                }
            }
            Stepped::default()
        });
        let events = game.step(&mut player);
        let stepped = Stepped { events, ..stepped };
        counted(|| {
            sound.react(&stepped, &game);
            sound.end_step(&game, &camera);
        });
        let voices = sound.mixer().unwrap().voices().count();
        let emitting = sound.mixer().unwrap().voices().filter(|v| v.position.is_some() && !v.fading).count();
        samples.push((BYTES.load(Relaxed), BLOCKS.load(Relaxed), voices, sound.script_sounds().len(), emitting));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let (half, last) = (samples[STEPS / 2 - 1], samples[STEPS - 1]);
    println!("after {} steps: {half:?}; after {STEPS}: {last:?}", STEPS / 2);
    assert_eq!(sound.starts, STEPS * PER_STEP * 2, "every chime and every emitter started");
    // Buffers double, so allow one small step; a leak of one block per spawn or play is 10,000 blocks.
    assert!(last.0 <= half.0 + 16 * 1024, "live bytes grew: {half:?} -> {last:?}");
    assert!(last.1 <= half.1 + 16, "live blocks grew: {half:?} -> {last:?}");
    assert_eq!((last.2, last.3), (half.2, half.3), "voices and script sounds flat");
    assert!(last.3 <= 256, "script sounds are capped: {}", last.3);
    assert!(last.4 > 0, "the copies' emitters play");
}
