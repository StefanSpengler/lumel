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
//! smaller here (bench or play alone shows it).
//!
//! # What a frame is judged on, on a busy PC
//!
//! It answers "does this build's own work fit", whatever else the PC runs:
//!
//! - The processor's part is wall time, every wait inside the frame
//!   included (a file read, a lock, a sleep, a wait for the card), with the
//!   batch started at high priority: other programs at normal priority (the
//!   compilers, tests and windows of other work) only rarely hold the
//!   frame's thread off a core (when Windows boosts one for a moment), so
//!   the wall holds this frame's own running and own waiting. The main thread's own time (`busy_ms` in the times file)
//!   says, beside it, when a slow frame was pushed aside all the same.
//! - The card's part is the frame's time on the card, at the card
//!   scheduler's high priority too (`src/sys/card_priority.rs`). Drawn as
//!   the window runs, one frame in flight, the card's time can also hold
//!   the card waiting for the processor to send the frame, and another
//!   program's drawing squeezed into those gaps; so a case over on its card
//!   part runs again with `--card-alone` (`src/frames.rs`, "The card
//!   alone"): the whole frame is sent before the card starts it, and its
//!   time is the card's own work on it.
//! - Each part keeps its fastest attempt, over up to [`ATTEMPTS`] rounds
//!   for a case over its limit (a round after the first can run the case
//!   twice: as the window runs and alone): the same input draws the same frames, so another
//!   program slows a frame now and then, a real hitch slows the same frame
//!   every time. The processor's part comes only from runs as the window
//!   runs (alone, a wait for the card would wait for less).
//! - Gate runs on one PC take turns (a lock file in TEMP): two at high
//!   priority would share the card and cores as equals.
//!
//! A hitch that lands on a different frame every run can slip through. A
//! run's first frame (loading the world) is left out; a scene switch or
//! restart later in a run counts. [`planted_hitches_of_every_kind_fail`]
//! proves each kind of hitch still fails (`src/frames/hitch.rs` plants them).
//!
//! A heavier case: add a scene (and its `NAME-run.txt`) to `scenes/`. A case
//! that is over budget today and owned by another piece of work goes in
//! [`OVER`] with its current limit, so it can't get worse; shrink it as it improves.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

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
        11.0,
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
/// `CreateProcess` flag: ahead of every normal-priority program on the processor.
const HIGH_PRIORITY_CLASS: u32 = 0x80;
/// How long a gate waits for another gate run on this PC to finish before timing anyway.
const TURN_WAIT: Duration = Duration::from_secs(15 * 60);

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

/// How a run drew: as the window runs (one frame in flight), or each frame alone on the card.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Window,
    Alone,
}

