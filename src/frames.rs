//! Per-frame times: what each frame cost (the world's step, the processor's
//! drawing, the graphics card), the slowest 1% and the single worst frame
//! with what it was doing. `bench` and `play` print them (keys in
//! `json.rs`); `tests/frame_budget.rs` holds every scene to the budget.
//!
//! # The budget
//!
//! 120 fps is the floor: every frame under 8.33 ms, the slowest 1% and the
//! worst one too, not only the average. On the PC the engine is built on
//! (RTX 3060 Ti) the bar is 4.2 ms (`BUDGET_MS` in the gate), so a PC about
//! half as fast still makes 120. A frame is the world's step plus the processor's
//! drawing work, and the card's frame; the two overlap by one frame (the
//! window lets one frame wait), so a frame takes the longer of the two
//! ([`Parts::ms`]).
//!
//! # The card alone
//!
//! As the window runs, one frame waits on the card while the next is made,
//! so a frame's card time (`gpu_ms`) runs from its first command on the card
//! to its last: it can hold the card waiting for the processor to send the
//! rest, and another program's drawing squeezed into that wait. With
//! `--card-alone` the card finishes each frame before the next is made and
//! starts it with nothing else of the run waiting, so `gpu_ms` is close to
//! the card's own work on it (the driver may still send a heavy frame in
//! parts, which only adds time; the processor's times then hold less waiting for the
//! card, so the gate takes them only from runs as the window runs). A timed
//! run on the card also gives its card work the scheduling priority its
//! process has on the processor (`src/sys/card_priority.rs`). Hitches
//! planted for testing the gate only: `src/frames/hitch.rs`.
//!
//! # Memory
//!
//! Times go into a fixed histogram (0.01 ms steps to 100 ms, then 1 ms to 10 s), not
//! a list of samples: a run of any length stays the same size. Only the
//! worst frame is kept whole.
//!
//! # How to add a case to the budget check
//!
//! A scene in `scenes/` is checked as it is. A heavier case is a scene file
//! (a run file beside it, `NAME-run.txt`, is replayed too): put it in
//! `scenes/` and `tests/frame_budget.rs` picks it up.

#[cfg(windows)]
mod hitch;
mod run;

use crate::json::JsonLine;
#[cfg(windows)]
pub use hitch::plant;
#[cfg(windows)]
pub use run::card_times;
pub use run::{ms, RunFrames};

/// Histogram steps, and how many: 0.01 ms up to 100 ms; longer frames share the last one.
const STEP_MS: f64 = 0.01;
const FINE: usize = 10_000;
const STEPS: usize = FINE + 9_900;

fn bucket(ms: f64) -> usize {
    if ms < 100.0 {
        (ms.max(0.0) / STEP_MS) as usize
    } else {
        FINE + (ms - 100.0).min((STEPS - FINE - 1) as f64) as usize
    }
}

/// What one frame cost, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Parts {
    /// The world's step (none in a frame without one).
    pub step: f64,
    /// The processor's drawing work: culling, uploads, sending the draws (or drawing, on the CPU renderer).
    pub draw: f64,
    /// The card's frame, first timestamp to last (none on the CPU renderer).
    pub gpu: Option<f64>,
    /// The main thread's own processor time for step and draw: a frame far
    /// longer on the wall than this was pushed aside by other programs.
    pub busy: Option<f64>,
    /// The frame (re)started a world: a run's first frame, or a scene switch or restart.
    pub load: bool,
}

impl Parts {
    /// The frame's length: the processor's part and the card's overlap, so the longer one sets the pace.
    pub fn ms(&self) -> f64 {
        (self.step + self.draw).max(self.gpu.unwrap_or(0.0))
    }

    /// What the frame spent most of its time on: `load` (a world started),
    /// else `step`, `draw` or `gpu`.
    pub fn cause(&self) -> &'static str {
        let gpu = self.gpu.unwrap_or(0.0);
        if self.load {
            "load"
        } else if gpu > self.step + self.draw {
            "gpu"
        } else if self.step > self.draw {
            "step"
        } else {
            "draw"
        }
    }
}

/// Times in milliseconds, counted in fine steps then whole milliseconds up to 10 s (longer
/// ones share the last step), and the longest exactly: the same size
/// however many are added.
pub struct Histogram {
    counts: Vec<u32>,
    n: usize,
    max: f64,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram { counts: vec![0; STEPS], n: 0, max: 0.0 }
    }
}

