//! How long each pass took on the graphics card, from GPU timestamps. The
//! GPU runs behind the CPU, so a frame's times are read a few frames later
//! (or waited for, in headless runs).

use crate::render::PassTimes;
use crate::sys::d3d11::*;

/// Timestamps per frame: start, after shadows, after the scene, after the sky, after post.
const MARKS: usize = 5;
/// Frames in flight before a set of queries is reused.
const RING: usize = 4;

struct Set {
    disjoint: Query,
    stamps: Vec<Query>,
    pending: bool,
}

pub struct Timer {
    sets: Vec<Set>,
    current: usize,
    /// The newest frame whose times have arrived.
    pub last: Option<PassTimes>,
}

impl Timer {
    pub fn new(device: &Device) -> Result<Self, String> {
        let mut sets = Vec::new();
        for _ in 0..RING {
            let stamps = (0..MARKS).map(|_| device.query(QUERY_TIMESTAMP)).collect::<Result<_, _>>()?;
            sets.push(Set { disjoint: device.query(QUERY_TIMESTAMP_DISJOINT)?, stamps, pending: false });
        }
        Ok(Timer { sets, current: 0, last: None })
    }

    /// Starts timing a frame, after collecting the oldest frame's times if they're in.
    pub fn begin(&mut self, ctx: &Context) {
        self.current = (self.current + 1) % RING;
        self.collect(ctx, self.current, false);
        let set = &self.sets[self.current];
        ctx.begin(&set.disjoint);
        ctx.end(&set.stamps[0]);
    }

    /// Marks the end of pass `index` (1 = shadows, 2 = scene, 3 = sky, 4 = post).
    pub fn mark(&self, ctx: &Context, index: usize) {
        ctx.end(&self.sets[self.current].stamps[index]);
    }

    pub fn end(&mut self, ctx: &Context) {
        let set = &mut self.sets[self.current];
        ctx.end(&set.disjoint);
        set.pending = true;
    }

    /// Waits for the frame just ended and makes its times `last`.
    pub fn wait(&mut self, ctx: &Context) {
        self.collect(ctx, self.current, true);
    }

    fn collect(&mut self, ctx: &Context, index: usize, wait: bool) {
        let set = &mut self.sets[index];
        if !set.pending {
            return;
        }
        let disjoint: TimestampDisjoint = loop {
            match ctx.query_data(&set.disjoint) {
                Some(d) => break d,
                None if wait => std::thread::yield_now(),
                None => return,
            }
        };
        let mut ticks = [0u64; MARKS];
        for (tick, stamp) in ticks.iter_mut().zip(&set.stamps) {
            *tick = loop {
                match ctx.query_data::<u64>(stamp) {
                    Some(t) => break t,
                    None => std::thread::yield_now(),
                }
            };
        }
        set.pending = false;
        if disjoint.disjoint != 0 || disjoint.frequency == 0 {
            return; // the clock jumped (power state change): no trustworthy times
        }
        let ms = |a: usize, b: usize| (ticks[b].saturating_sub(ticks[a])) as f64 * 1000.0 / disjoint.frequency as f64;
        self.last =
            Some(PassTimes { shadow: ms(0, 1) as f32, geometry: 0.0, pixels: ms(1, 3) as f32, post: ms(3, 4) as f32 });
    }
}
