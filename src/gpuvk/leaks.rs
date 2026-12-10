//! Leak cycles on Vulkan, after the incidents others hit (`brainstorms/memory.md`):
//! devices made and dropped (wgpu's device kept alive by its own staging
//! list), swap chains made again on resize (old chains and their per-image
//! semaphores left behind), acceleration structures rebuilt (Unity DXR's
//! leaked on recreate; Unreal's orphaned scratch), and whole renderers made
//! and dropped. Each cycle runs 3 times to warm up, then 50 (20 for a whole
//! renderer), and from the middle round to the last:
//!
//! - the device's live Vulkan objects by kind, the memory allocator's blocks
//!   and pieces and the renderer's resources stay exactly the same, and no
//!   device or instance outlives its drop;
//! - this binary's heap (a counting allocator) gains no block and at most
//!   256 bytes;
//! - kernel handles gain at most 8, and private bytes (the heaps settled
//!   first, `sys::memory::settle`) at most 8 MB where one device lives
//!   through the cycle; a gain past that fails only if twice as many rounds
//!   again gain past it too ([`Grown`]): a leak gains again, a driver's
//!   pool growing once (32 MB host-memory steps were seen on NVIDIA with
//!   ray queries) comes once. Where every round makes a device, NVIDIA's driver pools what a
//!   dropped device held (it climbs about 8 MB a device for the first 20,
//!   then swings by up to 200 MB and levels off: +1.2 MB from round 100 to
//!   200), so there they are shown, not judged, as `tests/leaks.rs` does for
//!   a card's driver.
//!
//! Each cycle runs in a process of its own (this test binary again, one test,
//! one thread), so no other test's memory moves the numbers.

use super::pictures::{settings, TIME};
use super::{Gpu, GpuOptions, VulkanRenderer};
use crate::demo::World;
use crate::render::View;
use crate::sys::vulkan::{live_devices, live_instances};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

const CYCLE: &str = "LUMEL_VK_LEAK_CYCLE";
const HEAP_SLACK: isize = 256;
const COMMIT_SLACK: isize = 8 << 20;
const HANDLE_SLACK: isize = 8;
/// How many times longer the second window is than the one judged ([`Grown`]).
const CONFIRM: usize = 2;
/// Each cycle, its rounds, and whether private bytes are judged (one device lives through it).
const CYCLES: [(&str, usize, bool); 12] = [
    ("temporal and lens", 50, true),
    ("cutouts", 50, true),
    ("device", 50, false),
    ("swap chain", 50, true),
    ("structures", 50, true),
    ("screen shadows", 50, true),
    ("renderer", 20, false),
    ("planted heap", 50, true),
    ("planted private bytes", 50, true),
    ("planted handles", 50, true),
    ("planted chunks", 50, true),
    ("planted step", 50, true),
];

/// What each planted cycle must end in: the failure it must cause, or none
/// (a step that comes once must pass), so a check that can't see a leak
/// can't pass, and the step-and-trend rule ([`Grown`]) is held both ways.
fn planted(name: &str) -> Option<Option<&'static str>> {
    match name {
        "planted heap" => Some(Some("the heap grew")),
        "planted private bytes" | "planted chunks" => Some(Some("private bytes grew")),
        "planted handles" => Some(Some("handles grew")),
        "planted step" => Some(None),
        _ => None,
    }
}

/// `bytes` of fresh private pages, written to, never freed: outside the
/// heap, so only private bytes see them (as a driver's pool would be).
fn commit_outside_the_heap(bytes: usize) {
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *mut u8, size: usize, kind: u32, protect: u32) -> *mut u8;
    }
    // MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE.
    let p = unsafe { VirtualAlloc(std::ptr::null_mut(), bytes, 0x3000, 4) };
    assert!(!p.is_null(), "VirtualAlloc");
    unsafe { std::ptr::write_bytes(p, 1, bytes) };
}

/// Counts this test binary's live heap (only the leak child reads it: one test, one thread).
struct Counting;

static BYTES: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);

