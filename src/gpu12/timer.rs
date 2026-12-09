//! How long each pass took on the card, from timestamps written into a
//! query heap and resolved into a readback buffer at the end of each frame,
//! as `gpu::timer` does on Direct3D 11 (the same marks: start, after
//! shadows, after the scene, after the sky, after post). A frame's times are
//! read once the fence says the card finished it.

use super::frames::Frames;
use crate::render::PassTimes;
use crate::sys::d3d12::*;

const MARKS: usize = 5;
/// Frames whose times can be waiting at once.
const RING: usize = 8;

/// Finished frames' whole times kept for [`Timer::take_done`], as `gpu::timer` keeps them.
const DONE_KEPT: usize = 64;

pub struct Timer {
    heap: QueryHeap,
    readback: Resource,
    frequency: u64,
    /// Per set: the fence value its frame signals, 0 when empty, and the frame's number.
    pending: [u64; RING],
    frame_of: [u64; RING],
    current: usize,
    pub last: Option<PassTimes>,
    total: PassTimes,
    count: usize,
    /// Frames begun so far: the newest one's number.
    pub begun: u64,
    /// Finished frames' (number, whole time in ms), oldest first.
    done: std::collections::VecDeque<(u64, f32)>,
}

impl Timer {
    pub fn new(device: &Device, frames: &Frames) -> Result<Timer, String> {
        let bytes = (RING * MARKS * 8) as u64;
        Ok(Timer {
            heap: device.query_heap(QUERY_HEAP_TIMESTAMP, (RING * MARKS) as u32)?,
            readback: device.resource(HEAP_READBACK, &ResourceDesc::buffer(bytes, 0), STATE_COPY_DEST, None)?,
            frequency: frames.queue.timestamp_frequency(),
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

    /// The fence value frame number `frame` signals, if its times are still waiting.
    pub fn fence_of(&self, frame: u64) -> Option<u64> {
        (0..RING).find(|&s| self.pending[s] != 0 && self.frame_of[s] == frame).map(|s| self.pending[s])
    }

    /// Each finished frame's whole time since the last call: (frame number, ms), oldest first.
    pub fn take_done(&mut self) -> Vec<(u64, f32)> {
        self.done.drain(..).collect()
    }

    /// Starts a frame's marks (reading every finished frame's times first).
    pub fn begin(&mut self, frames: &Frames) {
        self.collect(frames);
        self.current = (self.current + 1) % RING;
        if self.pending[self.current] != 0 {
            // The CPU ran RING frames ahead: that frame's times are dropped, not waited for.
            self.pending[self.current] = 0;
        }
        self.begun += 1;
        self.frame_of[self.current] = self.begun;
        self.mark(frames, 0);
    }

    /// Marks the end of pass `index` (1 shadows, 2 scene, 3 sky, 4 post).
    pub fn mark(&self, frames: &Frames, index: usize) {
        frames.list.end_query(&self.heap, QUERY_TIMESTAMP, (self.current * MARKS + index) as u32);
    }

    /// Ends the frame's marks: they are copied out when the frame's work runs.
    pub fn end(&mut self, frames: &Frames) {
        let first = (self.current * MARKS) as u32;
        frames.list.resolve_queries(&self.heap, QUERY_TIMESTAMP, first, MARKS as u32, &self.readback, first as u64 * 8);
        self.pending[self.current] = frames.pending_value();
    }

    /// Reads the times of every frame the card has finished.
    pub fn collect(&mut self, frames: &Frames) {
        let mut order: [usize; RING] = std::array::from_fn(|i| (self.current + 1 + i) % RING);
        order.sort_by_key(|&s| self.pending[s]);
        for s in order {
            if self.pending[s] == 0 {
                continue;
            }
            if !frames.finished(self.pending[s]) {
                break;
            }
            self.pending[s] = 0;
            let Ok(data) = self.readback.map(true) else { continue };
            let mut ticks = [0u64; MARKS];
            unsafe { std::ptr::copy_nonoverlapping(data.cast::<u64>().add(s * MARKS), ticks.as_mut_ptr(), MARKS) };
            self.readback.unmap();
            let ms =
                |a: usize, b: usize| ticks[b].saturating_sub(ticks[a]) as f64 * 1000.0 / self.frequency.max(1) as f64;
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
}
