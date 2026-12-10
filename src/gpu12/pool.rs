//! Mesh memory on the card: a few big buffers in video memory, each cut into
//! ranges, so a new mesh makes no Direct3D object at all. A committed resource
//! costs about 0.35 ms to make on an RTX 3060 Ti (a heap of its own each time:
//! D3D12MA's notes name the heap as the expensive part); a range of a buffer
//! that exists costs a few compares. Placed resources would still be one object
//! per buffer, each on a 64 KB boundary (a 1 KB mesh would hold 64), so ranges of
//! one buffer win ("sub-allocating buffers" in D3D12MA's notes).
//!
//! Ranges are taken first fit, and a range given back merges with its free
//! neighbours (as `gpuvk/memory.rs` cuts blocks). It is free only once the card
//! is past every frame that could read it: given back with the fence value of
//! the work recorded so far, as `frames.rs` retires objects. A new block holds
//! at least what the sync still needs and as much as the blocks held together
//! (so their count grows with the log of the bytes), up to [`BLOCK_MOST`]. An
//! empty block is released, except one, kept so that a scene switched out and
//! back, or a mesh made and dropped, doesn't make a block each time.
//!
//! Every block of a pool is in one state: a sync moves them all at once (a
//! barrier per block, not per mesh).

use super::frames::Frames;
use crate::sys::d3d12::*;

/// Ranges start on this many bytes (vertices, indices and ray tracing inputs need 4).
pub const ALIGN: u64 = 256;
/// The smallest and the biggest block made (a bigger piece gets a block its size).
const BLOCK_LEAST: u64 = 4 << 20;
const BLOCK_MOST: u64 = 64 << 20;

/// A range of one block: where its bytes are on the card, and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub address: u64,
    pub bytes: u64,
    block: usize,
    offset: u64,
}

/// The bytes a range of `bytes` holds in its block.
pub fn slot(bytes: u64) -> u64 {
    bytes.max(1).next_multiple_of(ALIGN)
}

/// Free ranges of one block (offset, size), sorted by offset, never touching.
#[derive(Debug, PartialEq)]
struct Free(Vec<(u64, u64)>);

impl Free {
    /// First fit; the offset taken.
    fn take(&mut self, size: u64) -> Option<u64> {
        let i = self.0.iter().position(|&(_, len)| len >= size)?;
        let (at, len) = self.0[i];
        if len == size {
            self.0.remove(i);
        } else {
            self.0[i] = (at + size, len - size);
        }
        Some(at)
    }

    /// Gives a range back, merging it with free neighbours.
    fn give(&mut self, offset: u64, size: u64) {
        let free = &mut self.0;
        let i = free.partition_point(|f| f.0 < offset);
        debug_assert!(i == free.len() || offset + size <= free[i].0, "a range given back twice");
        free.insert(i, (offset, size));
        if i + 1 < free.len() && free[i].0 + free[i].1 == free[i + 1].0 {
            free[i].1 += free.remove(i + 1).1;
        }
        if i > 0 && free[i - 1].0 + free[i - 1].1 == free[i].0 {
            free[i - 1].1 += free.remove(i).1;
        }
    }
}

struct Block {
    resource: Resource,
    size: u64,
    free: Free,
    /// The state the whole buffer is in.
    state: u32,
}

impl Block {
    fn empty(&self) -> bool {
        self.free.0 == [(0, self.size)]
    }
}

#[derive(Default)]
pub struct Pool {
    blocks: Vec<Option<Block>>,
    /// Ranges given back, each with the fence value after which the card no longer reads it.
    given: Vec<(u64, Range)>,
}

