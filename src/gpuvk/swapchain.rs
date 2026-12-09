//! Presenting to a window: a Win32 surface (`VK_KHR_win32_surface`) and a
//! swap chain on it, the renderer's output blitted into each image (the
//! blit converts RGBA to whatever order the surface wants). One acquire
//! semaphore per frame in flight (reused only once its frame is done) and
//! one "copied" semaphore per image, which the present waits on. A size
//! change or an out-of-date answer waits for the device, destroys the old
//! chain and its semaphores, and makes a new one, so nothing of ours piles
//! up across resizes. (NVIDIA's driver 576.02 still keeps about 30 KB of
//! process memory per chain made, measured over 1,500 remakes; it never
//! shows in a 50-round leak cycle's 8 MB slack, and a window is remade only
//! when its size changes.)
//!
//! [`Window`] is a hidden window of its own class for headless checks; the
//! engine's own window can hand its handle to [`Swapchain::new`] the same way.

use super::context::Gpu;
use super::frames::FRAMES;
use super::VulkanRenderer;
use crate::gpu12::usage::Use;
use crate::sys::vulkan::*;
use crate::sys::win32::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetModuleHandleW, Hwnd, RegisterClassExW, SetWindowPos, WndClassExW,
};
use std::ffi::c_void;

/// `VK_ERROR_OUT_OF_DATE_KHR` and `VK_SUBOPTIMAL_KHR`: the chain no longer fits its window.
const OUT_OF_DATE: i32 = -1_000_001_004;
const SUBOPTIMAL: i32 = 1_000_001_003;
const WS_POPUP: u32 = 0x8000_0000;
/// `SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE`: only the size changes; a hidden window stays hidden.
const SIZE_ONLY: u32 = 0x2 | 0x4 | 0x10;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A window that is never shown, to present into without touching the screen.
pub struct Window {
    pub hwnd: Hwnd,
    pub instance: *mut c_void,
}

impl Window {
    pub fn hidden(width: u32, height: u32) -> Result<Window, String> {
        let class = wide("LumelVulkanSurface");
        // SAFETY: plain Win32 calls with valid strings; registering twice fails harmlessly.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WndClassExW {
                size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                wnd_proc: DefWindowProcW,
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: std::ptr::null_mut(),
                background: std::ptr::null_mut(),
                menu_name: std::ptr::null(),
                class_name: class.as_ptr(),
                icon_small: std::ptr::null_mut(),
            };
            RegisterClassExW(&wc);
            let title = wide("Lumel Vulkan");
            let (w, h) = (width as i32, height as i32);
            let null = std::ptr::null_mut();
            let hwnd =
                CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_POPUP, 0, 0, w, h, null, null, instance, null);
            if hwnd.is_null() {
                return Err("CreateWindowExW failed".into());
            }
            Ok(Window { hwnd, instance })
        }
    }

    /// Changes the client size (the window stays hidden).
    pub fn resize(&self, width: u32, height: u32) {
        // SAFETY: a live window of ours.
        unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, width as i32, height as i32, SIZE_ONLY) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a window this thread made.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

pub struct Swapchain {
    surface: Handle,
    chain: Handle,
    images: Vec<Handle>,
    /// One per image: the blit into it is done (the present waits on it).
    copied: Vec<Handle>,
    /// One per frame in flight: the image is free to write (the blit waits on it).
    acquired: [Handle; FRAMES],
    pub format: u32,
    pub size: (u32, u32),
    /// Chains made so far (a test counts them).
    pub made: u32,
    hwnd: Hwnd,
    /// Presents wait for the monitor (FIFO); off, they don't (IMMEDIATE or MAILBOX).
    pub vsync: bool,
}

impl Swapchain {
    /// A swap chain on `window` (an `HWND` and its module), sized to it.
    pub fn new(gpu: &mut Gpu, (instance, hwnd): (*mut c_void, Hwnd)) -> Result<Swapchain, String> {
        if !gpu.can_present() {
            return Err("this Vulkan device can't present (no VK_KHR_swapchain or surface extensions)".into());
        }
        let surface = gpu.instance.create_surface(instance, hwnd)?;
        let mut s = Swapchain {
            surface,
            chain: NULL,
            images: Vec::new(),
            copied: Vec::new(),
            acquired: [NULL; FRAMES],
            format: 0,
            size: (0, 0),
            made: 0,
            hwnd,
            vsync: true,
        };
        let made = (|| {
            let fns = gpu.instance.surface.as_ref().expect("checked by can_present");
            let mut ok = FALSE;
            // SAFETY: a live surface and the device's family.
            check(
                unsafe {
                    (fns.vkGetPhysicalDeviceSurfaceSupportKHR)(gpu.device.physical, gpu.family, surface, &mut ok)
                },
                "vkGetPhysicalDeviceSurfaceSupportKHR",
            )?;
            if ok == FALSE {
                return Err("the graphics queue can't present to this window".to_string());
            }
            for a in &mut s.acquired {
                *a = gpu.device.semaphore(None)?;
            }
            s.create(gpu)
        })();
        match made {
            Ok(()) => Ok(s),
            Err(e) => {
                s.release(gpu);
                Err(e)
            }
        }
    }

