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
//!   256 bytes, kernel handles at most 8;
//! - private bytes gain at most 8 MB where one device lives through the
//!   cycle. Where every round makes a device, NVIDIA's driver pools what a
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
/// Each cycle, its rounds, and whether private bytes are judged (one device lives through it).
const CYCLES: [(&str, usize, bool); 11] = [
    ("temporal and lens", 50, true),
    ("fog", 50, true),
    // Private bytes aren't judged here: with ray queries the driver takes and gives back its own
    // memory in 32 MB steps (12 runs: +0, +32, +134, -34, -99 MB; 200 rounds: +0). The heap, the
    // handles and the card's objects, blocks and pieces are judged exactly.
    ("bounce", 50, false),
    // Every round traces whole volumes on the processor: fewer rounds.
    ("bounce on the processor", 20, false),
    ("cutouts", 50, true),
    ("device", 50, false),
    ("swap chain", 50, true),
    ("structures", 50, true),
    ("screen shadows", 50, true),
    ("renderer", 20, false),
    ("planted", 50, true),
];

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

/// Runs `cycle` 3 + `rounds` times; what was held after the middle round and after the last.
fn growth(
    rounds: usize,
    r: &mut Option<VulkanRenderer>,
    mut cycle: impl FnMut(&mut Option<VulkanRenderer>),
) -> (Held, Held) {
    for _ in 0..3 + rounds / 2 {
        cycle(r);
    }
    let middle = held(r.as_ref());
    for _ in rounds / 2..rounds {
        cycle(r);
    }
    (middle, held(r.as_ref()))
}

/// One cycle, in this process: panics on a leak.
fn run(name: &str, rounds: usize, judge_private: bool) {
    let world = World::Stress { objects: 600 };
    let (demo, stress) = (World::Demo.build(None), world.build(None));
    let camera = world.default_camera();
    let (middle, last) = match name {
        "device" => growth(rounds, &mut None, |_| {
            drop(Gpu::new(GpuOptions::default()).unwrap());
            assert_eq!((live_devices(), live_instances()), (0, 0), "a device or instance outlived its drop");
        }),
        "swap chain" => {
            let window = super::swapchain::Window::hidden(320, 180).unwrap();
            let mut r = Some(traced());
            let gpu = &mut r.as_mut().unwrap().gpu;
            let mut chain = Some(super::swapchain::Swapchain::new(gpu, (window.instance, window.hwnd)).unwrap());
            let mut big = false;
            let out = growth(rounds, &mut r, |r| {
                let (r, c) = (r.as_mut().unwrap(), chain.as_mut().unwrap());
                big = !big;
                window.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 });
                c.recreate(&mut r.gpu).unwrap();
                r.render(&demo, &camera, TIME).unwrap();
                r.present_to(c).unwrap();
                r.finish().unwrap();
            });
            let r = r.as_mut().unwrap();
            assert_eq!(chain.as_ref().unwrap().made as usize, 3 + rounds + 1);
            chain.take().unwrap().release(&mut r.gpu);
            out
        }
        // Every round switches worlds: every mesh's structure is built anew, the old ones retired.
        "structures" => growth(rounds, &mut Some(traced()), |r| {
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
            growth(rounds, &mut Some(made), |r| {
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
        // Bounce light on, off, another volume's size, and the size of the picture changed under
        // it, with the probes traced by the card ("bounce") and by the processor.
        "bounce" | "bounce on the processor" => {
            let (on, camera) = super::pictures_screen::file("showcase");
            let mut off = on.clone();
            off.env.bounce.on = false;
            let mut other = demo.clone();
            other.env.bounce = crate::scene::Bounce { on: true, ..crate::scene::Bounce::default() };
            let (other_camera, mut big) = (World::Demo.default_camera(), false);
            let mut made = VulkanRenderer::headless(320, 180, settings(View::Lit)).expect("checked by the parent");
            made.set_bounce_on_processor(name != "bounce");
            if name == "bounce" {
                if !made.can_trace() {
                    // Said out loud, never a quiet pass on the processor's path alone.
                    println!("vulkan leak cycle bounce: SKIPPED, this device has no ray queries");
                    return;
                }
                assert!(made.bounce_on_card(), "the bounce cycle must trace on the card");
            }
            growth(rounds, &mut Some(made), |r| {
                let r = r.as_mut().unwrap();
                for scene in [&on, &off, &on] {
                    r.render(scene, &camera, TIME).unwrap();
                }
                r.render(&other, &other_camera, TIME).unwrap();
                big = !big;
                r.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 }).unwrap();
                r.render(&on, &camera, TIME).unwrap();
                r.finish().unwrap();
            })
        }
        // The fog's volume on, off, with the sun's shadow traced (its small map) and not,
        // and the size changed under it.
        "fog" => {
            let foggy = super::pictures_fog::foggy_demo();
            let mut traced_fog = foggy.clone();
            traced_fog.env.sun_shadow_rays = true;
            let camera = World::Demo.default_camera();
            let mut big = false;
            growth(rounds, &mut Some(traced()), |r| {
                let r = r.as_mut().unwrap();
                for scene in [&foggy, &demo, &traced_fog, &demo, &foggy] {
                    r.render(scene, &camera, TIME).unwrap();
                }
                big = !big;
                r.resize(if big { 400 } else { 320 }, if big { 240 } else { 180 }).unwrap();
                r.render(&foggy, &camera, TIME).unwrap();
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
            growth(rounds, &mut Some(traced()), |r| {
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
            growth(rounds, &mut Some(made), |r| {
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
        "renderer" => growth(rounds, &mut None, |_| {
            let mut r = traced();
            r.render(&stress, &camera, TIME).unwrap();
            r.resize(400, 240).unwrap();
            r.render(&demo, &camera, TIME).unwrap();
            r.finish().unwrap();
            drop(r);
            assert_eq!((live_devices(), live_instances()), (0, 0), "a renderer's device outlived it");
        }),
        // A leak on purpose, so a check that can't see one can't pass.
        "planted" => growth(rounds, &mut None, |_| {
            Box::leak(Box::new([0u8; 48]));
        }),
        _ => panic!("no cycle {name}"),
    };
    let (bytes, blocks) = (last.heap.0 - middle.heap.0, last.heap.1 - middle.heap.1);
    let (private, handles) = (last.private - middle.private, last.handles - middle.handles);
    let judged = if judge_private { "" } else { " (the driver's, not judged)" };
    println!(
        "vulkan leak cycle {name}: {rounds} rounds; middle to last: heap {bytes:+} bytes in {blocks:+} blocks, \
         private bytes {private:+}{judged}, handles {handles:+}, card {}",
        if last.card == middle.card { "the same" } else { "changed" }
    );
    assert_eq!(last.card, middle.card, "{name}: what the card holds changed");
    assert!(blocks <= 0 && bytes <= HEAP_SLACK, "{name}: the heap grew by {bytes} bytes in {blocks} blocks");
    assert!(handles <= HANDLE_SLACK, "{name}: handles grew by {handles}");
    assert!(!judge_private || private <= COMMIT_SLACK, "{name}: private bytes grew by {private}");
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
        match name {
            "planted" => {
                assert!(!out.status.success() && text.contains("the heap grew"), "the planted leak went unseen")
            }
            _ => assert!(out.status.success(), "{name}:\n{text}"),
        }
    }
}