// SAFETY: every call goes to the system allocator unchanged; the counts only add and subtract.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            BYTES.fetch_add(layout.size() as isize, Relaxed);
            BLOCKS.fetch_add(1, Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(layout);
        if !p.is_null() {
            BYTES.fetch_add(layout.size() as isize, Relaxed);
            BLOCKS.fetch_add(1, Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        BYTES.fetch_sub(layout.size() as isize, Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let p = System.realloc(ptr, layout, size);
        if !p.is_null() {
            BYTES.fetch_add(size as isize - layout.size() as isize, Relaxed);
        }
        p
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What the process and the device hold at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    heap: (isize, isize),
    private: isize,
    handles: isize,
    /// The device's side, exact: live objects by kind, memory blocks and pieces, resources.
    card: Option<super::Usage>,
}

fn held(r: Option<&VulkanRenderer>) -> Held {
    crate::sys::memory::settle();
    let m = crate::sys::memory::now().expect("Windows reports the process's memory");
    let card = r.map(VulkanRenderer::usage);
    let heap = (BYTES.load(Relaxed), BLOCKS.load(Relaxed));
    Held { heap, private: m.private_bytes as isize, handles: m.handles as isize, card }
}

fn traced() -> VulkanRenderer {
    let mut r = VulkanRenderer::headless(320, 180, settings(View::Lit)).expect("checked by the parent");
    let _ = r.set_ray_traced_shadows(true);
    r
}

/// What was held after the middle round, after the last, and, when private
/// bytes or handles gained past their slack in between, after twice as many
/// rounds again: a gain that comes again is a trend (a leak), one that
/// doesn't is a step (a driver's pool growing once). Twice, so a leak handed
/// out in chunks up to 50 rounds apart shows again. `tests/leaks.rs`, `Seen`,
/// has the reasoning; the planted cycles here prove it on this code.
struct Grown {
    middle: Held,
    last: Held,
    again: Option<Held>,
}

impl Grown {
    /// Whether `gain` passed `slack` from the middle to the last and again after.
    fn twice(&self, gain: fn(&Held, &Held) -> isize, slack: isize) -> bool {
        gain(&self.last, &self.middle) > slack && self.again.map_or(true, |a| gain(&a, &self.last) > slack)
    }
}

fn private_gain(a: &Held, b: &Held) -> isize {
    a.private - b.private
}

fn handle_gain(a: &Held, b: &Held) -> isize {
    a.handles - b.handles
}

/// Runs `cycle` 3 + `rounds` times (and the second half again if needed, see [`Grown`]).
fn growth(
    rounds: usize,
    judge_private: bool,
    r: &mut Option<VulkanRenderer>,
    mut cycle: impl FnMut(&mut Option<VulkanRenderer>),
) -> Grown {
    for _ in 0..3 + rounds / 2 {
        cycle(r);
    }
    let middle = held(r.as_ref());
    for _ in rounds / 2..rounds {
        cycle(r);
    }
    let last = held(r.as_ref());
    let over =
        (judge_private && private_gain(&last, &middle) > COMMIT_SLACK) || handle_gain(&last, &middle) > HANDLE_SLACK;
    let again = over.then(|| {
        for _ in 0..CONFIRM * (rounds - rounds / 2) {
            cycle(r);
        }
        held(r.as_ref())
    });
    Grown { middle, last, again }
}

/// One cycle, in this process: panics on a leak.
fn run(name: &str, rounds: usize, judge_private: bool) {
    let world = World::Stress { objects: 600 };
    let (demo, stress) = (World::Demo.build(None), world.build(None));
    let camera = world.default_camera();
    let grown = match name {
        "device" => growth(rounds, judge_private, &mut None, |_| {
            drop(Gpu::new(GpuOptions::default()).unwrap());
            assert_eq!((live_devices(), live_instances()), (0, 0), "a device or instance outlived its drop");
        }),
        "swap chain" => {
            let window = super::swapchain::Window::hidden(320, 180).unwrap();
            let mut r = Some(traced());
            let gpu = &mut r.as_mut().unwrap().gpu;
            let mut chain = Some(super::swapchain::Swapchain::new(gpu, (window.instance, window.hwnd)).unwrap());
            let (mut big, mut cycles) = (false, 0);
            let out = growth(rounds, judge_private, &mut r, |r| {
                let (r, c) = (r.as_mut().unwrap(), chain.as_mut().unwrap());
                cycles += 1;
                big = !big;
                window.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 });
                c.recreate(&mut r.gpu).unwrap();
                r.render(&demo, &camera, TIME).unwrap();
                r.present_to(c).unwrap();
                r.finish().unwrap();
            });
            let r = r.as_mut().unwrap();
            assert_eq!(chain.as_ref().unwrap().made as usize, cycles + 1);
            chain.take().unwrap().release(&mut r.gpu);
            out
        }
        // Every round switches worlds: every mesh's structure is built anew, the old ones retired.
        "structures" => growth(rounds, judge_private, &mut Some(traced()), |r| {
            let r = r.as_mut().unwrap();
            if !r.can_trace() {
                return;
            }
            r.build_accel(&demo, TIME, false).unwrap();
            r.render(&stress, &camera, TIME).unwrap();
            r.render(&demo, &camera, TIME).unwrap();
            r.finish().unwrap();
        }),
        // Ambient occlusion and contact shadows on, off, and the size changed under them.
        "screen shadows" => {
            let plain = demo.clone();
            let shadowed = super::pictures_screen::on(demo.clone(), true, true);
            let camera = World::Demo.default_camera();
            let mut big = false;
            let made = VulkanRenderer::headless(320, 180, settings(View::Lit)).expect("checked by the parent");
            growth(rounds, judge_private, &mut Some(made), |r| {
                let r = r.as_mut().unwrap();
                for scene in [&shadowed, &plain, &shadowed] {
                    r.render(scene, &camera, TIME).unwrap();
                }
                big = !big;
                r.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 }).unwrap();
                r.render(&shadowed, &camera, TIME).unwrap();
                r.finish().unwrap();
            })
        }
        // Cutouts drawn and traced, whole again, and the size changed under them.
        "cutouts" => {
            let (mut cut, _) = super::pictures_screen::file("cutout");
            let camera = super::pictures_screen::file("cutout").1;
            let mut whole = cut.clone();
            for o in &mut whole.objects {
                o.material.finish_mut().cutout = 0.0;
            }
            cut.env.sun_shadow_rays = true;
            whole.env.sun_shadow_rays = true;
            let mut big = false;
            growth(rounds, judge_private, &mut Some(traced()), |r| {
                let r = r.as_mut().unwrap();
                for scene in [&cut, &whole, &cut] {
                    r.render(scene, &camera, TIME).unwrap();
                }
                big = !big;
                r.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 }).unwrap();
                r.render(&cut, &camera, TIME).unwrap();
                r.finish().unwrap();
            })
        }
        // Temporal anti-aliasing and depth of field on, off, and the size changed under them
        // (the histories and half-resolution targets start again).
        "temporal and lens" => {
            let mut taa = World::Demo.default_camera();
            taa.film.antialiasing = crate::render::taa::Method::Taa;
            let mut lens = World::Demo.default_camera();
            lens.fov_y = 20f32.to_radians();
            (lens.film.dof.on, lens.film.dof.focus_distance, lens.film.dof.max_blur) = (true, 3.0, 0.05);
            let plain = World::Demo.default_camera();
            let made = VulkanRenderer::headless(320, 180, settings(View::Lit)).expect("checked by the parent");
            let mut big = false;
            growth(rounds, judge_private, &mut Some(made), |r| {
                let r = r.as_mut().unwrap();
                for camera in [&taa, &taa, &lens, &plain, &taa] {
                    r.render(&demo, camera, TIME).unwrap();
                }
                big = !big;
                r.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 }).unwrap();
                r.render(&demo, &taa, TIME).unwrap();
                r.render(&demo, &lens, TIME).unwrap();
                r.finish().unwrap();
            })
        }
        "renderer" => growth(rounds, judge_private, &mut None, |_| {
            let mut r = traced();
            r.render(&stress, &camera, TIME).unwrap();
            r.resize(400, 240).unwrap();
            r.render(&demo, &camera, TIME).unwrap();
            r.finish().unwrap();
            drop(r);
            assert_eq!((live_devices(), live_instances()), (0, 0), "a renderer's device outlived it");
        }),
        // Leaks on purpose (see `planted`), counted from the first round: 3 warm-up and 25 come
        // before the window judged (rounds 29-53), and the second window is rounds 54-103.
        "planted heap" => growth(rounds, judge_private, &mut None, |_| {
            Box::leak(Box::new([0u8; 48]));
        }),
        "planted private bytes" => growth(rounds, judge_private, &mut None, |_| commit_outside_the_heap(1 << 20)),
        // No heap kept, only a handle: only the handle count can see it.
        "planted handles" => {
            let me = std::env::current_exe().unwrap();
            growth(rounds, judge_private, &mut None, |_| std::mem::forget(std::fs::File::open(&me).unwrap()))
        }
        // A pool's chunks: 32 MB at rounds 20, 50, 80; a second window only as long would miss 80.
        "planted chunks" => {
            let mut round = 0;
            growth(rounds, judge_private, &mut None, |_| {
                round += 1;
                if round % 30 == 20 {
                    commit_outside_the_heap(32 << 20);
                }
            })
        }
        // One 16 MB step, twice the slack, in the window judged: a step, not a leak.
        "planted step" => {
            let mut round = 0;
            growth(rounds, judge_private, &mut None, |_| {
                round += 1;
                if round == 31 {
                    commit_outside_the_heap(16 << 20);
                }
            })
        }
        _ => panic!("no cycle {name}"),
    };
    let (middle, last) = (grown.middle, grown.last);
    let (bytes, blocks) = (last.heap.0 - middle.heap.0, last.heap.1 - middle.heap.1);
    let (private, handles) = (private_gain(&last, &middle), handle_gain(&last, &middle));
    let judged = if judge_private { "" } else { " (the driver's, not judged)" };
    let again = grown.again.map_or(String::new(), |a| {
        let (p, h) = (private_gain(&a, &last), handle_gain(&a, &last));
        format!("; then over twice as many rounds again: private bytes {p:+}, handles {h:+}")
    });
    println!(
        "vulkan leak cycle {name}: {rounds} rounds; middle to last: heap {bytes:+} bytes in {blocks:+} blocks, \
         private bytes {private:+}{judged}, handles {handles:+}, card {}{again}",
        if last.card == middle.card { "the same" } else { "changed" }
    );
    assert_eq!(last.card, middle.card, "{name}: what the card holds changed");
    assert!(blocks <= 0 && bytes <= HEAP_SLACK, "{name}: the heap grew by {bytes} bytes in {blocks} blocks");
    assert!(!grown.twice(handle_gain, HANDLE_SLACK), "{name}: handles grew by {handles}{again}");
    let leaked = judge_private && grown.twice(private_gain, COMMIT_SLACK);
    assert!(!leaked, "{name}: private bytes grew by {private}{again}");
}