    /// With vsync, FIFO (every device has it); without, IMMEDIATE, else MAILBOX, else FIFO.
    fn mode(&self, gpu: &Gpu) -> Result<u32, String> {
        if self.vsync {
            return Ok(PRESENT_FIFO);
        }
        let fns = gpu.instance.surface.as_ref().expect("checked by new");
        let pd = gpu.device.physical;
        // SAFETY: the count-then-fill protocol on a live surface.
        let modes =
            enumerate(0u32, |n, p| unsafe { (fns.vkGetPhysicalDeviceSurfacePresentModesKHR)(pd, self.surface, n, p) })?;
        Ok([PRESENT_IMMEDIATE, PRESENT_MAILBOX].into_iter().find(|m| modes.contains(m)).unwrap_or(PRESENT_FIFO))
    }

    /// True while the window is minimized or has no client area (its bottom edge dragged up
    /// to the top): nothing to present to.
    pub fn hidden(&self) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        let mut area = crate::sys::win32::Rect::default();
        // SAFETY: plain queries; a destroyed window answers false.
        unsafe {
            crate::sys::win32::IsIconic(self.hwnd) != 0
                || (crate::sys::win32::GetClientRect(self.hwnd, &mut area) != 0
                    && (area.right <= area.left || area.bottom <= area.top))
        }
    }

    /// Makes the chain for the window's size now (the old one goes first).
    fn create(&mut self, gpu: &mut Gpu) -> Result<(), String> {
        let fns = gpu.instance.surface.as_ref().expect("checked by new");
        let pd = gpu.device.physical;
        let mut caps = SurfaceCapabilities::default();
        // SAFETY: a live surface.
        check(
            unsafe { (fns.vkGetPhysicalDeviceSurfaceCapabilitiesKHR)(pd, self.surface, &mut caps) },
            "vkGetPhysicalDeviceSurfaceCapabilitiesKHR",
        )?;
        let formats = enumerate(SurfaceFormat::default(), |n, p| unsafe {
            (fns.vkGetPhysicalDeviceSurfaceFormatsKHR)(pd, self.surface, n, p)
        })?;
        // Plain 8-bit colour, as the output holds it (already display-encoded by the tone map).
        let unorm = [FORMAT_B8G8R8A8_UNORM, FORMAT_R8G8B8A8_UNORM];
        let format = (formats.iter())
            .find(|f| unorm.contains(&f.format) && f.color_space == COLOR_SPACE_SRGB)
            .or(formats.first())
            .copied()
            .ok_or("the surface offers no formats")?;
        let extent = match caps.current_extent.width {
            u32::MAX => Extent2d { width: self.size.0.max(1), height: self.size.1.max(1) },
            _ => caps.current_extent,
        };
        if extent.width == 0 || extent.height == 0 {
            // No area: nothing to make now. The old chain (if any) stays until the window
            // grows; presents skip a window with no area (`hidden`).
            return Ok(());
        }
        // The old chain goes first and isn't handed over as `oldSwapchain`: the queue is idle
        // anyway, and NVIDIA's driver (576.02) keeps one kernel handle for good per chain made
        // from an old one (measured: +503 handles over 500 remakes, none this way).
        self.drop_chain(gpu);
        let count = if caps.max_image_count == 0 {
            caps.min_image_count + 1
        } else {
            (caps.min_image_count + 1).min(caps.max_image_count)
        };
        let info = SwapchainCreateInfo {
            s_type: ST_SWAPCHAIN_CREATE_INFO,
            next: std::ptr::null(),
            flags: 0,
            surface: self.surface,
            min_image_count: count,
            format: format.format,
            color_space: format.color_space,
            extent,
            array_layers: 1,
            usage: IMAGE_TRANSFER_DST | IMAGE_COLOR_ATTACHMENT,
            sharing_mode: 0,
            family_count: 0,
            families: std::ptr::null(),
            transform: caps.current_transform,
            composite_alpha: COMPOSITE_OPAQUE,
            present_mode: self.mode(gpu)?,
            clipped: TRUE,
            old_swapchain: NULL,
        };
        let d = &gpu.device;
        let sc = d.swapchain.as_ref().expect("checked by can_present");
        // SAFETY: a valid info.
        let chain = d.create(Kind::Swapchain, "vkCreateSwapchainKHR", |h| unsafe {
            (sc.vkCreateSwapchainKHR)(d.handle, &info, std::ptr::null(), h)
        })?;
        self.chain = chain;
        let d = &gpu.device;
        let sc = d.swapchain.as_ref().expect("checked by can_present");
        // SAFETY: the count-then-fill protocol on a live chain.
        self.images = enumerate(NULL, |n, p| unsafe { (sc.vkGetSwapchainImagesKHR)(d.handle, chain, n, p) })?;
        for _ in 0..self.images.len() {
            let s = gpu.device.semaphore(None)?;
            self.copied.push(s);
        }
        (self.format, self.size, self.made) = (format.format, (extent.width, extent.height), self.made + 1);
        Ok(())
    }

    /// Destroys the chain and its per-image semaphores (the queue must be idle).
    fn drop_chain(&mut self, gpu: &Gpu) {
        for s in self.copied.drain(..) {
            gpu.device.destroy(Kind::Semaphore, s);
        }
        self.images.clear();
        gpu.device.destroy(Kind::Swapchain, std::mem::replace(&mut self.chain, NULL));
    }

    /// Makes the chain again for the window's size now (after a resize or an out-of-date answer).
    pub fn recreate(&mut self, gpu: &mut Gpu) -> Result<(), String> {
        gpu.wait_idle()?;
        // Presents in flight count too: the whole device goes idle before the old chain goes.
        gpu.device.wait_idle()?;
        self.create(gpu)
    }

    /// Destroys everything (waits for the device).
    pub fn release(mut self, gpu: &mut Gpu) {
        let _ = gpu.wait_idle();
        let _ = gpu.device.wait_idle();
        self.drop_chain(gpu);
        for s in self.acquired {
            gpu.device.destroy(Kind::Semaphore, s);
        }
        gpu.instance.destroy_surface(self.surface);
    }
}