/// One run of a case: how it drew, and frame number -> parts.
struct Attempt {
    mode: Mode,
    frames: Vec<(usize, Frame)>,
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

/// Each frame's fastest parts. The first attempt (as the window runs)
/// times every frame; a later one the same frames up to the last that was
/// over (a run replays from its start, so it can't time a frame alone). The
/// card's part is the fastest of every attempt, the processor's of those
/// drawn as the window runs.
fn fastest(attempts: &[Attempt]) -> Vec<(usize, Frame)> {
    assert_eq!(attempts[0].mode, Mode::Window, "the first attempt runs as the window does");
    let mut best: Vec<(usize, Frame)> = attempts[0].frames.clone();
    assert!(!best.is_empty(), "no frames were timed");
    for attempt in &attempts[1..] {
        let frames = &attempt.frames;
        assert!(!frames.is_empty() && frames.len() <= best.len(), "a retry timed no frames or more frames");
        for (b, (n, f)) in best.iter_mut().zip(frames) {
            assert_eq!(b.0, *n, "attempts drew different frames");
            b.1.gpu = b.1.gpu.min(f.gpu);
            if attempt.mode == Mode::Window {
                b.1.cpu = b.1.cpu.min(f.cpu);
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
    attempts: Vec<Attempt>,
}

impl Case {
    fn new(name: &str, command: String, frames: usize, run: bool) -> Self {
        Case { name: name.into(), command, frames, run, attempts: Vec::new() }
    }

    fn judged(&self) -> (f64, f64, usize) {
        judge(&fastest(&self.attempts), self.run)
    }

    fn over(&self) -> bool {
        let (p99, worst, _) = self.judged();
        p99.max(worst) > limit(&self.name)
    }

    /// The next attempts: every frame as the window runs first; then, for
    /// a case still over, as the window runs again if a frame's processor
    /// part is over, alone if a card part is, each up to the last frame over
    /// (a run's frame N is drawn after step N).
    fn next(&self) -> Vec<(Mode, usize)> {
        if self.attempts.is_empty() {
            return vec![(Mode::Window, self.frames)];
        }
        if !self.over() {
            return Vec::new();
        }
        let best = fastest(&self.attempts);
        let upto = |part: fn(&Frame) -> f64| {
            let last = best.iter().rev().find(|(_, f)| part(f) > limit(&self.name))?.0;
            Some(if self.run { last.max(1) } else { last + 1 })
        };
        let window = upto(|f| f.cpu).map(|n| (Mode::Window, n));
        let alone = upto(|f| f.gpu).map(|n| (Mode::Alone, n));
        window.into_iter().chain(alone).collect()
    }
}

/// Times each case's next attempts, all in one `lumel batch` (one process,
/// so the card's driver loads once) at high priority, each writing its own
/// times file; `hitch` plants hitches (`LUMEL_TEST_HITCH`). False when no
/// case needed another attempt.
fn time_once(cases: &mut [Case], scratch: &Path, hitch: Option<&str>) -> bool {
    let runs: Vec<(usize, Mode, usize)> =
        cases.iter().enumerate().flat_map(|(i, c)| c.next().into_iter().map(move |(m, n)| (i, m, n))).collect();
    if runs.is_empty() {
        return false;
    }
    let file = |i: usize| scratch.join(format!("{i}.txt"));
    let mut lines = String::new();
    for (i, &(case, mode, frames)) in runs.iter().enumerate() {
        let alone = if mode == Mode::Alone { " --card-alone" } else { "" };
        let (command, times) = (&cases[case].command, file(i));
        let times = times.to_str().unwrap();
        lines += &format!("{command} --frames {frames} --gpu --size 1920x1080{alone} --times \"{times}\"\n");
    }
    let list = scratch.join("batch.txt");
    std::fs::write(&list, lines).unwrap();
    let mut batch = Command::new(env!("CARGO_BIN_EXE_lumel"));
    batch.args(["batch", list.to_str().unwrap()]);
    if let Some(hitch) = hitch {
        batch.env("LUMEL_TEST_HITCH", hitch);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut batch, HIGH_PRIORITY_CLASS);
    let out = batch.output().unwrap();
    assert!(out.status.success(), "lumel batch: {}", String::from_utf8_lossy(&out.stderr));
    for (i, &(case, mode, _)) in runs.iter().enumerate() {
        cases[case].attempts.push(Attempt { mode, frames: read_times(&file(i)) });
    }
    true
}

/// Every case once, then again those over their limit, up to [`ATTEMPTS`] rounds.
fn measure(cases: &mut [Case], hitch: Option<&str>) {
    let dir = std::env::temp_dir().join(format!("lumel_frame_budget_{}_{}", std::process::id(), hitch.is_some()));
    std::fs::create_dir_all(&dir).unwrap();
    for _ in 0..ATTEMPTS {
        if !time_once(cases, &dir, hitch) {
            break;
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// This PC's turn to time frames: held while the returned file is open.
/// Waits for any other gate run (another worktree's, or the other test
/// here) to finish, up to [`TURN_WAIT`], then times anyway.
fn my_turn() -> Option<File> {
    let path = std::env::temp_dir().join("lumel-frame-budget.lock");
    let started = Instant::now();
    let mut said = false;
    loop {
        let mut open = std::fs::OpenOptions::new();
        open.create(true).truncate(false).write(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, 0);
        match open.open(&path) {
            Ok(file) => return Some(file),
            Err(_) if started.elapsed() > TURN_WAIT => {
                eprintln!("another frame budget run held {} for {TURN_WAIT:?}: timing anyway", path.display());
                return None;
            }
            Err(_) => {
                if !std::mem::replace(&mut said, true) {
                    eprintln!("waiting for another frame budget run to finish ({})", path.display());
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

fn skipped() -> bool {
    let skip = std::env::var_os("LUMEL_EXPECT_GPU").is_none() || cfg!(debug_assertions);
    if skip {
        eprintln!("frame budget skipped: only in a release build on the PC it is set for (LUMEL_EXPECT_GPU)");
    }
    skip
}

#[test]
fn every_scene_and_run_stays_under_the_frame_budget() {
    if skipped() {
        return;
    }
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
        cases.push(Case::new(&name, command, frames, run));
    }
    let _turn = my_turn();
    let started = Instant::now();
    measure(&mut cases, None);
    let mut report = Vec::new();
    let mut over = Vec::new();
    for case in &cases {
        let ((p99, worst, at), name) = (case.judged(), &case.name);
        let alone = case.attempts.iter().filter(|a| a.mode == Mode::Alone).count();
        let runs = format!("{} run(s), {alone} alone", case.attempts.len());
        let line = format!("{name}: p99 {p99:.2} ms, worst {worst:.2} ms (frame {at}), {runs}");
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

/// One hitch of each kind planted in a light scene and a light run, each
/// on its own frame: each such frame must be over the budget in the part
/// the hitch is in, and the case over, judged exactly as the gate judges.
#[test]
fn planted_hitches_of_every_kind_fail() {
    if skipped() {
        return;
    }
    // (kind, frame, whether its time is the card's rather than the processor's)
    let kinds = [
        ("cpu", 10, false),
        ("sleep", 20, false),
        ("file", 30, false),
        ("lock", 40, false),
        ("stall", 50, false),
        ("card", 60, true),
    ];
    let hitch: Vec<String> = kinds.iter().map(|(k, f, _)| format!("{k}@{f}")).collect();
    let mut cases = vec![
        Case::new("shapes.scene", "bench --scene scenes/shapes.scene".into(), 70, false),
        Case::new("coins-run.txt", "play scenes/coins-run.txt".into(), 70, true),
    ];
    let _turn = my_turn();
    measure(&mut cases, Some(&hitch.join(",")));
    for case in &cases {
        let best = fastest(&case.attempts);
        for (kind, at, card) in kinds {
            let f = best.iter().find(|(n, _)| *n == at).unwrap().1;
            eprintln!("{}: {kind} at frame {at}: processor {:.2} ms, card {:.2} ms", case.name, f.cpu, f.gpu);
            let part = if card { f.gpu } else { f.cpu };
            assert!(part > BUDGET_MS, "{}: the planted {kind} hitch at frame {at} passed: {f:?}", case.name);
        }
        assert!(case.over(), "{} with planted hitches passed the budget", case.name);
    }
}

#[cfg(test)]
mod judging {
    use super::*;

    fn frames(ms: &[f64]) -> Vec<(usize, Frame)> {
        ms.iter().enumerate().map(|(i, &ms)| (i, Frame { cpu: ms, gpu: 0.5, load: i == 0 })).collect()
    }

    fn window(frames: Vec<(usize, Frame)>) -> Attempt {
        Attempt { mode: Mode::Window, frames }
    }

    #[test]
    fn a_stall_in_every_attempt_fails_and_a_spike_in_one_does_not() {
        let mut quiet = vec![1.0; 120];
        let mut stall = quiet.clone();
        stall[60] = 10.0;
        // Another program took the card in one attempt only, at a random frame.
        quiet[30] = 40.0;
        // The retry times frames up to 30 only.
        let shared = [window(frames(&quiet)), window(frames(&[1.0; 31]))];
        assert_eq!(judge(&fastest(&shared), false).1, 1.0);
        let stalled = [window(frames(&stall)), window(frames(&stall)), window(frames(&stall))];
        let (_, worst, at) = judge(&fastest(&stalled), false);
        assert_eq!((worst, at), (10.0, 60));
        assert!(worst > BUDGET_MS);
    }

    #[test]
    fn a_run_alone_lowers_only_the_card_part() {
        let mut first = frames(&[1.0; 10]);
        // Frame 4: the card shared with another program; frame 6: a wait for the card inside the frame.
        first[4].1 = Frame { cpu: 1.0, gpu: 9.0, load: false };
        first[6].1 = Frame { cpu: 7.0, gpu: 0.5, load: false };
        // Alone, both frames are quick: the wait for the card waited for less.
        let alone = Attempt { mode: Mode::Alone, frames: frames(&[1.0; 7]) };
        let best = fastest(&[window(first), alone]);
        assert_eq!(best[4].1.ms(), 1.0, "the card's own time");
        assert_eq!(best[6].1.ms(), 7.0, "the processor's part comes only from runs as the window runs");
    }

    #[test]
    fn a_case_over_runs_again_as_needed_up_to_its_last_frame_over() {
        let mut case = Case::new("x.scene", "bench".into(), 10, false);
        assert_eq!(case.next(), [(Mode::Window, 10)]);
        let mut f = frames(&[1.0; 10]);
        f[3].1.cpu = 6.0;
        f[7].1.gpu = 6.0;
        case.attempts.push(window(f));
        assert_eq!(case.next(), [(Mode::Window, 4), (Mode::Alone, 8)]);
        case.attempts.push(window(frames(&[1.0; 4])));
        assert_eq!(case.next(), [(Mode::Alone, 8)]);
        case.attempts.push(Attempt { mode: Mode::Alone, frames: frames(&[1.0; 8]) });
        assert!(case.next().is_empty() && !case.over());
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
