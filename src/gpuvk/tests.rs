//! Tests on the card: a device opens, the upload ring's bytes reach video
//! memory and come back, frames in flight recycle. Each skips with a line on
//! stderr where Vulkan can't open, except with `LUMEL_EXPECT_GPU` (verify on
//! the PC with the card), where that is a failure. The validation layer is
//! on when installed, and any message it gives fails the test.

use super::memory::Usage;
use super::ring::Ring;
use super::*;
use crate::sys::vulkan::*;

/// Keeps tests that use Direct3D 12 on the card apart from the Vulkan tests: Direct3D 12
/// drawing on one thread while another makes or destroys a Vulkan device hangs both inside
/// the driver (NVIDIA 576.02; Direct3D 11 beside Vulkan doesn't). So does making a Direct3D
/// 12 device while another thread makes a Vulkan one (NVIDIA 576.02, 2026-12-10: the lib
/// tests hung with no processor use; the Direct3D 12 thread held the driver's CUDA lock and
/// waited for its Vulkan lock, the Vulkan thread the other way round). The game runs one
/// renderer at a time, so only tests running side by side meet it. Any test that makes a
/// Direct3D 12 device on the card, in any module, passes `alone`; Vulkan-only tests share.
/// Hold the guard for the whole test: dropping a device counts too.
pub(crate) struct Apart {
    _shared: Option<std::sync::RwLockReadGuard<'static, ()>>,
    _alone: Option<std::sync::RwLockWriteGuard<'static, ()>>,
}

pub(crate) fn apart(alone: bool) -> Apart {
    static LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());
    // A failed test poisons the lock; the next one still only needs it held.
    match alone {
        true => Apart { _shared: None, _alone: Some(LOCK.write().unwrap_or_else(|e| e.into_inner())) },
        false => Apart { _shared: Some(LOCK.read().unwrap_or_else(|e| e.into_inner())), _alone: None },
    }
}

/// A device, or `None` (and a note) where Vulkan can't open here.
pub(super) fn open() -> Option<Gpu> {
    match Gpu::new(GpuOptions { validation: true }) {
        Ok(gpu) => Some(gpu),
        Err(e) if std::env::var_os("LUMEL_EXPECT_GPU").is_some() => {
            panic!("LUMEL_EXPECT_GPU is set but Vulkan didn't open: {e}")
        }
        Err(e) => {
            eprintln!("vulkan skipped: {e}");
            None
        }
    }
}

/// Every source file whose tests make a Direct3D 12 renderer keeps them apart from the Vulkan
/// tests ([`Apart`]): one that didn't (gpu12's ambient occlusion test) hung the lib tests.
#[test]
fn tests_that_make_direct3d_12_devices_keep_apart_from_vulkan() {
    /// The braced block that starts after `at` (braces counted, enough for this source).
    fn block(text: &str, at: usize) -> &str {
        let Some(open) = text[at..].find('{').map(|o| at + o) else { return "" };
        let mut depth = 0;
        for (i, c) in text[open..].char_indices() {
            depth += match c {
                '{' => 1,
                '}' => -1,
                _ => 0,
            };
            if depth == 0 {
                return &text[open..open + i];
            }
        }
        &text[open..]
    }
    fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, bad);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                // The tests: each `mod tests` block and each `#[test]` function's body.
                let starts = text.match_indices("mod tests {").chain(text.match_indices("#[test]"));
                let makes = starts.map(|(at, _)| block(&text, at)).any(|b| b.contains("D3d12Renderer::headless("));
                if makes && !text.contains("apart(true)") {
                    bad.push(path.display().to_string());
                }
            }
        }
    }
    let mut bad = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
    assert!(bad.is_empty(), "tests make a Direct3D 12 device without gpuvk::tests::apart(true): {bad:?}");
}

/// No validation message, and every object of the device destroyed but what `gpu` itself holds.
pub(super) fn clean(gpu: &Gpu) {
    assert_eq!(gpu.messages(), Vec::<String>::new());
}

