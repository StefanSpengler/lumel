//! How long each pass took on the card, as `gpu12/timer.rs`: timestamps
//! written into a query pool (the same marks: start, after shadows, after
//! the scene, after the sky, after post), read once the timeline says the
//! card finished that frame. A frame's set of queries is reset on the card
//! right before it is written again.

use super::context::Gpu;
use crate::render::PassTimes;
use crate::sys::vulkan::*;

const MARKS: usize = 5;
/// Frames whose times can be waiting at once.
const RING: usize = 8;
const DONE_KEPT: usize = 64;

pub struct Timer {
    pool: Handle,
    /// Nanoseconds per tick.
    period: f64,
    /// Per set: the timeline value its frame signals, 0 when empty, and the frame's number.
    pending: [u64; RING],
    frame_of: [u64; RING],
    current: usize,
    pub last: Option<PassTimes>,
    total: PassTimes,
    count: usize,
    pub begun: u64,
    done: std::collections::VecDeque<(u64, f32)>,
}

impl Timer {
    pub fn new(gpu: &Gpu) -> Result<Timer, String> {
        Ok(Timer {
            pool: gpu.device.query_pool(QUERY_TIMESTAMP, (RING * MARKS) as u32)?,
            period: gpu.limits.timestamp_period as f64,
            pending: [0; RING],
            frame_of: [0; RING],
            current: 0,
            last: None,
            total: PassTimes::default(),
            count: 0,
            begun: 0,
            done: std::collections::VecDeque::with_capacity(DONE_KEPT),
        })
    }

    pub fn fence_of(&self, frame: u64) -> Option<u64> {
        (0..RING).find(|&s| self.pending[s] != 0 && self.frame_of[s] == frame).map(|s| self.pending[s])
    }

    pub fn take_done(&mut self) -> Vec<(u64, f32)> {
        self.done.drain(..).collect()
    }

    /// Starts a frame's marks (outside rendering; reads every finished frame's times first).
    pub fn begin(&mut self, gpu: &mut Gpu) -> Result<(), String> {
        self.collect(gpu);
        self.current = (self.current + 1) % RING;
        self.pending[self.current] = 0; // ran RING frames ahead: that frame's times are dropped
        self.begun += 1;
        self.frame_of[self.current] = self.begun;
        let cmd = gpu.cmd()?;
        // SAFETY: this set's queries, outside any rendering instance.
        unsafe { (gpu.device.fns.vkCmdResetQueryPool)(cmd, self.pool, (self.current * MARKS) as u32, MARKS as u32) };
        self.mark(gpu, 0)
    }

    /// Marks the end of pass `index` (1 shadows, 2 scene, 3 sky, 4 post).
    pub fn mark(&self, gpu: &mut Gpu, index: usize) -> Result<(), String> {
        let cmd = gpu.cmd()?;
        // SAFETY: a query reset this frame.
        unsafe {
            (gpu.device.fns.vkCmdWriteTimestamp2)(
                cmd,
                STAGE2_ALL_COMMANDS,
                self.pool,
                (self.current * MARKS + index) as u32,
            )
        };
        Ok(())
    }

    /// Ends the frame's marks: they are read once the frame's work is done.
    pub fn end(&mut self, gpu: &Gpu) {
        self.pending[self.current] = gpu.frames.pending_value();
    }

    /// Reads the times of every frame the card has finished.
    pub fn collect(&mut self, gpu: &Gpu) {
        let Ok(done) = gpu.frames.completed(&gpu.device) else { return };
        let mut order: [usize; RING] = std::array::from_fn(|i| (self.current + 1 + i) % RING);
        order.sort_by_key(|&s| self.pending[s]);
        for s in order {
            if self.pending[s] == 0 {
                continue;
            }
            if self.pending[s] > done {
                break;
            }
            self.pending[s] = 0;
            let Ok(Some(ticks)) = gpu.device.query_results(self.pool, (s * MARKS) as u32, MARKS as u32, false) else {
                continue;
            };
            let ms = |a: usize, b: usize| ticks[b].saturating_sub(ticks[a]) as f64 * self.period / 1e6;
            let times =
                PassTimes { shadow: ms(0, 1) as f32, geometry: 0.0, pixels: ms(1, 3) as f32, post: ms(3, 4) as f32 };
            self.last = Some(times);
            self.total += times;
            self.count += 1;
            if self.done.len() == DONE_KEPT {
                self.done.pop_front();
            }
            self.done.push_back((self.frame_of[s], ms(0, MARKS - 1) as f32));
        }
    }

    pub fn take_average(&mut self) -> Option<PassTimes> {
        let average = (self.count > 0).then(|| self.total.divided(self.count as f32));
        (self.total, self.count) = (PassTimes::default(), 0);
        average
    }

    pub fn release(&mut self, gpu: &mut Gpu) {
        gpu.retire(Kind::QueryPool, std::mem::replace(&mut self.pool, NULL));
    }
}
