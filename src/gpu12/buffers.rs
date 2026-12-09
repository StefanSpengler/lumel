//! Typed buffers in the card's memory that shaders read (a shader view)
//! and compute shaders write (a storage view): the object rows, the card
//! culling's lists, the spinners. Each lives in the state table (`states.rs`)
//! so passes declare how they use it; [`Typed::release`] retires it and
//! gives its views back, nothing freed while a frame might still read it.

use super::descriptors::Descriptors;
use super::frames::Frames;
use super::states::States;
use super::usage::ResourceId;
use crate::sys::d3d12::*;

pub struct Typed {
    pub id: ResourceId,
    /// Its shader view and storage view, as asked for.
    pub read: Option<CpuHandle>,
    pub write: Option<CpuHandle>,
    pub bytes: u64,
}

/// What a [`Typed`] buffer is: its element format and size, how many, and which views it gets.
#[derive(Clone, Copy)]
pub struct Shape {
    pub format: u32,
    pub element: u64,
    pub count: u64,
    pub read: bool,
    pub write: bool,
}

impl Typed {
    /// A buffer of `shape`, starting in `state`.
    pub fn new(
        device: &Device,
        (states, d): (&mut States, &mut Descriptors),
        shape: Shape,
        state: u32,
    ) -> Result<Typed, String> {
        let bytes = (shape.element * shape.count).max(16);
        let flags = if shape.write { RESOURCE_ALLOW_UNORDERED_ACCESS } else { 0 };
        let resource = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(bytes, flags), state, None)?;
        let count = shape.count.max(1) as u32;
        let read = match shape.read {
            true => {
                let at = d.views.take()?;
                device.shader_view(Some(&resource), &SrvDesc::buffer(shape.format, 0, count), at);
                Some(at)
            }
            false => None,
        };
        let write = match shape.write {
            true => {
                let at = d.views.take()?;
                let desc = UavDesc { format: shape.format, dimension: UAV_BUFFER, count, ..UavDesc::default() };
                device.unordered_view(Some(&resource), &desc, at);
                Some(at)
            }
            false => None,
        };
        Ok(Typed { id: states.add(resource, state), read, write, bytes })
    }

    /// Hands the buffer to the retire list and gives its views back.
    pub fn release(self, states: &mut States, d: &mut Descriptors, frames: &mut Frames) {
        for v in [self.read, self.write].into_iter().flatten() {
            d.views.give(v);
        }
        states.remove(self.id, frames);
    }
}