#[test]
fn vulkan_cycles_leave_nothing_behind() {
    if let Ok(name) = std::env::var(CYCLE) {
        let &(_, rounds, judge) = CYCLES.iter().find(|c| c.0 == name).expect("a known cycle");
        // `LEAKS_ROUNDS=200`: more rounds, to see whether a growth levels off.
        let rounds = std::env::var("LEAKS_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(rounds);
        return run(&name, rounds, judge);
    }
    // Skip where Vulkan can't open (a failure with LUMEL_EXPECT_GPU): the renderer says why.
    let _apart = super::tests::apart(false);
    if super::pictures::open(settings(View::Lit)).is_none() {
        return;
    }
    // The cycles run in processes of their own: the driver's locks that make Direct3D 12 and
    // Vulkan side by side hang are per process, so the other tests here need not wait for them
    // (under load the eight cycles took minutes, and every Direct3D 12 test waited behind them).
    drop(_apart);
    let me = std::env::current_exe().unwrap();
    for (name, _, _) in CYCLES {
        let out = std::process::Command::new(&me)
            .args(["gpuvk::leaks::vulkan_cycles_leave_nothing_behind", "--exact", "--nocapture", "--test-threads", "1"])
            .env(CYCLE, name)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        let line = text.lines().find(|l| l.contains("vulkan leak cycle")).unwrap_or("(no result line)");
        eprintln!("{}", line.trim_start_matches("test gpuvk::leaks::vulkan_cycles_leave_nothing_behind ... "));
        match planted(name) {
            Some(Some(failure)) => {
                assert!(!out.status.success() && text.contains(failure), "{name}: the leak went unseen:\n{text}")
            }
            Some(None) => assert!(out.status.success(), "{name}: one step failed, as a leak would:\n{text}"),
            None => assert!(out.status.success(), "{name}:\n{text}"),
        }
    }
}