impl VulkanRenderer {
    /// A renderer that draws into window `hwnd`, its pictures `width` x `height`.
    ///
    /// # Safety
    /// `hwnd` is a live window that outlives the renderer.
    pub unsafe fn for_window(
        hwnd: Hwnd,
        width: usize,
        height: usize,
        settings: crate::render::RenderSettings,
    ) -> Result<Self, String> {
        let mut r = VulkanRenderer::headless(width.max(1), height.max(1), settings)?;
        unsafe { r.attach_window(hwnd)? };
        Ok(r)
    }

    /// Draws into window `hwnd` from now on (`card_switch`), letting go of any window first.
    ///
    /// # Safety
    /// `hwnd` must stay open until [`VulkanRenderer::release_window`] or the renderer drops.
    pub unsafe fn attach_window(&mut self, hwnd: Hwnd) -> Result<(), String> {
        self.release_window()?;
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        self.window = Some(Swapchain::new(&mut self.gpu, (instance, hwnd))?);
        Ok(())
    }

    /// Lets go of the window's swap chain and surface at once, the card done with them.
    pub fn release_window(&mut self) -> Result<(), String> {
        if let Some(chain) = self.window.take() {
            chain.release(&mut self.gpu); // waits for the device first
        }
        Ok(())
    }

    /// Waits until the card is at most one frame behind, so input is read as late as possible.
    pub fn wait_for_window(&self) {
        let behind = self.gpu.frames.signaled().saturating_sub(1);
        let _ = self.gpu.frames.wait_for(&self.gpu.device, behind);
    }

    /// Shows the frame in the window; `vsync` waits for the monitor. `Ok(false)` when the
    /// window can't be seen (minimized or no area) or its chain was just made again. Offscreen: nothing to do.
    pub fn present(&mut self, vsync: bool) -> Result<bool, String> {
        let Some(mut chain) = self.window.take() else { return Ok(true) };
        let shown = (|| {
            if chain.hidden() {
                return Ok(false);
            }
            if chain.vsync != vsync {
                chain.vsync = vsync;
                chain.recreate(&mut self.gpu)?;
            }
            self.present_to(&mut chain)
        })();
        self.window = Some(chain);
        self.presents += matches!(shown, Ok(true)) as u32;
        shown
    }