impl Pool {
    /// A range of `bytes`. `need` is what the whole sync still takes: a new block holds at least that.
    pub fn take(&mut self, device: &Device, bytes: u64, need: u64) -> Result<Range, String> {
        let size = slot(bytes);
        let found = self.blocks.iter_mut().enumerate().find_map(|(i, b)| Some((i, b.as_mut()?.free.take(size)?)));
        let (block, offset) = match found {
            Some(at) => at,
            None => {
                let held: u64 = self.blocks.iter().flatten().map(|b| b.size).sum();
                let made = need.max(held).clamp(BLOCK_LEAST, BLOCK_MOST).max(size);
                // Buffers start in the common state whatever is asked; said so, the states stay true.
                let resource = device.resource(HEAP_DEFAULT, &ResourceDesc::buffer(made, 0), STATE_COMMON, None)?;
                let mut free = Free(vec![(0, made)]);
                let offset = free.take(size).expect("a new block holds the piece");
                let fresh = Some(Block { resource, size: made, free, state: STATE_COMMON });
                let i = match self.blocks.iter().position(Option::is_none) {
                    Some(i) => {
                        self.blocks[i] = fresh;
                        i
                    }
                    None => {
                        self.blocks.push(fresh);
                        self.blocks.len() - 1
                    }
                };
                (i, offset)
            }
        };
        let address = self.blocks[block].as_ref().expect("taken from it").resource.address() + offset;
        Ok(Range { address, bytes, block, offset })
    }

    /// Hands a range back; free once the card is past the work recorded so far.
    pub fn give(&mut self, frames: &Frames, range: Range) {
        self.given.push((frames.pending_value(), range));
    }

    /// Frees the ranges the card is done with, and releases empty blocks but one.
    pub fn reclaim(&mut self, frames: &mut Frames) {
        // Given in the order of their fence values: the done ones come first.
        let done = self.given.iter().take_while(|(value, _)| frames.finished(*value)).count();
        for (_, r) in self.given.drain(..done) {
            let block = self.blocks[r.block].as_mut().expect("a block with ranges out stays");
            block.free.give(r.offset, slot(r.bytes));
        }
        let mut kept = false;
        for b in &mut self.blocks {
            if b.as_ref().is_some_and(Block::empty) && std::mem::replace(&mut kept, true) {
                frames.retire(b.take().expect("checked above").resource.0);
            }
        }
    }

    /// The buffer a range is in, and where in it.
    pub fn at(&self, r: &Range) -> (&Resource, u64) {
        (&self.blocks[r.block].as_ref().expect("a block with ranges out stays").resource, r.offset)
    }

    /// Moves every block to `state`, adding the barriers to `barriers`.
    pub fn to(&mut self, state: u32, barriers: &mut Vec<Barrier>) {
        for b in self.blocks.iter_mut().flatten().filter(|b| b.state != state) {
            barriers.push(super::meshes::transition(&b.resource, b.state, state));
            b.state = state;
        }
    }

    /// Blocks held (a leak test checks they stop growing).
    pub fn blocks(&self) -> usize {
        self.blocks.iter().flatten().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_taken_first_fit_and_merge_when_given_back() {
        let mut free = Free(vec![(0, 4096)]);
        let a = free.take(1024).unwrap();
        let b = free.take(512).unwrap();
        let c = free.take(256).unwrap();
        assert_eq!((a, b, c), (0, 1024, 1536));
        free.give(b, 512);
        // The hole fits a smaller piece, first fit: before the rest of the block.
        assert_eq!(free.take(256), Some(1024));
        assert_eq!(free.0, vec![(1280, 256), (1792, 2304)]);
        free.give(a, 1024);
        free.give(1024, 256);
        free.give(c, 256);
        assert_eq!(free.0, vec![(0, 4096)], "every range back makes the block whole again");
        assert_eq!(free.take(8192), None, "a piece bigger than the block doesn't fit");
    }

    #[test]
    fn a_range_holds_whole_aligned_slots() {
        assert_eq!(slot(1), ALIGN);
        assert_eq!(slot(ALIGN), ALIGN);
        assert_eq!(slot(ALIGN + 1), 2 * ALIGN);
        assert_eq!(slot(0), ALIGN, "an empty piece still has an address of its own");
    }
}
