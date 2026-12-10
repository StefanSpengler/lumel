//! Occlusion culling's card resources (`src/gpu/occlusion.rs`) come and go
//! with what they serve: the pyramid is made again at each new size, the
//! read-back ring once, nothing per frame, and all of it goes with a world.
//! Its own test binary, so nothing else in the process moves the numbers.

#![cfg(windows)]

use lumel::demo::World;
use lumel::game::Game;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::render::RenderSettings;
use lumel::sys::{com, memory};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

/// Heap bytes in use, all threads.
static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(process: isize, class: u32, info: *mut u8, len: u32, written: *mut u32) -> i32;
    fn NtQueryObject(handle: usize, class: u32, info: *mut u8, len: u32, written: *mut u32) -> i32;
}

/// This process's open handles: (semaphores and timers, every other kind).
/// The engine opens neither of the first two kinds; the card's driver does.
fn handles() -> (i64, i64) {
    let kinds = kinds();
    let driver = kinds.iter().filter(|(k, _)| matches!(k.as_str(), "Semaphore" | "Timer")).map(|(_, n)| n).sum();
    (driver, kinds.values().sum::<i64>() - driver)
}

/// This process's open handles by kind.
fn kinds() -> std::collections::BTreeMap<String, i64> {
    // ProcessHandleInformation (51) of this process (-1): a count, a reserved
    // word, then 40 bytes a handle, the handle's value first.
    let mut list = vec![0u64; 1 << 16];
    let mut written = 0;
    let status = unsafe { NtQueryInformationProcess(-1, 51, list.as_mut_ptr().cast(), 1 << 19, &mut written) };
    assert!(status >= 0, "listing this process's handles: status {status:#x}");
    let mut kinds = std::collections::BTreeMap::new();
    for entry in list[2..].chunks(5).take(list[0] as usize) {
        // ObjectTypeInformation (2): the kind's name, a UTF-16 string, first.
        let mut kind = [0u64; 128];
        let named = unsafe { NtQueryObject(entry[0] as usize, 2, kind.as_mut_ptr().cast(), 1024, &mut written) } >= 0;
        let name = named.then(|| {
            let len = (kind[0] & 0xffff) as usize / 2;
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(kind[1] as *const u16, len) })
        });
        *kinds.entry(name.unwrap_or_else(|| "?".into())).or_insert(0) += 1;
    }
    kinds
}

/// 50 rounds of resizing, turning occlusion off and on, and switching
/// worlds under one renderer: after the first 5, the COM references, the
/// handles and the heap stay where they were, and dropping the renderer
/// releases every reference. The process's private bytes and video memory
/// are printed, not judged: the driver's pools grow by a few MB now and then
/// over resizes, then settle (seen: flat from round 120 to 300).
///
/// Semaphores and timers are printed, not judged: the card's driver opens
/// them a few at a time whenever it likes (NVIDIA: up to 22 of each, the
/// same every run; in the first round, at round 30, or never). Every other
/// kind of handle is judged: a file or an event kept per round shows as 45.
#[test]
fn resizing_toggling_and_switching_worlds_leaves_nothing_behind() {
    let make =
        |software| GpuRenderer::headless(320, 180, RenderSettings::default(), GpuOptions { software, debug: false });
    let mut gpu = make(false).or_else(|_| make(true)).expect("a device opens");
    let (file, _, textures) = lumel::scene_file::read_with_images("scenes/city.scene").unwrap();
    let game = Game::from_scene_file_with(&file, std::path::Path::new("scenes"), &textures).unwrap();
    let mut city = game.scene().clone();
    let stress = World::Stress { objects: 5_000 };
    let other = stress.build(None);
    let mut round = |i: usize| {
        for k in 0..12 {
            if k % 4 == 0 {
                let size = [(320, 180), (400, 240), (640, 360)][(i + k / 4) % 3];
                gpu.resize(size.0, size.1).unwrap();
            }
            // On long enough to turn on, then off, then on again.
            city.env.occlusion_culling = !(6..9).contains(&k);
            gpu.render(&city, &file.orbit_camera(k as f32 * 0.1), 0.0).unwrap();
        }
        // Another world and back: everything the renderer kept for the city goes.
        for k in 0..3 {
            gpu.render(&other, &stress.orbit_camera(k as f32), 0.0).unwrap();
        }
        gpu.finish().unwrap();
    };
    let held = || {
        let m = memory::now().expect("the process's memory");
        let mb = |b: f64| (b / 1048576.0 * 10.0).round() / 10.0;
        let video = mb(memory::video_memory().unwrap_or(0) as f64);
        let h = handles();
        // The list is the whole count, so leaving two kinds out of it hides nothing else.
        assert!((h.0 + h.1 - m.handles as i64).abs() <= 8, "listed {h:?}, counted {}", m.handles);
        (com::live(), h, LIVE_BYTES.load(Ordering::Relaxed), mb(m.private_bytes as f64), video)
    };
    (0..5).for_each(&mut round);
    let start = held();
    let kinds_start = kinds();
    (5..50).for_each(&mut round);
    let end = held();
    let kinds_end = kinds();
    let changed: Vec<String> = kinds_start
        .keys()
        .chain(kinds_end.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|k| {
            let (a, b) = (kinds_start.get(k).copied().unwrap_or(0), kinds_end.get(k).copied().unwrap_or(0));
            (a != b).then(|| format!("{k} {a}->{b}"))
        })
        .collect();
    println!("handle kinds that changed: {changed:?}");
    println!(
        "after 5 rounds {start:?}, after 50 {end:?} (COM references, (semaphores and timers, other handles), \
         heap bytes, private MB, video MB)"
    );
    assert_eq!(end.0, start.0, "COM references held");
    assert!(
        end.1 .1 <= start.1 .1 + 4,
        "handles other than semaphores and timers: {start:?} then {end:?}, {changed:?}"
    );
    assert!(end.2 - start.2 < 64 * 1024, "the heap grew by {} bytes over 45 rounds", end.2 - start.2);
    drop(gpu);
    assert_eq!(com::live(), 0, "dropping the renderer releases every reference it held");
}
