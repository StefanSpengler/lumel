//! The direct command queue (`ID3D12CommandQueue`), fences (`ID3D12Fence`)
//! and command allocators (`ID3D12CommandAllocator`), slots from `d3d12.h`.

use super::*;
use crate::sys::audio_thread::Event;
use crate::sys::com::{alone, check, create, Com, HResult};
use crate::sys::win32::WaitForSingleObjectEx;
use std::ffi::c_void;
use std::mem::ManuallyDrop;

/// The queue command lists run on, in order. Made and let go of [`alone`]
/// (why: there), so no resource is made or let go of meanwhile.
pub struct Queue(pub ManuallyDrop<Com>);

impl Queue {
    /// A direct queue (draws, compute and copies) at normal priority.
    pub fn new(device: &Device) -> Result<Queue, String> {
        let desc = [LIST_DIRECT, 0, 0, 0];
        alone(|| {
            create("CreateCommandQueue", |out| unsafe {
                com_call!(
                    device.com,
                    8,
                    fn(*const u32, *const Guid, *mut *mut c_void) -> HResult,
                    desc.as_ptr(),
                    &IID_QUEUE,
                    out
                )
            })
        })
        .map(|com| Queue(ManuallyDrop::new(com)))
    }

    pub fn execute(&self, list: &CommandList) {
        let lists = [list.0.as_raw()];
        unsafe { com_call!(self.0, 10, fn(u32, *const *mut c_void) -> (), 1, lists.as_ptr()) }
    }

    /// Sets `fence` to `value` once everything sent before has finished.
    pub fn signal(&self, fence: &Fence, value: u64) -> Result<(), String> {
        check(unsafe { com_call!(self.0, 14, fn(*mut c_void, u64) -> HResult, fence.com.as_raw(), value) }, "Signal")
    }

    /// Timestamp ticks per second.
    pub fn timestamp_frequency(&self) -> u64 {
        let mut f = 0u64;
        unsafe { com_call!(self.0, 16, fn(*mut u64) -> HResult, &mut f) };
        f
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // SAFETY: taken once, here, and never touched again.
        unsafe { ManuallyDrop::take(&mut self.0) }.release_alone();
    }
}

/// A counter the card sets as it finishes work, and an event to wait on it.
pub struct Fence {
    pub com: Com,
    event: Event,
}

impl Fence {
    pub fn new(device: &Device) -> Result<Fence, String> {
        let com = create("CreateFence", |out| unsafe {
            com_call!(device.com, 36, fn(u64, u32, *const Guid, *mut *mut c_void) -> HResult, 0, 0, &IID_FENCE, out)
        })?;
        Ok(Fence { com, event: Event::new()? })
    }

    /// The highest value the card has reached (`u64::MAX` once the device is removed).
    pub fn completed(&self) -> u64 {
        unsafe { com_call!(self.com, 8, fn() -> u64) }
    }

    /// Waits until the fence reaches `value`, at most `ms` milliseconds. False on a timeout.
    pub fn wait(&self, value: u64, ms: u32) -> Result<bool, String> {
        if self.completed() >= value {
            return Ok(true);
        }
        check(
            unsafe { com_call!(self.com, 9, fn(u64, *mut c_void) -> HResult, value, self.event.raw()) },
            "SetEventOnCompletion",
        )?;
        const WAIT_OBJECT_0: u32 = 0;
        let r = unsafe { WaitForSingleObjectEx(self.event.raw(), ms, 0) };
        Ok(r == WAIT_OBJECT_0 || self.completed() >= value)
    }
}

/// The memory a command list's commands are recorded into; reset once the card is done with them.
pub struct Allocator(pub Com);

impl Allocator {
    pub fn new(device: &Device) -> Result<Allocator, String> {
        create("CreateCommandAllocator", |out| unsafe {
            com_call!(
                device.com,
                9,
                fn(u32, *const Guid, *mut *mut c_void) -> HResult,
                LIST_DIRECT,
                &IID_ALLOCATOR,
                out
            )
        })
        .map(Allocator)
    }

    pub fn reset(&self) -> Result<(), String> {
        check(unsafe { com_call!(self.0, 8, fn() -> HResult) }, "ID3D12CommandAllocator::Reset")
    }
}
