//! The frame budget: every scene in `scenes/` (bench's orbit, 120 frames)
//! and every run file there (`play`, every step) drawn on the graphics card
//! at 1920x1080 must keep its slowest 1% and its single worst frame under
//! [`BUDGET_MS`], the world's step included (`src/frames.rs`: what a frame
//! is, and why 4.2 ms on this PC).
//!
//! Only with `LUMEL_EXPECT_GPU` (verify.ps1 sets it on the PC with the
//! card the budget is for) and a release build: elsewhere the numbers mean
//! nothing.
//!
//! Every case runs in one `lumel batch` process (a process per case spent
//! most of its time loading the card's driver), so a case is timed with the
//! driver warm from the cases before it, as in a game that has been
//! running: a first-ever draw's extra cost in a fresh process can be
//! smaller here (bench or play alone shows it). Robust on a busy PC: the
//! cases over budget run again, up to [`ATTEMPTS`] times. The same input draws the same frames, so each frame keeps its
//! fastest attempt: another program taking the processor or the card slows
//! a random frame once, a real hitch slows the same frame every time. Wall
//! time counts, waiting included (a file read or a stall on the card is a
//! hitch too); the main thread's own time (`busy_ms` in the times file)
//! says, beside it, when a slow frame was pushed aside. A hitch that lands
//! on a different frame every run can slip through. A run's first frame
//! (loading the world) is left out; a scene switch or restart later in a
//! run counts.
//!
//! A heavier case: add a scene (and its `NAME-run.txt`) to `scenes/`. A case
//! that is over budget today and owned by another piece of work goes in
//! [`OVER`] with its current limit, so it can't get worse; shrink it as it improves.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The longest a frame may take on this PC (RTX 3060 Ti), so one about half as fast still makes 120 fps.
const BUDGET_MS: f64 = 4.2;
/// Runs of a case over budget before it fails.
const ATTEMPTS: usize = 3;
/// Steps of a run file timed (the first ten seconds), so the check takes seconds.
const RUN_FRAMES: usize = 600;
/// Frames of a scene's orbit timed (bench's default).
const BENCH_FRAMES: usize = 120;
/// Cases over budget today: (case, its limit in ms for p99 and worst, why and who owns it).
const OVER: &[(&str, f64, &str)] = &[
    (
        "anim-crowd.scene",
        30.0,
        "the first frames after 99 figures spawn: 7-21 ms of drawing (each posed copy's first upload, \
         src/gpu/meshes.rs: perf/gpu-1); steady 2.4 ms",
    ),
    (
        "stress-game-run.txt",
        15.0,
        "148 physics crates settling: step 51 takes 12 ms against 1.2 ms around it (src/physics: \
         perf/speed-2); the start's 1,000 spawns and first draw 10-20 ms",
    ),
    (
        "city.scene",
        15.0,
        "14,500 objects loaded: the first step touches every one (1.7-3.5 ms) and the draw after it \
         sends them all again (6-8 ms), frame 0's card time waiting through that step; the same \
         without occlusion culling (54ea171). Steady 1.2-2 ms",
    ),
    (
        "hitches-run.txt",
        10.0,
        "1,000 spawned in one step (frame 61): 3-3.9 ms of step (perf/speed-2) and 3.2-4.7 ms of \
         drawing them the first time (perf/gpu-1); 5.6-8.7 ms on the wall",
    ),
];

/// One frame's processor and card parts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    /// The processor's step and draw, wall time.
    cpu: f64,
    gpu: f64,
    load: bool,
}

impl Frame {
    fn ms(&self) -> f64 {
        self.cpu.max(self.gpu)
    }
}

/// Reads a `--times` file: frame number -> parts.
fn read_times(path: &Path) -> Vec<(usize, Frame)> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .skip(1)
        .map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let num = |s: &str| s.parse::<f64>().ok();
            let cpu = num(f[1]).unwrap() + num(f[2]).unwrap();
            (f[0].parse().unwrap(), Frame { cpu, gpu: num(f[3]).unwrap_or(0.0), load: f[5] == "1" })
        })
        .collect()
}

