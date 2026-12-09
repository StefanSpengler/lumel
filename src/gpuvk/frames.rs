//! Frames in flight and object lifetimes, as `gpu12/frames.rs` on
//! Direct3D 12. The processor records frame N+1 while the card draws frame
//! N: [`FRAMES`] command pools take turns, one command buffer each, and a
//! pool (with its frame's part of the upload ring and descriptor pool) is
//! reset only after one timeline semaphore says the card finished the frame
//! that last used it. A frame's buffer is ended and sent whenever the
//! processor needs the card's results (or the frame ends), and recording
//! goes on in a fresh buffer from the same pool.
//!
//! Nothing the card might still read is destroyed at once: it goes on the
//! retire list with the timeline value of the work recorded so far, and is
//! destroyed when the timeline passes it. A lost device answers every wait
//! with an error.

use super::memory::{Allocation, Allocator};
use crate::sys::vulkan::*;

/// Frames the processor may run ahead of the card.
pub const FRAMES: usize = 3;
/// Longest wait for the card.
const MAX_WAIT_NS: u64 = 60_000_000_000;
/// Command buffers one pool keeps at most.
const MAX_BUFFERS: usize = 16;

/// Something the card may still use, destroyed once it can't.
pub enum Retired {
    Object(Kind, Handle),
    Memory(Allocation),
}

pub struct Frames {
    queue: VkQueue,
    timeline: Handle,
    pools: [Handle; FRAMES],
    /// The command buffer recording now (from the current pool), when one is open.
    cmd: Option<VkCommandBuffer>,
    /// Each pool's buffers, kept and reused: a pool reset doesn't free them, so making a new
    /// one per submit would grow the pool for good.
    buffers: [Vec<VkCommandBuffer>; FRAMES],
    /// Buffers of the current pool used since its reset.
    used: usize,
    /// The timeline value each pool's last work signals.
    done_at: [u64; FRAMES],
    signaled: u64,
    pub slot: usize,
    retired: Vec<(u64, Retired)>,
}

impl Frames {
    pub fn new(device: &Device, queue: VkQueue, family: u32) -> Result<Frames, String> {
        let timeline = device.semaphore(Some(0))?;
        let mut pools = [NULL; FRAMES];
        for p in &mut pools {
            match device.command_pool(family, POOL_TRANSIENT) {
                Ok(pool) => *p = pool,
                Err(e) => {
                    pools.iter().for_each(|&p| device.destroy(Kind::CommandPool, p));
                    device.destroy(Kind::Semaphore, timeline);
                    return Err(e);
                }
            }
        }
        Ok(Frames {
            queue,
            timeline,
            pools,
            cmd: None,
            buffers: Default::default(),
            used: 0,
            done_at: [0; FRAMES],
            signaled: 0,
            slot: 0,
            retired: Vec::new(),
        })
    }

    /// Starts a frame: sends what is open, moves to the next pool once the card is done
    /// with it, destroys what retired, and opens a command buffer.
    pub fn begin(&mut self, device: &Device, memory: &mut Allocator) -> Result<VkCommandBuffer, String> {
        self.submit(device, memory, &[], &[])?;
        self.slot = (self.slot + 1) % FRAMES;
        self.wait_for(device, self.done_at[self.slot])?;
        self.release_finished(device, memory)?;
        // SAFETY: the card finished every buffer from this pool (waited above).
        check(
            unsafe { (device.fns.vkResetCommandPool)(device.handle, self.pools[self.slot], 0) },
            "vkResetCommandPool",
        )?;
        self.used = 0;
        self.open(device)
    }

    /// The open command buffer, opening one if none is.
    pub fn open(&mut self, device: &Device) -> Result<VkCommandBuffer, String> {
        if let Some(cmd) = self.cmd {
            return Ok(cmd);
        }
        if self.used == self.buffers[self.slot].len() {
            // The pool's buffers are all sent since its reset: wait for the card instead of
            // growing the pool past a bound (a frame sends a handful).
            if self.used >= MAX_BUFFERS {
                self.wait_for(device, self.signaled)?;
                check(
                    unsafe { (device.fns.vkResetCommandPool)(device.handle, self.pools[self.slot], 0) },
                    "vkResetCommandPool",
                )?;
                self.used = 0;
            } else {
                let cmd = device.command_buffer(self.pools[self.slot])?;
                self.buffers[self.slot].push(cmd);
            }
        }
        let cmd = self.buffers[self.slot][self.used];
        self.used += 1;
        let info = CommandBufferBeginInfo {
            s_type: ST_COMMAND_BUFFER_BEGIN_INFO,
            next: std::ptr::null(),
            flags: BEGIN_ONE_TIME_SUBMIT,
            inheritance: std::ptr::null(),
        };
        // SAFETY: a fresh buffer from a pool only this thread records into.
        check(unsafe { (device.fns.vkBeginCommandBuffer)(cmd, &info) }, "vkBeginCommandBuffer")?;
        self.cmd = Some(cmd);
        Ok(cmd)
    }

    /// The buffer recording now; panics when none is open (a bug in the caller).
    pub fn cmd(&self) -> VkCommandBuffer {
        self.cmd.expect("a command buffer is open")
    }

    pub fn is_open(&self) -> bool {
        self.cmd.is_some()
    }

