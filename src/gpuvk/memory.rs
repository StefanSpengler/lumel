//! Device memory: few big blocks, cut into many pieces. Drivers cap the
//! number of `vkAllocateMemory` calls alive (4096 on many) and each one is
//! slow, so buffers and images take a piece of a block (first fit, freed
//! pieces merge with their neighbours). Blocks are per memory type and per
//! tiling (linear buffers and optimal images never share a block, which
//! sidesteps `bufferImageGranularity`). A piece bigger than half a block gets
//! memory of its own. Host-visible blocks are mapped once, for good.
//!
//! An empty block is freed at once, except the last one of its kind, kept
//! so that a resource made and dropped every frame doesn't allocate every
//! frame; so what is held stays bounded by what is in use plus one block per kind.

use crate::sys::vulkan::*;

/// Bytes per block of video memory, and of memory the processor sees.
const DEVICE_BLOCK: u64 = 64 << 20;
const HOST_BLOCK: u64 = 16 << 20;

/// What the memory is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usage {
    /// Only the card: video memory.
    Device,
    /// Written by the processor, read by the card (the upload ring, staging).
    Upload,
    /// Written by the card, read by the processor (pixels, query results).
    Readback,
}

/// A piece of memory: where it is, and its bytes when the processor can see them.
#[derive(Debug)]
pub struct Allocation {
    pub memory: Handle,
    pub offset: u64,
    pub size: u64,
    /// The mapped bytes at `offset`; null in video memory.
    pub mapped: *mut u8,
    /// The block it came from; `None`: memory of its own.
    block: Option<usize>,
}

// The mapped pointer belongs to the renderer's thread; the allocation only moves with it.
unsafe impl Send for Allocation {}

struct Block {
    memory: Handle,
    size: u64,
    type_index: u32,
    linear: bool,
    /// Free ranges (offset, size), sorted by offset, never touching.
    free: Vec<(u64, u64)>,
    mapped: *mut u8,
}

impl Block {
    fn used(&self) -> u64 {
        self.size - self.free.iter().map(|f| f.1).sum::<u64>()
    }

    /// First fit at `align`; the offset taken.
    fn take(&mut self, size: u64, align: u64) -> Option<u64> {
        let (i, start) = self.free.iter().enumerate().find_map(|(i, &(at, len))| {
            let start = at.next_multiple_of(align);
            (start + size <= at + len).then_some((i, start))
        })?;
        let (at, len) = self.free.remove(i);
        if start + size < at + len {
            self.free.insert(i, (start + size, at + len - start - size));
        }
        if start > at {
            self.free.insert(i, (at, start - at));
        }
        Some(start)
    }

    /// Gives a range back, merging it with free neighbours.
    fn give(&mut self, offset: u64, size: u64) {
        let i = self.free.partition_point(|f| f.0 < offset);
        debug_assert!(i == self.free.len() || offset + size <= self.free[i].0, "memory freed twice");
        self.free.insert(i, (offset, size));
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free.remove(i + 1).1;
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free.remove(i).1;
        }
    }
}

pub struct Allocator {
    types: PhysicalDeviceMemoryProperties,
    blocks: Vec<Option<Block>>,
    /// Memory of its own, alive.
    dedicated: usize,
    dedicated_bytes: u64,
    /// Pieces handed out and not given back.
    pieces: usize,
    /// Memory is made with device addresses (buffers that ray tracing reads need them).
    address: bool,
}

/// What the allocator holds now (a leak test reads it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUse {
    pub blocks: usize,
    pub block_bytes: u64,
    pub used_bytes: u64,
    pub dedicated: usize,
    pub dedicated_bytes: u64,
    pub pieces: usize,
}

impl Allocator {
    pub fn new(types: PhysicalDeviceMemoryProperties, address: bool) -> Allocator {
        Allocator { types, blocks: Vec::new(), dedicated: 0, dedicated_bytes: 0, pieces: 0, address }
    }

    /// The memory type for `usage` among `allowed` (a requirement's type bits): the first with
    /// every flag wanted, else the first with every flag needed.
    fn type_for(&self, allowed: u32, usage: Usage) -> Result<u32, String> {
        let (want, need) = match usage {
            Usage::Device => (MEMORY_DEVICE_LOCAL, MEMORY_DEVICE_LOCAL),
            Usage::Upload => (MEMORY_HOST_VISIBLE | MEMORY_HOST_COHERENT, MEMORY_HOST_VISIBLE | MEMORY_HOST_COHERENT),
            Usage::Readback => (
                MEMORY_HOST_VISIBLE | MEMORY_HOST_COHERENT | MEMORY_HOST_CACHED,
                MEMORY_HOST_VISIBLE | MEMORY_HOST_COHERENT,
            ),
        };
        let types = &self.types.types[..self.types.type_count as usize];
        let fits = |flags: u32| {
            (0..types.len()).find(|&i| allowed & (1 << i) != 0 && types[i].property_flags & flags == flags)
        };
        // Upload memory the processor writes into stays in system memory, as Direct3D 12's upload heap.
        let upload_plain = (usage == Usage::Upload)
            .then(|| {
                (0..types.len()).find(|&i| {
                    let f = types[i].property_flags;
                    allowed & (1 << i) != 0 && f & need == need && f & MEMORY_DEVICE_LOCAL == 0
                })
            })
            .flatten();
        upload_plain
            .or_else(|| fits(want))
            .or_else(|| fits(need))
            .map(|i| i as u32)
            .ok_or_else(|| format!("no memory type for {usage:?} among 0b{allowed:b}"))
    }