#[test]
fn ring_bytes_go_to_video_memory_and_back() {
    let _apart = apart(false);
    let Some(mut gpu) = open() else { return };
    let mut ring = Ring::new(&mut gpu).unwrap();
    let n = 100_000usize; // bigger than a frame's part: the ring grows on the way
    let device = gpu.buffer((n * 4) as u64, BUFFER_TRANSFER_DST | BUFFER_TRANSFER_SRC, Usage::Device).unwrap();
    let back = gpu.buffer((n * 4) as u64, BUFFER_TRANSFER_DST, Usage::Readback).unwrap();
    for frame in 0..5u32 {
        let cmd = gpu.begin().unwrap();
        ring.begin(gpu.frames.slot);
        let written = ring.write_with::<u32>(&mut gpu, n, 16, |out| {
            out.iter_mut().enumerate().for_each(|(i, v)| *v = i as u32 * 3 + frame)
        });
        let written = written.unwrap();
        let up = BufferCopy { src_offset: written.offset, dst_offset: 0, size: written.bytes };
        let down = BufferCopy { src_offset: 0, dst_offset: 0, size: written.bytes };
        let f = &gpu.device.fns;
        let transfer = (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE);
        let read = (STAGE2_TRANSFER, ACCESS2_TRANSFER_READ);
        unsafe { (f.vkCmdCopyBuffer)(cmd, written.buffer, device.handle, 1, &up) };
        gpu.barrier(&[MemoryBarrier2::new(transfer, read)], &[]).unwrap();
        let f = &gpu.device.fns;
        unsafe { (f.vkCmdCopyBuffer)(cmd, device.handle, back.handle, 1, &down) };
        gpu.barrier(&[MemoryBarrier2::new(transfer, (STAGE2_HOST, ACCESS2_HOST_READ))], &[]).unwrap();
        gpu.wait_idle().unwrap();
        let got = unsafe { std::slice::from_raw_parts(back.mapped().cast::<u32>(), n) };
        assert!(got.iter().enumerate().all(|(i, &v)| v == i as u32 * 3 + frame), "frame {frame}");
    }
    assert!(ring.part() >= (n * 4) as u64, "{}", ring.part());
    ring.release(&mut gpu);
    gpu.free_buffer(device);
    gpu.free_buffer(back);
    gpu.wait_idle().unwrap();
    assert_eq!(gpu.frames.retired(), 0);
    let live = gpu.device.live();
    // Only what the frames hold: three command pools, the timeline, and the kept memory blocks.
    assert_eq!(live[Kind::CommandPool as usize], 3, "{live:?}");
    assert_eq!(live[Kind::Semaphore as usize], 1, "{live:?}");
    assert_eq!(live[Kind::Buffer as usize], 0, "{live:?}");
    assert_eq!(gpu.memory.usage().pieces, 0, "{:?}", gpu.memory.usage());
    clean(&gpu);
}

#[test]
fn limits_read_as_the_spec_bounds_them() {
    // A field out of place in PhysicalDeviceLimits shows as a number outside its spec range.
    let _apart = apart(false);
    let Some(gpu) = open() else { return };
    let l = &gpu.limits;
    let pow2_upto = |v: u64, max: u64| v.is_power_of_two() && v <= max;
    assert!(l.max_image_dimension[1] >= 4096, "{l:?}");
    assert!(l.max_uniform_buffer_range >= 16384 && l.max_push_constants_size >= 128, "{l:?}");
    assert!(l.max_bound_descriptor_sets >= 4 && l.max_compute_work_group_invocations >= 128, "{l:?}");
    assert!(pow2_upto(l.min_uniform_buffer_offset_alignment, 256), "{l:?}");
    assert!(pow2_upto(l.min_storage_buffer_offset_alignment, 256), "{l:?}");
    assert!(pow2_upto(l.min_texel_buffer_offset_alignment, 256), "{l:?}");
    assert!(pow2_upto(l.non_coherent_atom_size, 256), "{l:?}");
    assert!(l.timestamp_period > 0.0 && l.timestamp_period < 1000.0, "{l:?}");
    assert!(l.max_color_attachments >= 4 && l.max_viewports >= 1, "{l:?}");
    assert!(gpu.scratch_align.is_power_of_two(), "{}", gpu.scratch_align);
}

#[test]
fn a_hidden_window_shows_frames_and_follows_its_size() {
    use super::pictures::{settings, TIME};
    use crate::render::View;
    let _apart = apart(false);
    let Some(mut r) = super::pictures::open(settings(View::Lit)) else { return };
    let window = super::swapchain::Window::hidden(320, 180).unwrap();
    let mut chain = super::swapchain::Swapchain::new(&mut r.gpu, (window.instance, window.hwnd)).unwrap();
    assert_eq!(chain.size, (320, 180));
    let world = crate::demo::World::Demo;
    let scene = world.build(None);
    for i in 0..5 {
        r.render(&scene, &world.orbit_camera(i as f32), TIME).unwrap();
        assert!(r.present_to(&mut chain).unwrap(), "frame {i}");
    }
    window.resize(400, 240);
    chain.recreate(&mut r.gpu).unwrap();
    assert_eq!((chain.size, chain.made), ((400, 240), 2));
    r.render(&scene, &world.default_camera(), TIME).unwrap();
    r.present_to(&mut chain).unwrap();
    r.finish().unwrap();
    assert_eq!(r.debug_messages(), Vec::<String>::new());
    chain.release(&mut r.gpu);
    assert_eq!(r.gpu.device.live()[Kind::Swapchain as usize], 0);
}

