//! The upload ring: one buffer in upload memory, mapped once for good, that
//! every per-frame write goes through (constants, instances, light lists,
//! sprites). Each frame in flight owns a part of it; a frame's part is
//! written again only after the card finished that frame (`frames.rs`), so
//! nothing is ever renamed or waited on. The card reads the bytes where
//! they are (constants as root views, instances as vertex buffers, lists
//! through views made on the ring).
//!
//! A frame that needs more than its part makes the ring twice as big, once:
//! the old buffer is retired (released when the card is past it) and the
//! frame starts its writes over in the new one. After the first frames
//! nothing is allocated.

use super::frames::{Frames, FRAMES};
use crate::sys::d3d12::*;

/// Bytes per frame to start with: small, so a scene of any size grows the ring in its first
/// frames and every test that draws one goes through the growing path too.
const START: u64 = 64 << 10;
/// Constant buffers start on 256-byte boundaries.
pub const CONSTANT_ALIGN: u64 = 256;

pub struct Ring {
    buffer: Resource,
    data: *mut u8,
    /// Where the buffer starts on the card.
    base: u64,
    /// Bytes per frame.
    part: u64,
    /// The next free byte in the current frame's part, from its start.
    head: u64,
    slot: usize,
    /// Bumped whenever the buffer changes (views made on it must be made again).
    pub generation: u64,
}

/// Bytes written into the ring: where they are for the CPU and the card.
#[derive(Clone, Copy)]
pub struct Written {
    pub address: u64,
    /// From the start of the ring's buffer (for views).
    pub offset: u64,
    pub bytes: u64,
}

impl Ring {
    pub fn new(device: &Device) -> Result<Ring, String> {
        Self::with_part(device, START)
    }

    fn with_part(device: &Device, part: u64) -> Result<Ring, String> {
        let buffer =
            device.resource(HEAP_UPLOAD, &ResourceDesc::buffer(part * FRAMES as u64, 0), STATE_GENERIC_READ, None)?;
        let data = buffer.map(false)?;
        Ok(Ring { base: buffer.address(), buffer, data, part, head: 0, slot: 0, generation: 0 })
    }

    /// The buffer (for views on it).
    pub fn buffer(&self) -> &Resource {
        &self.buffer
    }

    /// Starts frame slot `slot`'s writes (the card is done with that part).
    pub fn begin(&mut self, slot: usize) {
        (self.slot, self.head) = (slot, 0);
    }

    /// True when `bytes` fit in what this frame's part has left: written there, they don't grow the ring.
    pub fn fits(&self, bytes: u64) -> bool {
        self.head.next_multiple_of(16) + bytes <= self.part
    }

    /// Room for `bytes` at `align`, growing the ring if this frame's part is full.
    fn room(&mut self, device: &Device, frames: &mut Frames, bytes: u64, align: u64) -> Result<u64, String> {
        let start = self.head.next_multiple_of(align);
        if start + bytes <= self.part {
            self.head = start + bytes;
            return Ok(self.slot as u64 * self.part + start);
        }
        // Grow: everything already written stays valid in the old buffer until it retires.
        let part = (self.part * 2).max((bytes + align).next_power_of_two());
        let fresh = Ring::with_part(device, part)?;
        let old = std::mem::replace(self, Ring { slot: self.slot, generation: self.generation + 1, ..fresh });
        frames.retire(old.buffer.0.clone());
        self.room(device, frames, bytes, align)
    }

    /// Copies `bytes` into the ring at `align` and says where they went.
    pub fn write(&mut self, device: &Device, frames: &mut Frames, bytes: &[u8], align: u64) -> Result<Written, String> {
        let offset = self.room(device, frames, bytes.len() as u64, align)?;
        // SAFETY: `room` reserved `bytes.len()` bytes at `offset` inside the mapped buffer.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.data.add(offset as usize), bytes.len()) };
        Ok(Written { address: self.base + offset, offset, bytes: bytes.len() as u64 })
    }

    /// Room for `count` values of `T` to be written in place by `fill`.
    pub fn write_with<T: Copy>(
        &mut self,
        device: &Device,
        frames: &mut Frames,
        count: usize,
        fill: impl FnOnce(&mut [T]),
    ) -> Result<Written, String> {
        let bytes = (count * std::mem::size_of::<T>()) as u64;
        let offset = self.room(device, frames, bytes.max(1), 16)?;
        // SAFETY: the reserved bytes are inside the mapped buffer, 16-byte aligned, and only this frame writes them.
        let out = unsafe { std::slice::from_raw_parts_mut(self.data.add(offset as usize).cast::<T>(), count) };
        fill(out);
        Ok(Written { address: self.base + offset, offset, bytes })
    }

    /// Writes one constant buffer's value.
    pub fn constants<T: Copy>(&mut self, device: &Device, frames: &mut Frames, value: &T) -> Result<u64, String> {
        let bytes = unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>()) };
        Ok(self.write(device, frames, bytes, CONSTANT_ALIGN)?.address)
    }

    /// Bytes per frame (a test checks it stops growing).
    pub fn part(&self) -> u64 {
        self.part
    }
}

// The mapped pointer is only used by the thread that owns the renderer.
unsafe impl Send for Ring {}
