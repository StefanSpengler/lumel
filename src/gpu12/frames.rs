//! Frames in flight and object lifetimes. The CPU records frame N+1 while
//! the card draws frame N: [`FRAMES`] command allocators take turns, and a
//! frame's allocator (and its part of the upload ring and descriptor ring)
//! is reused only after the fence says the card finished the frame that
//! last used it. One command list records everything; it is closed and
//! sent whenever the CPU needs the card's results (or a frame ends) and
//! reopened on the same allocator.
//!
//! Anything the card might still read is never released at once: it goes
//! on the retire list with the fence value of the work recorded so far, and
//! is dropped when the fence passes it. A removed device (driver reset)
//! answers every wait with an error naming the removed reason.

use crate::sys::com::Com;
use crate::sys::d3d12::*;

/// Frames the CPU may run ahead of the card.
pub const FRAMES: usize = 3;
/// Longest wait for the card; WARP on a slow PC can take seconds for one big frame.
const MAX_WAIT_MS: u32 = 60_000;

pub struct Frames {
    pub queue: Queue,
    fence: Fence,
    allocators: Vec<Allocator>,
    pub list: CommandList,
    /// The fence value each allocator's last work signals.
    done_at: [u64; FRAMES],
    /// The last value signaled.
    signaled: u64,
    /// Which allocator records now.
    pub slot: usize,
    open: bool,
    /// Objects the card may still use, and the value after which it doesn't.
    retired: Vec<(u64, Com)>,
}

impl Frames {
    pub fn new(device: &Device) -> Result<Frames, String> {
        let allocators = (0..FRAMES).map(|_| Allocator::new(device)).collect::<Result<Vec<_>, _>>()?;
        Ok(Frames {
            queue: Queue::new(device)?,
            fence: Fence::new(device)?,
            list: CommandList::new(device, &allocators[0])?,
            allocators,
            done_at: [0; FRAMES],
            signaled: 0,
            slot: 0,
            open: false,
            retired: Vec::new(),
        })
    }

    /// Starts a frame: sends what is still open, moves to the next
    /// allocator once the card is done with it, releases what retired, and opens the list.
    pub fn begin(&mut self, device: &Device) -> Result<(), String> {
        self.submit(device)?;
        self.slot = (self.slot + 1) % FRAMES;
        self.wait_for(device, self.done_at[self.slot])?;
        self.allocators[self.slot].reset()?;
        self.open(device)
    }

    /// Opens the list (on the current allocator) if it isn't.
    pub fn open(&mut self, device: &Device) -> Result<(), String> {
        if !self.open {
            device.check_alive()?;
            self.list.reset(&self.allocators[self.slot])?;
            self.open = true;
        }
        Ok(())
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Closes and sends the list, if open, and signals the fence after it.
    pub fn submit(&mut self, device: &Device) -> Result<(), String> {
        if self.open {
            self.open = false;
            self.list.close().map_err(|e| format!("{e} (device: 0x{:08X})", device.removed_reason() as u32))?;
            self.queue.execute(&self.list);
            self.signaled += 1;
            self.queue.signal(&self.fence, self.signaled)?;
            self.done_at[self.slot] = self.signaled;
        }
        self.release_finished();
        Ok(())
    }

    /// Sends everything and waits for the card to finish it.
    pub fn wait_idle(&mut self, device: &Device) -> Result<(), String> {
        self.submit(device)?;
        self.wait_for(device, self.signaled)?;
        self.release_finished();
        Ok(())
    }

    /// The fence value the work recorded so far will signal.
    pub fn pending_value(&self) -> u64 {
        self.signaled + 1
    }

    /// True once the card has finished the work up to `value`.
    pub fn finished(&self, value: u64) -> bool {
        self.fence.completed() >= value
    }

    /// Hands over an object the card may still read; dropped once it can't.
    pub fn retire(&mut self, object: Com) {
        self.retired.push((self.pending_value(), object));
    }

    /// Objects waiting to be released (a test checks it drains).
    pub fn retired(&self) -> usize {
        self.retired.len()
    }

    fn release_finished(&mut self) {
        let done = self.fence.completed();
        self.retired.retain(|(value, _)| *value > done);
    }

    /// Waits until the card has finished the work up to fence value `value`.
    pub fn wait_for(&self, device: &Device, value: u64) -> Result<(), String> {
        if !self.fence.wait(value, MAX_WAIT_MS)? {
            return Err("the graphics card stopped answering (no frame finished in 60 s)".into());
        }
        device.check_alive()
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // Nothing may be released while the card still reads it: wait (bounded) first.
        let _ = self.fence.wait(self.signaled, MAX_WAIT_MS);
    }
}