    /// A piece of memory that meets `req`.
    pub fn allocate(
        &mut self,
        device: &Device,
        req: MemoryRequirements,
        usage: Usage,
        linear: bool,
    ) -> Result<Allocation, String> {
        let type_index = self.type_for(req.type_bits, usage)?;
        let host = usage != Usage::Device;
        let block_size = if host { HOST_BLOCK } else { DEVICE_BLOCK };
        if req.size > block_size / 2 {
            let memory = device.allocate(req.size, type_index, self.address)?;
            let mapped = if host {
                device.map(memory).inspect_err(|_| device.destroy(Kind::Memory, memory))?
            } else {
                std::ptr::null_mut()
            };
            self.dedicated += 1;
            self.dedicated_bytes += req.size;
            self.pieces += 1;
            return Ok(Allocation { memory, offset: 0, size: req.size, mapped, block: None });
        }
        let align = req.alignment.max(1);
        for (i, slot) in self.blocks.iter_mut().enumerate() {
            let Some(b) = slot.as_mut().filter(|b| b.type_index == type_index && b.linear == linear) else { continue };
            if let Some(offset) = b.take(req.size, align) {
                self.pieces += 1;
                return Ok(piece(b, i, offset, req.size));
            }
        }
        let memory = device.allocate(block_size, type_index, self.address)?;
        let mapped = if host {
            device.map(memory).inspect_err(|_| device.destroy(Kind::Memory, memory))?
        } else {
            std::ptr::null_mut()
        };
        let mut b = Block { memory, size: block_size, type_index, linear, free: vec![(0, block_size)], mapped };
        let offset = b.take(req.size, align).expect("a fresh block fits half its size");
        let i = match self.blocks.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.blocks.push(None);
                self.blocks.len() - 1
            }
        };
        let a = piece(&b, i, offset, req.size);
        self.blocks[i] = Some(b);
        self.pieces += 1;
        Ok(a)
    }

    /// Gives a piece back (the card must be done with it: frames retire it until then).
    pub fn free(&mut self, device: &Device, a: Allocation) {
        self.pieces -= 1;
        let Some(i) = a.block else {
            self.dedicated -= 1;
            self.dedicated_bytes -= a.size;
            device.destroy(Kind::Memory, a.memory);
            return;
        };
        let b = self.blocks[i].as_mut().expect("a piece's block lives while the piece does");
        b.give(a.offset, a.size);
        if b.used() > 0 {
            return;
        }
        let (type_index, linear) = (b.type_index, b.linear);
        let same_kind =
            self.blocks.iter().flatten().filter(|o| o.type_index == type_index && o.linear == linear).count();
        if same_kind > 1 {
            let b = self.blocks[i].take().expect("checked above");
            device.destroy(Kind::Memory, b.memory);
        }
    }

    /// Frees every block (when the device goes; every piece must be back).
    pub fn release(&mut self, device: &Device) {
        debug_assert_eq!(self.pieces, 0, "pieces of memory still in use");
        for b in self.blocks.drain(..).flatten() {
            device.destroy(Kind::Memory, b.memory);
        }
    }

    pub fn usage(&self) -> MemoryUse {
        let blocks = self.blocks.iter().flatten();
        MemoryUse {
            blocks: blocks.clone().count(),
            block_bytes: blocks.clone().map(|b| b.size).sum(),
            used_bytes: blocks.map(Block::used).sum(),
            dedicated: self.dedicated,
            dedicated_bytes: self.dedicated_bytes,
            pieces: self.pieces,
        }
    }
}

fn piece(b: &Block, i: usize, offset: u64, size: u64) -> Allocation {
    // SAFETY: the offset is inside the mapped block.
    let mapped = if b.mapped.is_null() { b.mapped } else { unsafe { b.mapped.add(offset as usize) } };
    Allocation { memory: b.memory, offset, size, mapped, block: Some(i) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Block {
        Block {
            memory: 1,
            size: 1000,
            type_index: 0,
            linear: true,
            free: vec![(0, 1000)],
            mapped: std::ptr::null_mut(),
        }
    }

    #[test]
    fn pieces_fit_aligned_and_merge_back_into_one_range() {
        let mut b = block();
        let a = b.take(100, 1).unwrap();
        let c = b.take(10, 256).unwrap();
        let d = b.take(300, 64).unwrap();
        assert_eq!((a, c, d), (0, 256, 320));
        assert!(b.take(1000, 1).is_none());
        // Freed in a scrambled order, the block is one free range again.
        b.give(c, 10);
        b.give(a, 100);
        b.give(d, 300);
        assert_eq!(b.free, vec![(0, 1000)]);
        assert_eq!(b.used(), 0);
    }

    #[test]
    fn the_gap_before_an_aligned_piece_stays_usable() {
        let mut b = block();
        b.take(10, 1).unwrap();
        assert_eq!(b.take(10, 512).unwrap(), 512);
        // The 10..512 gap is still free and takes a small piece.
        assert_eq!(b.take(400, 1).unwrap(), 10);
    }
}