impl Histogram {
    pub fn add(&mut self, ms: f64) {
        self.counts[bucket(ms)] += 1;
        self.n += 1;
        self.max = self.max.max(ms);
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn max(&self) -> f64 {
        self.max
    }

    /// The time that fraction `q` of them stay at or under (to the next
    /// bucket edge; never past the longest), `None` when empty.
    pub fn percentile(&self, q: f64) -> Option<f64> {
        let rank = ((q * self.n as f64).ceil() as usize).clamp(1, self.n.max(1));
        let mut seen = 0;
        for (i, &n) in self.counts.iter().enumerate() {
            seen += n as usize;
            if seen >= rank {
                // The last step holds every longer one: only the longest is known there.
                let upper = if i < FINE {
                    (i + 1) as f64 * STEP_MS
                } else if i + 1 == STEPS {
                    self.max
                } else {
                    101.0 + (i - FINE) as f64
                };
                return Some(upper.min(self.max));
            }
        }
        None
    }

    /// How many are longer than `ms` (to the bucket width).
    pub fn above(&self, ms: f64) -> usize {
        let from = bucket(ms) + 1;
        self.counts[from..].iter().map(|&n| n as usize).sum()
    }
}

/// Every frame's length as a histogram, plus the worst frame whole.
#[derive(Default)]
pub struct FrameTimes {
    lengths: Histogram,
    /// (frame number, what it cost).
    worst: Option<(usize, Parts)>,
    /// Every frame, only for `--times` (a run of a set length).
    each: Option<Vec<(usize, Parts)>>,
}

impl FrameTimes {
    /// Also keeps every frame, for [`FrameTimes::write`] (`--times FILE`).
    pub fn keeping(path: Option<&str>) -> Self {
        FrameTimes { each: path.map(|_| Vec::new()), ..Default::default() }
    }

    pub fn add(&mut self, frame: usize, parts: Parts) {
        let ms = parts.ms();
        self.lengths.add(ms);
        if self.worst.map_or(true, |(_, w)| ms > w.ms()) {
            self.worst = Some((frame, parts));
        }
        if let Some(each) = &mut self.each {
            each.push((frame, parts));
        }
    }

    /// Writes every kept frame to `path`, in frame order, one line each:
    /// `frame step_ms draw_ms gpu_ms busy_ms load` (`-` where unknown).
    pub fn write(&self, path: Option<&str>) -> Result<(), String> {
        let (Some(path), Some(each)) = (path, &self.each) else { return Ok(()) };
        let mut each = each.clone();
        each.sort_by_key(|(frame, _)| *frame);
        let opt = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.4}"));
        let mut text = String::from("frame step_ms draw_ms gpu_ms busy_ms load\n");
        for (frame, p) in each {
            let line = format!("{frame} {:.4} {:.4} {} {} {}\n", p.step, p.draw, opt(p.gpu), opt(p.busy), p.load as u8);
            text.push_str(&line);
        }
        std::fs::write(path, text).map_err(|e| format!("can't write {path}: {e}"))
    }

    /// The frame length that fraction `q` of frames stay at or under, 0 with no frames.
    pub fn percentile(&self, q: f64) -> f64 {
        self.lengths.percentile(q).unwrap_or(0.0)
    }

    pub fn worst_ms(&self) -> f64 {
        self.worst.map_or(0.0, |(_, p)| p.ms())
    }

    /// Adds the per-frame keys: `frame_ms_p50`, `frame_ms_p99`,
    /// `frame_ms_worst`, then the worst frame's number and parts
    /// (`worst_frame`, `worst_step_ms`, `worst_draw_ms`, `worst_gpu_ms`,
    /// `worst_busy_ms`, `worst_cause`; null without frames or where unknown).
    pub fn json(&self, line: JsonLine) -> JsonLine {
        let line = line
            .num("frame_ms_p50", self.percentile(0.5))
            .num("frame_ms_p99", self.percentile(0.99))
            .num("frame_ms_worst", self.worst_ms());
        let opt = |line: JsonLine, key: &str, v: Option<f64>| match v {
            Some(v) => line.num(key, v),
            None => line.null(key),
        };
        let w = self.worst;
        let line = match w {
            Some((frame, _)) => line.int("worst_frame", frame),
            None => line.null("worst_frame"),
        };
        let line = opt(line, "worst_step_ms", w.map(|(_, p)| p.step));
        let line = opt(line, "worst_draw_ms", w.map(|(_, p)| p.draw));
        let line = opt(line, "worst_gpu_ms", w.and_then(|(_, p)| p.gpu));
        let line = opt(line, "worst_busy_ms", w.and_then(|(_, p)| p.busy));
        match w {
            Some((_, p)) => line.str("worst_cause", p.cause()),
            None => line.null("worst_cause"),
        }
    }
}

/// The main thread's processor cycles as milliseconds (Windows only).
pub struct Busy {
    #[cfg(windows)]
    cycles_per_ms: f64,
    #[cfg(windows)]
    from: u64,
}

