//! Every resource the renderer made, its current state on the card, and
//! the barriers a pass's declaration ([`usage`](super::usage)) needs: each
//! [`Use`] maps to one Direct3D 12 state, a declaration's changes go out in
//! one `ResourceBarrier` call, and storage used twice in a row gets a UAV
//! barrier (one dispatch must finish writing before the next reads).
//!
//! A resource leaves the table through [`States::remove`], which hands it
//! to the frames' retire list: it is released once the card has finished
//! every frame that could still use it, never before.

use super::frames::Frames;
use super::usage::{ResourceId, Use};
use crate::sys::d3d12::*;

/// The Direct3D 12 state a use needs.
pub fn state_of(usage: Use) -> u32 {
    match usage {
        Use::ShaderRead => STATE_PIXEL_SHADER_RESOURCE | STATE_NON_PIXEL_SHADER_RESOURCE,
        // Only the stage that reads: a target also readable by other stages may be unpacked first.
        Use::PixelRead => STATE_PIXEL_SHADER_RESOURCE,
        Use::ColorTarget => STATE_RENDER_TARGET,
        Use::DepthWrite => STATE_DEPTH_WRITE,
        Use::DepthRead => STATE_DEPTH_READ | STATE_PIXEL_SHADER_RESOURCE,
        Use::Storage => STATE_UNORDERED_ACCESS,
        Use::CopySource => STATE_COPY_SOURCE,
        Use::CopyTarget => STATE_COPY_DEST,
        Use::Present => STATE_PRESENT,
        Use::AccelStructure => STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        Use::Vertices => STATE_VERTEX_AND_CONSTANT_BUFFER,
        Use::Indirect => STATE_INDIRECT_ARGUMENT,
    }
}

/// Barriers one declaration can need at most (more go out in several calls).
const BATCH: usize = 16;

#[derive(Default)]
pub struct States {
    /// By [`ResourceId`]: the resource and its state, `None` for a free slot.
    items: Vec<Option<(Resource, u32)>>,
    free: Vec<u32>,
}

impl States {
    /// Takes `resource`, now in `state`, into the table.
    pub fn add(&mut self, resource: Resource, state: u32) -> ResourceId {
        match self.free.pop() {
            Some(i) => {
                self.items[i as usize] = Some((resource, state));
                ResourceId(i)
            }
            None => {
                self.items.push(Some((resource, state)));
                ResourceId(self.items.len() as u32 - 1)
            }
        }
    }

    pub fn get(&self, id: ResourceId) -> &Resource {
        &self.items[id.0 as usize].as_ref().expect("a live resource").0
    }

    /// Takes the resource out; it is released once the card is past this frame.
    pub fn remove(&mut self, id: ResourceId, frames: &mut Frames) {
        if let Some((r, _)) = self.items[id.0 as usize].take() {
            frames.retire(r.0);
            self.free.push(id.0);
        }
    }

    /// How many resources are alive (a test watches it stay flat).
    pub fn live(&self) -> usize {
        self.items.iter().filter(|i| i.is_some()).count()
    }

    /// Records the barriers that put every resource of `accesses` in the state its use needs.
    pub fn need(&mut self, list: &CommandList, accesses: &[(ResourceId, Use)]) {
        let mut batch =
            [Barrier { kind: 0, flags: 0, resource: std::ptr::null_mut(), subresource: 0, before: 0, after: 0 }; BATCH];
        let mut n = 0;
        for &(id, usage) in accesses {
            let (resource, state) = self.items[id.0 as usize].as_mut().expect("a live resource");
            let wanted = state_of(usage);
            let barrier = if *state == wanted && usage == Use::Storage {
                Barrier { kind: BARRIER_UAV, flags: 0, resource: resource.raw(), subresource: 0, before: 0, after: 0 }
            } else if *state == wanted {
                continue;
            } else {
                let b = Barrier {
                    kind: BARRIER_TRANSITION,
                    flags: 0,
                    resource: resource.raw(),
                    subresource: ALL_SUBRESOURCES,
                    before: *state,
                    after: wanted,
                };
                *state = wanted;
                b
            };
            if n == BATCH {
                list.barriers(&batch);
                n = 0;
            }
            batch[n] = barrier;
            n += 1;
        }
        list.barriers(&batch[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_and_writing_never_share_a_state() {
        use Use::*;
        let all = [
            ShaderRead,
            PixelRead,
            ColorTarget,
            DepthWrite,
            DepthRead,
            Storage,
            CopySource,
            CopyTarget,
            AccelStructure,
            Vertices,
            Indirect,
        ];
        // A write state is never combined with another one (the debug layer rejects that).
        for u in [ColorTarget, DepthWrite, Storage, CopyTarget] {
            assert_eq!(state_of(u).count_ones(), 1, "{u:?}");
        }
        // Different uses map to different states.
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(state_of(*a), state_of(*b), "{a:?} {b:?}");
            }
        }
    }
}