    /// Ends and sends the open buffer, if any: after `waits` (binary semaphore, stage), then
    /// signaling the timeline and `signals` (binary semaphores, for a present).
    pub fn submit(
        &mut self,
        device: &Device,
        memory: &mut Allocator,
        waits: &[(Handle, u64)],
        signals: &[Handle],
    ) -> Result<(), String> {
        if let Some(cmd) = self.cmd.take() {
            // SAFETY: the buffer was begun by `open`.
            check(unsafe { (device.fns.vkEndCommandBuffer)(cmd) }, "vkEndCommandBuffer")?;
            self.signaled += 1;
            let wait: Vec<SemaphoreSubmitInfo> =
                waits.iter().map(|&(s, stage)| SemaphoreSubmitInfo::new(s, 0, stage)).collect();
            let mut signal = vec![SemaphoreSubmitInfo::new(self.timeline, self.signaled, STAGE2_ALL_COMMANDS)];
            signal.extend(signals.iter().map(|&s| SemaphoreSubmitInfo::new(s, 0, STAGE2_ALL_COMMANDS)));
            let buffer = CommandBufferSubmitInfo {
                s_type: ST_COMMAND_BUFFER_SUBMIT_INFO,
                next: std::ptr::null(),
                buffer: cmd,
                device_mask: 0,
            };
            let submit = SubmitInfo2 {
                s_type: ST_SUBMIT_INFO_2,
                next: std::ptr::null(),
                flags: 0,
                wait_count: wait.len() as u32,
                waits: wait.as_ptr(),
                buffer_count: 1,
                buffers: &buffer,
                signal_count: signal.len() as u32,
                signals: signal.as_ptr(),
            };
            // SAFETY: every pointer lives to the end of the call; the queue is only used from this thread.
            check(unsafe { (device.fns.vkQueueSubmit2)(self.queue, 1, &submit, NULL) }, "vkQueueSubmit2")?;
            self.done_at[self.slot] = self.signaled;
        }
        self.release_finished(device, memory)
    }

    /// Sends everything and waits for the card to finish it.
    pub fn wait_idle(&mut self, device: &Device, memory: &mut Allocator) -> Result<(), String> {
        self.submit(device, memory, &[], &[])?;
        self.wait_for(device, self.signaled)?;
        self.release_finished(device, memory)
    }

    /// The timeline value the work recorded so far will signal.
    pub fn pending_value(&self) -> u64 {
        self.signaled + 1
    }

    /// The last value sent.
    pub fn signaled(&self) -> u64 {
        self.signaled
    }

    pub fn completed(&self, device: &Device) -> Result<u64, String> {
        device.semaphore_value(self.timeline)
    }

    /// Hands over an object the card may still use; destroyed once it can't.
    pub fn retire(&mut self, object: Retired) {
        // With no buffer open, every use of it is in work already sent.
        let after = if self.cmd.is_some() { self.pending_value() } else { self.signaled };
        self.retired.push((after, object));
    }

    /// Objects waiting to be destroyed (a test checks it drains).
    pub fn retired(&self) -> usize {
        self.retired.len()
    }

    fn release_finished(&mut self, device: &Device, memory: &mut Allocator) -> Result<(), String> {
        let done = self.completed(device)?;
        let mut i = 0;
        while i < self.retired.len() {
            if self.retired[i].0 <= done {
                match self.retired.swap_remove(i).1 {
                    Retired::Object(kind, h) => device.destroy(kind, h),
                    Retired::Memory(a) => memory.free(device, a),
                }
            } else {
                i += 1;
            }
        }
        Ok(())
    }

    /// Waits until the card has finished the work up to timeline value `value`.
    ///
    /// The first 2 ms read the timeline in a loop, yielding: NVIDIA's `vkWaitSemaphores`
    /// (576.02) sleeps in scheduler ticks, which made a 0.3 ms frame take 8 ms in `bench`.
    /// (A clock read, never in drawing code: it only decides how to wait.)
    pub fn wait_for(&self, device: &Device, value: u64) -> Result<(), String> {
        let start = std::time::Instant::now();
        while start.elapsed().as_micros() < 2000 {
            if device.semaphore_value(self.timeline)? >= value {
                return Ok(());
            }
            std::thread::yield_now();
        }
        if !device.wait_semaphore(self.timeline, value, MAX_WAIT_NS)? {
            return Err("the graphics card stopped answering (no frame finished in 60 s)".into());
        }
        Ok(())
    }

    /// Waits for the card, then destroys everything: retired objects, pools, the timeline.
    pub fn release(&mut self, device: &Device, memory: &mut Allocator) {
        if let Some(cmd) = self.cmd.take() {
            // A buffer still recording is never sent: end it so its pool can go.
            unsafe { (device.fns.vkEndCommandBuffer)(cmd) };
        }
        let _ = self.wait_for(device, self.signaled);
        let _ = device.wait_idle();
        for (_, r) in self.retired.drain(..) {
            match r {
                Retired::Object(kind, h) => device.destroy(kind, h),
                Retired::Memory(a) => memory.free(device, a),
            }
        }
        for p in self.pools {
            device.destroy(Kind::CommandPool, p); // frees its buffers too
        }
        self.buffers = Default::default();
        device.destroy(Kind::Semaphore, self.timeline);
        self.pools = [NULL; FRAMES];
        self.timeline = NULL;
    }
}