impl Busy {
    /// Learns how many cycles a millisecond is (the best of three 2 ms runs:
    /// being pushed aside only makes a run count fewer) and starts counting.
    pub fn start() -> Self {
        #[cfg(windows)]
        {
            use lumel::sys::win32::thread_cycles;
            let run = || {
                let (start, cycles) = (std::time::Instant::now(), thread_cycles());
                while start.elapsed().as_secs_f64() < 0.002 {
                    std::hint::spin_loop();
                }
                (thread_cycles() - cycles) as f64 / (start.elapsed().as_secs_f64() * 1000.0)
            };
            let cycles_per_ms = run().max(run()).max(run()).max(1.0);
            Busy { cycles_per_ms, from: thread_cycles() }
        }
        #[cfg(not(windows))]
        Busy {}
    }

    /// Milliseconds this thread ran since the last call (or the start).
    pub fn lap(&mut self) -> Option<f64> {
        #[cfg(windows)]
        {
            let now = lumel::sys::win32::thread_cycles();
            let ms = (now - self.from) as f64 / self.cycles_per_ms;
            self.from = now;
            Some(ms)
        }
        #[cfg(not(windows))]
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(step: f64, draw: f64, gpu: Option<f64>) -> Parts {
        Parts { step, draw, gpu, busy: None, load: false }
    }

    #[test]
    fn a_frame_takes_the_longer_of_the_processor_and_the_card() {
        assert_eq!(frame(1.0, 2.0, Some(2.5)).ms(), 3.0);
        assert_eq!(frame(1.0, 2.0, Some(2.5)).cause(), "draw");
        assert_eq!(frame(1.0, 0.5, Some(4.0)).ms(), 4.0);
        assert_eq!(frame(1.0, 0.5, Some(4.0)).cause(), "gpu");
        assert_eq!(frame(3.0, 0.5, None).cause(), "step");
    }

    #[test]
    fn the_slowest_one_percent_and_the_worst_frame_are_found_among_many() {
        let mut t = FrameTimes::default();
        for i in 0..1000 {
            let ms = if i == 500 {
                12.0
            } else if i % 100 == 7 {
                6.0
            } else {
                2.0
            };
            t.add(i, frame(ms, 0.0, None));
        }
        assert!((t.percentile(0.5) - 2.0).abs() < 0.011, "{}", t.percentile(0.5));
        // 10 slow frames of 1000 (nine at 6 ms, one at 12): p99 is a 6 ms one.
        assert!((t.percentile(0.99) - 6.0).abs() < 0.011, "{}", t.percentile(0.99));
        assert_eq!(t.worst.map(|(i, _)| i), Some(500));
        assert_eq!(t.worst_ms(), 12.0);
    }

    #[test]
    fn a_frame_past_the_histogram_is_still_the_exact_worst() {
        let mut t = FrameTimes::default();
        t.add(0, frame(250.0, 0.0, None));
        assert_eq!((t.percentile(0.99), t.worst_ms()), (250.0, 250.0));
        assert_eq!(FrameTimes::default().percentile(0.99), 0.0);
    }

    #[test]
    fn slow_frames_keep_distinct_percentiles() {
        let mut h = Histogram::default();
        for ms in [99.99, 100.1, 200.2, 900.3, 15000.0] {
            h.add(ms);
        }
        assert_eq!(h.percentile(0.5), Some(201.0));
        assert_eq!(h.above(150.0), 3);
        assert_eq!(h.percentile(0.99), Some(15000.0));
    }

    #[test]
    fn a_long_run_keeps_the_same_memory() {
        let mut t = FrameTimes::default();
        let before = t.lengths.counts.capacity();
        for i in 0..200_000 {
            t.add(i, frame((i % 37) as f64 * 0.3, 0.1, Some(1.0)));
        }
        assert_eq!(t.lengths.counts.capacity(), before);
        assert_eq!(t.lengths.len(), 200_000);
        assert!(t.each.is_none(), "every frame is kept only for --times");
    }

    #[test]
    fn a_histogram_counts_the_ones_over_a_line() {
        let mut h = Histogram::default();
        for ms in [8.3, 8.4, 16.7, 8.2, 16.6] {
            h.add(ms);
        }
        assert_eq!((h.above(12.5), h.above(8.35)), (2, 3));
        assert_eq!(h.max(), 16.7);
        assert!((h.percentile(0.5).unwrap() - 8.4).abs() < 0.011);
        assert_eq!(Histogram::default().percentile(0.5), None);
    }

    #[test]
    fn the_json_names_the_worst_frame_and_what_it_was_doing() {
        let mut t = FrameTimes::default();
        t.add(1, frame(0.1, 0.2, Some(1.0)));
        t.add(2, frame(0.1, 0.2, Some(3.0)));
        let line = t.json(JsonLine::start()).finish();
        assert!(line.contains(r#""frame_ms_worst":3.00,"worst_frame":2,"#), "{line}");
        assert!(line.contains(r#""worst_gpu_ms":3.00,"worst_busy_ms":null,"worst_cause":"gpu""#), "{line}");
    }
}
