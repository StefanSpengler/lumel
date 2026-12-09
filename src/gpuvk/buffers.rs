//! Typed buffers in video memory that shaders read and compute shaders
//! write (the object rows, the card culling's lists, the spinners), as
//! `gpu12/buffers.rs`: each in the state table so passes declare how they
//! use it, with one typed view that serves reading and writing.

use super::context::Gpu;
use super::memory::Usage;
use super::states::States;
use crate::gpu12::usage::ResourceId;
use crate::sys::vulkan::*;

#[derive(Clone, Copy)]
pub struct Typed {
    pub id: ResourceId,
    pub view: Handle,
    pub bytes: u64,
}

/// What a [`Typed`] buffer is: its element format and size, how many, and whether shaders write it.
#[derive(Clone, Copy)]
pub struct Shape {
    pub format: u32,
    pub element: u64,
    pub count: u64,
    pub write: bool,
    /// Also read as vertices and indirect draw arguments (the culled lists).
    pub draws: bool,
}

impl Typed {
    pub fn new(gpu: &mut Gpu, states: &mut States, shape: Shape) -> Result<Typed, String> {
        let bytes = (shape.element * shape.count).max(16);
        let mut usage = BUFFER_UNIFORM_TEXEL | BUFFER_TRANSFER_DST | BUFFER_TRANSFER_SRC;
        if shape.write {
            usage |= BUFFER_STORAGE_TEXEL;
        }
        if shape.draws {
            usage |= BUFFER_VERTEX | BUFFER_INDIRECT;
        }
        let buffer = gpu.buffer(bytes, usage, Usage::Device)?;
        let view = match gpu.device.buffer_view(buffer.handle, shape.format, 0, shape.element * shape.count.max(1)) {
            Ok(v) => v,
            Err(e) => {
                gpu.free_buffer(buffer);
                return Err(e);
            }
        };
        let id = states.add_buffer(buffer);
        states.own(id, Kind::BufferView, view);
        Ok(Typed { id, view, bytes })
    }

    /// Retires the buffer and its view.
    pub fn release(self, states: &mut States, gpu: &mut Gpu) {
        states.remove(self.id, gpu);
    }
}
