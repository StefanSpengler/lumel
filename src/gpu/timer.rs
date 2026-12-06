//! How long each pass took on the graphics card, from GPU timestamps. The
//! GPU runs behind the CPU, so a frame's times are read a few frames later
//! (or waited for, in headless runs). Every frame's times are kept: the
//! newest in `last`, and a running total for averages.

use crate::render::PassTimes;
use crate::sys::d3d11::*;
use std::time::{Duration, Instant};

/// Timestamps per frame: start, after shadows, after the scene, after the sky, after post.
const MARKS: usize = 5;
/// Frames in flight before a set of queries is reused. When the CPU gets this
/// far ahead, it waits for the oldest set instead of throwing its times away.
const RING: usize = 8;
/// Longest wait for a frame's times; past this the card is taken to be stuck.
/// A removed device answers with an error long before this, so it only has to
/// outlast a slow frame: WARP on a 2-core PC takes seconds for a large picture.
const MAX_WAIT: Duration = Duration::from_secs(60);
const STUCK: &str = "the graphics card stopped answering (no frame finished in 60 s)";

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
    /// Sum and count of every frame's times since [`Timer::take_average`].
    total: PassTimes,
    count: usize,
}

impl Timer {
    pub fn new(device: &Device) -> Result<Self, String> {
        let mut sets = Vec::new();
        for _ in 0..RING {
            let stamps = (0..MARKS).map(|_| device.query(QUERY_TIMESTAMP)).collect::<Result<_, _>>()?;
            sets.push(Set { disjoint: device.query(QUERY_TIMESTAMP_DISJOINT)?, stamps, pending: false });
        }
        Ok(Timer { sets, current: 0, last: None, total: PassTimes::default(), count: 0 })
    }

    /// Starts timing a frame. Collects whatever older frames have finished,
    /// and waits for the set about to be reused if it hasn't.
    pub fn begin(&mut self, ctx: &Context) -> Result<(), String> {
        self.collect_ready(ctx)?;
        self.current = (self.current + 1) % RING;
        self.collect(ctx, self.current, true)?;
        let set = &self.sets[self.current];
        ctx.begin(&set.disjoint);
        ctx.end(&set.stamps[0]);
        Ok(())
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

    /// Waits for every frame still in flight, oldest first.
    pub fn wait(&mut self, ctx: &Context) -> Result<(), String> {
        for i in 1..=RING {
            self.collect(ctx, (self.current + i) % RING, true)?;
        }
        Ok(())
    }

    /// The average times of every frame collected since the last call.
    pub fn take_average(&mut self) -> Option<PassTimes> {
        let average = (self.count > 0).then(|| self.total.divided(self.count as f32));
        (self.total, self.count) = (PassTimes::default(), 0);
        average
    }

    /// Collects the frames that have finished, oldest first, without waiting.
    fn collect_ready(&mut self, ctx: &Context) -> Result<(), String> {
        for i in 1..=RING {
            if !self.collect(ctx, (self.current + i) % RING, false)? {
                break; // later frames can't be done before this one
            }
        }
        Ok(())
    }

    /// Reads set `index` if it holds a frame. Returns false only if the frame
    /// isn't finished and `wait` is off.
    fn collect(&mut self, ctx: &Context, index: usize, wait: bool) -> Result<bool, String> {
        let set = &mut self.sets[index];
        if !set.pending {
            return Ok(true);
        }
        let started = Instant::now();
        let answer = |query: &Query, wait: bool| -> Result<Option<u64>, String> {
            loop {
                // Flush only when waiting: a quick look every frame must not push work out early.
                if let Some(t) = ctx.query_data::<u64>(query, wait)? {
                    return Ok(Some(t));
                }
                if !wait {
                    return Ok(None);
                }
                if started.elapsed() > MAX_WAIT {
                    return Err(STUCK.into());
                }
                std::thread::yield_now();
            }
        };
        // The last stamp is written last, so once it is in, all are.
        if answer(&set.stamps[MARKS - 1], wait)?.is_none() {
            return Ok(false);
        }
        let mut ticks = [0u64; MARKS];
        for (tick, stamp) in ticks.iter_mut().zip(&set.stamps) {
            *tick = answer(stamp, true)?.unwrap_or(0);
        }
        let disjoint: TimestampDisjoint = loop {
            match ctx.query_data(&set.disjoint, true)? {
                Some(d) => break d,
                None if started.elapsed() > MAX_WAIT => return Err(STUCK.into()),
                None => std::thread::yield_now(),
            }
        };
        set.pending = false;
        if disjoint.disjoint != 0 || disjoint.frequency == 0 {
            return Ok(true); // the clock jumped (power state change): no trustworthy times
        }
        let ms = |a: usize, b: usize| (ticks[b].saturating_sub(ticks[a])) as f64 * 1000.0 / disjoint.frequency as f64;
        let times =
            PassTimes { shadow: ms(0, 1) as f32, geometry: 0.0, pixels: ms(1, 3) as f32, post: ms(3, 4) as f32 };
        self.last = Some(times);
        self.total += times;
        self.count += 1;
        Ok(true)
    }
}