/// Each frame's fastest attempt. The first attempt times every frame; a
/// later one the same frames up to the last that was over (a run replays
/// from its start, so it can't time a frame alone).
fn fastest(attempts: &[Vec<(usize, Frame)>]) -> Vec<(usize, Frame)> {
    let mut best: Vec<(usize, Frame)> = attempts[0].clone();
    assert!(!best.is_empty(), "no frames were timed");
    for attempt in &attempts[1..] {
        assert!(!attempt.is_empty() && attempt.len() <= best.len(), "a retry timed no frames or more frames");
        for (b, (n, f)) in best.iter_mut().zip(attempt) {
            assert_eq!(b.0, *n, "attempts drew different frames");
            if f.ms() < b.1.ms() {
                b.1 = *f;
            }
        }
    }
    best
}

/// (p99, worst, worst frame's number) of the frames the budget judges:
/// all but a run's first (loading) frame.
fn judge(frames: &[(usize, Frame)], run: bool) -> (f64, f64, usize) {
    let judged: Vec<(usize, f64)> =
        frames.iter().filter(|(n, f)| !(run && *n == 0 && f.load)).map(|(n, f)| (*n, f.ms())).collect();
    let mut sorted: Vec<f64> = judged.iter().map(|j| j.1).collect();
    sorted.sort_by(f64::total_cmp);
    let rank = ((0.99 * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len().max(1));
    let p99 = sorted.get(rank - 1).copied().unwrap_or(0.0);
    let worst = judged.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
    (p99, worst.1, worst.0)
}

/// The case's limit: the budget, or its entry in [`OVER`].
fn limit(case: &str) -> f64 {
    OVER.iter().find(|(c, _, _)| *c == case).map_or(BUDGET_MS, |o| o.1)
}

/// One case: its name, the command that times it (without `--frames`),
/// its frames (bench) or steps (a run), and whether it is a run.
struct Case {
    name: String,
    command: String,
    frames: usize,
    run: bool,
    attempts: Vec<Vec<(usize, Frame)>>,
}

impl Case {
    fn judged(&self) -> (f64, f64, usize) {
        judge(&fastest(&self.attempts), self.run)
    }

    fn over(&self) -> bool {
        let (p99, worst, _) = self.judged();
        p99.max(worst) > limit(&self.name)
    }

    /// `--frames` for the next attempt: all of them first, then up to the
    /// last frame over the limit (a run's frame N is drawn after step N).
    fn frames_next(&self) -> usize {
        if self.attempts.is_empty() {
            return self.frames;
        }
        let last = fastest(&self.attempts).iter().rev().find(|(_, f)| f.ms() > limit(&self.name)).map_or(0, |l| l.0);
        if self.run {
            last.max(1)
        } else {
            last + 1
        }
    }
}

/// Times every case once more, all in one `lumel batch` (one process, so
/// the card's driver loads once), each writing its own times file.
fn time_once(cases: &mut [&mut Case], scratch: &Path) {
    let file = |i: usize| scratch.join(format!("{i}.txt"));
    let mut lines = String::new();
    for (i, case) in cases.iter().enumerate() {
        let times = file(i);
        let (command, frames, times) = (&case.command, case.frames_next(), times.to_str().unwrap());
        lines += &format!("{command} --frames {frames} --gpu --size 1920x1080 --times \"{times}\"\n");
    }
    let list = scratch.join("batch.txt");
    std::fs::write(&list, lines).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lumel")).args(["batch", list.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "lumel batch: {}", String::from_utf8_lossy(&out.stderr));
    for (i, case) in cases.iter_mut().enumerate() {
        case.attempts.push(read_times(&file(i)));
    }
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel_frame_budget_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn every_scene_and_run_stays_under_the_frame_budget() {
    if std::env::var_os("LUMEL_EXPECT_GPU").is_none() || cfg!(debug_assertions) {
        eprintln!("frame budget skipped: only in a release build on the PC it is set for (LUMEL_EXPECT_GPU)");
        return;
    }
    let scratch = scratch();
    let mut files: Vec<PathBuf> = std::fs::read_dir("scenes").unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let mut cases = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let p = path.to_str().unwrap();
        let (command, frames, run) = if let Some(stem) = name.strip_suffix(".scene") {
            if files.iter().any(|f| f.file_name().is_some_and(|n| n.to_string_lossy() == format!("{stem}-run.txt"))) {
                continue; // its run draws it, moving through it
            }
            (format!("bench --scene {p}"), BENCH_FRAMES, false)
        } else if name.ends_with("-run.txt") {
            (format!("play {p}"), RUN_FRAMES, true)
        } else {
            continue;
        };
        cases.push(Case { name, command, frames, run, attempts: Vec::new() });
    }
    let started = std::time::Instant::now();
    // Every case once, then again only those over their limit.
    for _ in 0..ATTEMPTS {
        let mut again: Vec<&mut Case> = cases.iter_mut().filter(|c| c.attempts.is_empty() || c.over()).collect();
        if again.is_empty() {
            break;
        }
        time_once(&mut again, &scratch);
    }
    std::fs::remove_dir_all(&scratch).ok();
    let mut report = Vec::new();
    let mut over = Vec::new();
    for case in &cases {
        let ((p99, worst, at), name) = (case.judged(), &case.name);
        let line = format!("{name}: p99 {p99:.2} ms, worst {worst:.2} ms (frame {at}), {} run(s)", case.attempts.len());
        if case.over() {
            over.push(format!("{line}, over {:.2} ms", limit(name)));
        }
        report.push(line);
    }
    eprintln!("{}\n{} cases in {:.1} s", report.join("\n"), report.len(), started.elapsed().as_secs_f64());
    assert!(
        over.is_empty(),
        "over the frame budget (bench or play with --times shows each frame):\n{}",
        over.join("\n")
    );
    for (case, _, _) in OVER {
        assert!(report.iter().any(|r| r.starts_with(case)), "{case} in OVER is no longer a case");
    }
}

#[cfg(test)]
mod judging {
    use super::*;

    fn frames(ms: &[f64]) -> Vec<(usize, Frame)> {
        ms.iter().enumerate().map(|(i, &ms)| (i, Frame { cpu: ms, gpu: 0.5, load: i == 0 })).collect()
    }

    #[test]
    fn a_stall_in_every_attempt_fails_and_a_spike_in_one_does_not() {
        let mut quiet = vec![1.0; 120];
        let mut stall = quiet.clone();
        stall[60] = 10.0;
        // Another program took the card in one attempt only, at a random frame.
        quiet[30] = 40.0;
        // The retry times frames up to 30 only.
        let shared = [frames(&quiet), frames(&[1.0; 31])];
        assert_eq!(judge(&fastest(&shared), false).1, 1.0);
        let stalled = [frames(&stall), frames(&stall), frames(&stall)];
        let (_, worst, at) = judge(&fastest(&stalled), false);
        assert_eq!((worst, at), (10.0, 60));
        assert!(worst > BUDGET_MS);
    }

    #[test]
    fn a_runs_first_frame_is_loading_and_left_out_but_a_later_switch_counts() {
        let mut ms = vec![1.0; 50];
        ms[0] = 30.0;
        assert_eq!(judge(&frames(&ms), true).1, 1.0);
        assert_eq!(judge(&frames(&ms), false).1, 30.0, "bench has no loading frame");
        let mut switch = frames(&vec![1.0; 50]);
        switch[20].1 = Frame { cpu: 6.0, gpu: 0.5, load: true };
        assert_eq!(judge(&switch, true).1, 6.0);
    }

    #[test]
    fn p99_is_the_slowest_one_percent() {
        let mut ms = vec![1.0; 100];
        ms[10] = 3.0;
        ms[20] = 5.0;
        assert_eq!(judge(&frames(&ms), false), (3.0, 5.0, 20));
    }
}
