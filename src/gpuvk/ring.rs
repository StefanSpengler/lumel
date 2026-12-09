//! The upload ring, as `gpu12/ring.rs`: one buffer in memory the processor
//! writes and the card reads, mapped once for good, that every per-frame
//! write goes through (constants, instances, light lists, structure
//! instances). Each frame in flight owns a part of it; a frame's part is
//! written again only after the card finished that frame, so nothing is
//! renamed or waited on. The card reads the bytes where they are: constants
//! as uniform buffers at an offset, instances as vertex buffers, lists
//! through typed views.
//!
//! A frame that needs more than its part makes the ring twice as big, once:
//! the old buffer is retired and the frame's writes start over in the new
//! one. After the first frames nothing is allocated. The buffer ends with
//! [`SLACK`] spare bytes so a constant buffer's 64 KiB window starting at
//! any write stays inside it.

use super::context::{Buffer, Gpu};
use super::frames::FRAMES;
use super::memory::Usage;
use crate::sys::vulkan::*;

/// Bytes per frame to start with: small, so a scene of any size grows the ring in its first
/// frames and every test that draws one goes through the growing path too.
const START: u64 = 64 << 10;
/// Constant buffers start on 256-byte boundaries (every card's `minUniformBufferOffsetAlignment` or less).
pub const CONSTANT_ALIGN: u64 = 256;
/// The window a constant buffer binding sees (`maxUniformBufferRange` is at least this).
pub const CONSTANT_RANGE: u64 = 64 << 10;
const SLACK: u64 = CONSTANT_RANGE;
/// Everything the ring's bytes may be read as.
const USAGE: u32 = BUFFER_VERTEX
    | BUFFER_INDEX
    | BUFFER_UNIFORM
    | BUFFER_STORAGE
    | BUFFER_UNIFORM_TEXEL
    | BUFFER_STORAGE_TEXEL
    | BUFFER_INDIRECT
    | BUFFER_TRANSFER_SRC;

/// The usage, with structure build inputs (instances) where the device has ray tracing.
fn usage(gpu: &Gpu) -> u32 {
    USAGE | if gpu.ray_tracing { BUFFER_ACCELERATION_STRUCTURE_INPUT } else { 0 }
}

pub struct Ring {
    buffer: Option<Buffer>,
    /// Bytes per frame.
    part: u64,
    /// The next free byte in the current frame's part, from its start.
    head: u64,
    slot: usize,
    /// Bumped whenever the buffer changes (views and sets made on it must be made again).
    pub generation: u64,
}

/// Bytes written into the ring: where they are for the card.
#[derive(Clone, Copy, Debug)]
pub struct Written {
    pub buffer: Handle,
    pub offset: u64,
    pub bytes: u64,
    pub address: u64,
}

impl Ring {
    pub fn new(gpu: &mut Gpu) -> Result<Ring, String> {
        let buffer = gpu.buffer(START * FRAMES as u64 + SLACK, usage(gpu), Usage::Upload)?;
        Ok(Ring { buffer: Some(buffer), part: START, head: 0, slot: 0, generation: 0 })
    }

    fn buf(&self) -> &Buffer {
        self.buffer.as_ref().expect("the ring has a buffer until released")
    }

    /// The buffer's handle (for views and bindings on it).
    pub fn handle(&self) -> Handle {
        self.buf().handle
    }

    /// Starts frame slot `slot`'s writes (the card is done with that part).
    pub fn begin(&mut self, slot: usize) {
        (self.slot, self.head) = (slot, 0);
    }

    /// Room for `bytes` at `align`, growing the ring if this frame's part is full.
    fn room(&mut self, gpu: &mut Gpu, bytes: u64, align: u64) -> Result<u64, String> {
        let start = self.head.next_multiple_of(align);
        if start + bytes <= self.part {
            self.head = start + bytes;
            return Ok(self.slot as u64 * self.part + start);
        }
        // Grow: everything already written stays valid in the old buffer until it retires.
        let part = (self.part * 2).max((bytes + align).next_power_of_two());
        let fresh = gpu.buffer(part * FRAMES as u64 + SLACK, usage(gpu), Usage::Upload)?;
        if let Some(old) = self.buffer.replace(fresh) {
            gpu.retire_buffer(old);
        }
        (self.part, self.head, self.generation) = (part, 0, self.generation + 1);
        self.room(gpu, bytes, align)
    }

    /// Copies `bytes` into the ring at `align` and says where they went.
    pub fn write(&mut self, gpu: &mut Gpu, bytes: &[u8], align: u64) -> Result<Written, String> {
        self.write_with::<u8>(gpu, bytes.len(), align, |out| out.copy_from_slice(bytes))
    }

    /// Room for `count` values of `T` at `align` (at least 16), filled in place by `fill`.
    pub fn write_with<T: Copy>(
        &mut self,
        gpu: &mut Gpu,
        count: usize,
        align: u64,
        fill: impl FnOnce(&mut [T]),
    ) -> Result<Written, String> {
        let bytes = (count * std::mem::size_of::<T>()) as u64;
        let offset = self.room(gpu, bytes.max(1), align.max(16))?;
        let b = self.buf();
        // SAFETY: the reserved bytes are inside the mapped buffer, aligned, and only this frame writes them.
        let out = unsafe { std::slice::from_raw_parts_mut(b.mapped().add(offset as usize).cast::<T>(), count) };
        fill(out);
        Ok(Written { buffer: b.handle, offset, bytes, address: b.address + offset })
    }

    /// Writes one constant buffer's value.
    pub fn constants<T: Copy>(&mut self, gpu: &mut Gpu, value: &T) -> Result<Written, String> {
        self.write_with::<T>(gpu, 1, CONSTANT_ALIGN, |out| out[0] = *value)
    }

    /// Bytes per frame (a test checks it stops growing).
    pub fn part(&self) -> u64 {
        self.part
    }

    /// Hands the buffer back (the renderer is going).
    pub fn release(&mut self, gpu: &mut Gpu) {
        if let Some(b) = self.buffer.take() {
            gpu.retire_buffer(b);
        }
    }
}