    /// Frames shown in the window so far.
    pub fn present_count(&self) -> Option<u32> {
        self.window.as_ref().map(|_| self.presents)
    }

    /// When the newest frame was shown: not known on Vulkan yet (no present timing).
    pub fn last_shown(&self) -> Option<(u32, i64)> {
        None
    }

    /// The window's chain made again at its size now (after the window changed size).
    pub(super) fn resize_window(&mut self) -> Result<(), String> {
        match self.window.as_mut() {
            Some(chain) if !chain.hidden() => chain.recreate(&mut self.gpu),
            _ => Ok(()),
        }
    }

    /// Shows the last frame's output in `chain`'s window, stretched to it. False when the
    /// chain was out of date and made again (nothing shown this time).
    pub fn present_to(&mut self, chain: &mut Swapchain) -> Result<bool, String> {
        self.end_rendering();
        if chain.chain == NULL {
            // Made while the window had no area: make it now, show from the next frame.
            chain.recreate(&mut self.gpu)?;
            return Ok(false);
        }
        let slot = self.gpu.frames.slot;
        let acquired = chain.acquired[slot];
        let sc = self.gpu.device.swapchain.as_ref().ok_or("no swap chain on this device")?;
        let mut index = 0;
        // SAFETY: a live chain; the slot's semaphore is unsignaled (its last frame is done).
        let r = unsafe {
            (sc.vkAcquireNextImageKHR)(self.gpu.device.handle, chain.chain, u64::MAX, acquired, NULL, &mut index)
        };
        if r == OUT_OF_DATE {
            chain.recreate(&mut self.gpu)?;
            return Ok(false);
        }
        if r != SUBOPTIMAL {
            check(r, "vkAcquireNextImageKHR")?;
        }
        let image = chain.images[index as usize];
        let output = self.targets_ref().output;
        let (w, h) = (self.targets_ref().width, self.targets_ref().height);
        self.need(&[(output.id, Use::CopySource)])?;
        let cmd = self.cmd()?;
        let to_copy = ImageMemoryBarrier2::new(
            image,
            ASPECT_COLOR,
            (LAYOUT_UNDEFINED, LAYOUT_TRANSFER_DST),
            (STAGE2_TRANSFER, ACCESS2_NONE),
            (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE),
        );
        self.gpu.barrier(&[], &[to_copy])?;
        let layer = ImageSubresourceLayers { aspect: ASPECT_COLOR, mip: 0, base_layer: 0, layer_count: 1 };
        let blit = ImageBlit {
            src: layer,
            src_corners: [[0, 0, 0], [w as i32, h as i32, 1]],
            dst: layer,
            dst_corners: [[0, 0, 0], [chain.size.0 as i32, chain.size.1 as i32, 1]],
        };
        let source = self.states.image(output.id).handle;
        // SAFETY: the output is a copy source and the image a copy target (barriers above).
        unsafe {
            (self.gpu.device.fns.vkCmdBlitImage)(
                cmd,
                source,
                LAYOUT_TRANSFER_SRC,
                image,
                LAYOUT_TRANSFER_DST,
                1,
                &blit,
                FILTER_LINEAR,
            )
        };
        let to_present = ImageMemoryBarrier2::new(
            image,
            ASPECT_COLOR,
            (LAYOUT_TRANSFER_DST, LAYOUT_PRESENT_SRC),
            (STAGE2_TRANSFER, ACCESS2_TRANSFER_WRITE),
            (STAGE2_NONE, ACCESS2_NONE),
        );
        self.gpu.barrier(&[], &[to_present])?;
        let copied = chain.copied[index as usize];
        let gpu = &mut self.gpu;
        gpu.frames.submit(&gpu.device, &mut gpu.memory, &[(acquired, STAGE2_TRANSFER)], &[copied])?;
        let present = PresentInfo {
            s_type: ST_PRESENT_INFO,
            next: std::ptr::null(),
            wait_count: 1,
            waits: &copied,
            swapchain_count: 1,
            swapchains: &chain.chain,
            image_indices: &index,
            results: std::ptr::null_mut(),
        };
        let sc = gpu.device.swapchain.as_ref().expect("checked above");
        // SAFETY: the image was acquired and its blit waits on `copied`.
        let r = unsafe { (sc.vkQueuePresentKHR)(gpu.queue, &present) };
        if r == OUT_OF_DATE || r == SUBOPTIMAL {
            chain.recreate(gpu)?;
            return Ok(r == SUBOPTIMAL);
        }
        check(r, "vkQueuePresentKHR")?;
        Ok(true)
    }
}