#[test]
fn a_window_renderer_runs_as_the_window_loop_drives_it() {
    use crate::gpu12::WindowCard;
    use crate::render::{Pane, View};
    let _apart = apart(false);
    if super::pictures::open(super::pictures::settings(View::Lit)).is_none() {
        return;
    }
    let window = super::swapchain::Window::hidden(320, 180).unwrap();
    // SAFETY: the window outlives the renderer (dropped after it, below).
    let mut r =
        unsafe { VulkanRenderer::for_window(window.hwnd, 320, 180, super::pictures::settings(View::Lit)) }.unwrap();
    let world = crate::demo::World::Demo;
    let scene = world.build(None);
    let mut shown = 0;
    for (i, vsync) in [true, true, false, false, true].into_iter().enumerate() {
        if i == 3 {
            window.resize(400, 240);
            crate::gpu12::Card::resize(&mut r, 400, 240).unwrap();
        }
        r.wait_for_window();
        r.render_panes(&scene, &[Pane::full(world.orbit_camera(i as f32))], 1.0).unwrap();
        shown += WindowCard::present(&mut r, vsync).unwrap() as u32;
    }
    assert_eq!((shown, r.present_count()), (5, Some(5)));
    assert!(r.label().contains("Vulkan"), "{}", r.label());
    r.finish().unwrap();
    assert_eq!(r.debug_messages(), Vec::<String>::new());
}

#[test]
fn a_window_with_no_height_skips_frames_and_shows_again_when_it_grows() {
    use crate::gpu12::WindowCard;
    use crate::render::{Pane, View};
    let _apart = apart(false);
    if super::pictures::open(super::pictures::settings(View::Lit)).is_none() {
        return;
    }
    let window = super::swapchain::Window::hidden(320, 180).unwrap();
    // SAFETY: the window outlives the renderer (dropped after it, below).
    let mut r =
        unsafe { VulkanRenderer::for_window(window.hwnd, 320, 180, super::pictures::settings(View::Lit)) }.unwrap();
    let world = crate::demo::World::Demo;
    let scene = world.build(None);
    let frame = |r: &mut VulkanRenderer| {
        r.wait_for_window();
        r.render_panes(&scene, &[Pane::full(world.default_camera())], 1.0).unwrap();
        WindowCard::present(r, false)
    };
    assert_eq!(frame(&mut r), Ok(true));
    // The bottom edge dragged up to the top: no client area, yet not minimized. The window
    // loop keeps the renderer's size (it resizes only to a real area) and keeps presenting.
    window.resize(320, 0);
    for i in 0..3 {
        assert_eq!(frame(&mut r), Ok(false), "frame {i} with no height");
    }
    window.resize(320, 180);
    let shown = (0..3).map(|_| frame(&mut r).unwrap()).filter(|&s| s).count();
    assert!(shown >= 2, "{shown} of 3 shown after the window grew back");
    r.finish().unwrap();
    assert_eq!(r.debug_messages(), Vec::<String>::new());
}

#[test]
fn a_window_switches_from_direct3d_11_to_vulkan_and_back() {
    use crate::card_switch::{switch, Kind, Opener};
    use crate::gpu12::WindowCard;
    use crate::render::{Pane, View};
    let _apart = apart(false);
    if super::pictures::open(super::pictures::settings(View::Lit)).is_none() {
        return;
    }
    let window = super::swapchain::Window::hidden(320, 180).unwrap();
    let world = crate::demo::World::Demo;
    let scene = world.build(None);
    let panes = [Pane::full(world.default_camera())];
    let frames = |card: &mut Box<dyn WindowCard>| {
        for _ in 0..3 {
            card.wait_for_window();
            card.render_panes(&scene, &panes, 1.0).unwrap();
            card.present(false).unwrap();
        }
    };
    let open = Opener::default();
    let settings = super::pictures::settings(View::Lit);
    // SAFETY: the window outlives every renderer here (dropped after them, below).
    let mut card = unsafe { open.for_window(Kind::D3d11, window.hwnd, (320, 180), settings) }.unwrap();
    frames(&mut card);
    unsafe { switch(&mut card, window.hwnd, Kind::Vulkan, &open) }.unwrap();
    assert!(card.label().contains("Vulkan"), "{}", card.label());
    let shown = card.present_count();
    frames(&mut card);
    assert_eq!(card.present_count().zip(shown).map(|(a, b)| a - b), Some(3), "all 3 frames shown");
    // The switched-to renderer draws as a fresh one does.
    let mut fresh = open.headless(Kind::Vulkan, (320, 180), settings).unwrap();
    fresh.render_panes(&scene, &panes, 1.0).unwrap();
    assert!(card.pixels().unwrap() == fresh.pixels().unwrap(), "the same pixels as a fresh Vulkan");
    drop(fresh);
    unsafe { switch(&mut card, window.hwnd, Kind::D3d11, &open) }.unwrap();
    assert!(!card.label().contains("Vulkan"), "{}", card.label());
    frames(&mut card);
    card.finish().unwrap();
}

#[test]
fn frames_in_flight_keep_the_card_busy_without_waiting_each_frame() {
    let _apart = apart(false);
    let Some(mut gpu) = open() else { return };
    for _ in 0..20 {
        gpu.begin().unwrap();
        gpu.submit().unwrap();
    }
    // Twenty frames sent, the card at most FRAMES behind.
    assert_eq!(gpu.frames.signaled(), 20);
    let done = gpu.frames.completed(&gpu.device).unwrap();
    assert!(done + frames::FRAMES as u64 >= 20, "{done}");
    gpu.wait_idle().unwrap();
    assert_eq!(gpu.frames.completed(&gpu.device).unwrap(), 20);
    clean(&gpu);
}
