//! Drawing into a window: a flip-model swap chain on the command queue,
//! made and paced as Direct3D 11's (`sys::dxgi::SwapChain`: two buffers,
//! at most one frame waiting, a handle to wait on before reading input, no
//! Alt+Enter exclusive mode). The frame still ends in the offscreen output
//! (so `pixels` and screenshots read it as headless); its last command, once
//! the UI and text are drawn over it (`close_frame`), copies the output into
//! the buffer the next present shows. A resize waits
//! for the card, lets go of the buffers, resizes them and the targets. A
//! switch of renderer (`card_switch`) attaches a headless one to the window
//! and releases the swap chain of the one it replaces.

use super::usage::Use;
use super::D3d12Renderer;
use crate::render::RenderSettings;
use crate::sys::d3d11::FORMAT_R8G8B8A8_UNORM;
use crate::sys::d3d12::*;
use crate::sys::dxgi::{SwapChain, STATUS_OCCLUDED};
use std::ffi::c_void;

/// `D3D12_RESOURCE_STATE_PRESENT` (the same as COMMON).
const STATE_PRESENT: u32 = 0;
const BUFFERS: u32 = 2;

pub struct Swap {
    chain: SwapChain,
    buffers: Vec<Resource>,
}

impl Swap {
    fn buffers(chain: &SwapChain) -> Result<Vec<Resource>, String> {
        (0..BUFFERS).map(|i| chain.buffer(i, &IID_RESOURCE).map(Resource)).collect()
    }
}

impl D3d12Renderer {
    /// A renderer that draws into the window `hwnd`.
    ///
    /// # Safety
    /// `hwnd` must stay open as long as the renderer.
    pub unsafe fn for_window(
        hwnd: *mut c_void,
        width: usize,
        height: usize,
        settings: RenderSettings,
        software: bool,
    ) -> Result<Self, String> {
        let mut r = Self::headless(width, height, settings, software)?;
        unsafe { r.attach_window(hwnd)? };
        Ok(r)
    }

    /// Draws into the window `hwnd` from now on, at the renderer's size (one
    /// made headless and switched to: `card_switch`). The window must have no
    /// other swap chain: a window holds one flip-model swap chain at a time.
    ///
    /// # Safety
    /// `hwnd` must stay open until [`Self::release_window`] or the renderer drops.
    pub unsafe fn attach_window(&mut self, hwnd: *mut c_void) -> Result<(), String> {
        let size = (self.targets().width, self.targets().height);
        let (factory, queue) = (&self.device.factory, &self.frames.queue.0);
        let chain = unsafe { SwapChain::for_queue(factory, queue, hwnd, size, FORMAT_R8G8B8A8_UNORM)? };
        let buffers = Swap::buffers(&chain)?;
        self.swap = Some(Swap { chain, buffers });
        Ok(())
    }

    /// Waits for the card, then lets go of the window's swap chain and its
    /// buffers; frames stay in the offscreen output.
    pub fn release_window(&mut self) -> Result<(), String> {
        if self.swap.is_some() {
            self.frames.wait_idle(&self.device)?;
            self.swap = None;
        }
        Ok(())
    }

    /// Records the output's copy into the buffer the next present shows (a frame's last command).
    pub(super) fn copy_to_window(&mut self) -> Result<(), String> {
        let Some(swap) = &self.swap else { return Ok(()) };
        let back = &swap.buffers[swap.chain.current_buffer()? as usize % swap.buffers.len()];
        let output = self.targets().output.id;
        self.states.need(&self.frames.list, &[(output, Use::CopySource)]);
        let list = &self.frames.list;
        list.barriers(&[super::meshes::transition(back, STATE_PRESENT, STATE_COPY_DEST)]);
        list.copy_texture(&CopyLocation::level(back, 0), &CopyLocation::level(self.states.get(output), 0));
        list.barriers(&[super::meshes::transition(back, STATE_COPY_DEST, STATE_PRESENT)]);
        Ok(())
    }

    /// Waits (at most 100 ms) until the window can take another frame.
    pub fn wait_for_window(&self) {
        if let Some(swap) = &self.swap {
            swap.chain.wait(100);
        }
    }

    /// Shows the frame; `vsync` waits for the monitor. `Ok(false)` when the
    /// window can't be seen. Offscreen: nothing to do.
    pub fn present(&mut self, vsync: bool) -> Result<bool, String> {
        // The frame ends here: the UI and text drawn over it are in, then its copy into the window.
        self.close_frame()?;
        let Some(swap) = &self.swap else { return Ok(true) };
        match swap.chain.present(vsync as u32, 0) {
            STATUS_OCCLUDED => Ok(false),
            hr if hr < 0 => Err(format!(
                "the graphics card stopped drawing (error 0x{:08X}, reason 0x{:08X})",
                hr as u32,
                self.device.removed_reason() as u32
            )),
            _ => Ok(true),
        }
    }

    /// How many frames the window has presented.
    pub fn present_count(&self) -> Option<u32> {
        self.swap.as_ref().and_then(|s| s.chain.present_count())
    }

    /// The window's newest shown frame: its present number and when (`sys::win32::qpc_now`).
    pub fn last_shown(&self) -> Option<(u32, i64)> {
        self.swap.as_ref().and_then(|s| s.chain.last_shown())
    }

    /// The window's buffers at the new size (the card finished with the old ones first).
    pub(super) fn resize_window(&mut self, (w, h): (u32, u32)) -> Result<(), String> {
        let Some(swap) = self.swap.as_mut() else { return Ok(()) };
        self.frames.wait_idle(&self.device)?;
        swap.buffers.clear();
        swap.chain.resize(w, h)?;
        swap.buffers = Swap::buffers(&swap.chain)?;
        Ok(())
    }
}
