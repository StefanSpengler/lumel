//! Leak checks, in verify: every heap block and byte this process holds is
//! counted (this binary's own allocator, so normal builds pay nothing), and
//! each cycle below runs a few times to warm its caches, then many more
//! times; the heap after the last run must be no bigger than after warm-up.
//! A cache may fill once; anything that grows with each run is a leak
//! (Windows' own counts, private bytes and handles: [`Seen`]). The
//! graphics card's part (`leaks/gpu.rs`) also counts the COM references the
//! engine holds (`sys::com::live`), which must come back to where they were.
//! `cargo test --release --test leaks` (a name after it runs only the
//! checks whose names contain it).
//!
//! # How to add a cycle (every lane, for what it builds)
//!
//! Write a function in `leaks/cycles.rs` that does one whole round of the
//! thing through the public API: load it and drop it, open and close it, make
//! and destroy, or N steps of a world that keeps running across rounds (keep
//! the world in the closure, so growth inside a long run shows). Add a
//! [`Check`] for it to the list in `main`. Where something grows on purpose
//! up to a bound, use `bounded` with that bound and say why in a comment.
//! End the round with its background work done (a save flushed, a thread
//! joined): work still on its way holds memory at the moment of measuring,
//! sometimes and not others, and a busy PC makes it more likely.
//! `LEAKS_SERIES=1` prints each round's gain, to tell a step from a trend.

#[path = "leaks/cycles.rs"]
mod cycles;
#[cfg(windows)]
#[path = "leaks/gpu.rs"]
mod gpu;
#[cfg(windows)]
#[path = "leaks/gpu12.rs"]
mod gpu12;
#[cfg(windows)]
#[path = "leaks/posed.rs"]
mod posed;
#[cfg(windows)]
#[path = "leaks/switch.rs"]
mod switch;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering::Relaxed};

/// The system allocator, counting live bytes and blocks, and every call.
struct Counting;

static BYTES: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            counted(layout.size() as isize, 1);
            trace::made(p, layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(layout);
        if !p.is_null() {
            counted(layout.size() as isize, 1);
            trace::made(p, layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
        BYTES.fetch_sub(layout.size() as isize, Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
        trace::freed(p);
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, layout, size);
        if !q.is_null() {
            counted(size as isize - layout.size() as isize, 0);
            trace::freed(p);
            trace::made(q, size);
        }
        q
    }
}

fn counted(bytes: isize, blocks: isize) {
    BYTES.fetch_add(bytes, Relaxed);
    BLOCKS.fetch_add(blocks, Relaxed);
    CALLS.fetch_add(1, Relaxed);
}

/// `LEAKS_TRACE=1`: where each block still alive after a check's runs was
/// made (the release build's call stack, one line per frame of ours).
mod trace {
    use std::backtrace::Backtrace;
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::Mutex;

    pub static ON: AtomicBool = AtomicBool::new(false);
    static MADE: Mutex<Option<HashMap<usize, (usize, Backtrace)>>> = Mutex::new(None);

    thread_local! {
        /// Inside the tracer itself: its own blocks are not traced.
        static BUSY: Cell<bool> = const { Cell::new(false) };
    }

    fn quietly(f: impl FnOnce()) {
        if ON.load(Relaxed) && !BUSY.with(|b| b.replace(true)) {
            f();
            BUSY.with(|b| b.set(false));
        }
    }

    pub fn made(p: *mut u8, size: usize) {
        quietly(|| {
            let trace = Backtrace::force_capture();
            MADE.lock().unwrap().get_or_insert_with(HashMap::new).insert(p as usize, (size, trace));
        });
    }

    pub fn freed(p: *mut u8) {
        quietly(|| {
            if let Some(m) = MADE.lock().unwrap().as_mut() {
                m.remove(&(p as usize));
            }
        });
    }

    pub fn start() {
        *MADE.lock().unwrap() = Some(HashMap::new());
        ON.store(true, Relaxed);
    }

    /// Stops and prints the blocks made since [`start`] that are still alive.
    pub fn report() {
        ON.store(false, Relaxed);
        let Some(made) = MADE.lock().unwrap().take() else { return };
        for (size, trace) in made.values() {
            let text = trace.to_string();
            let ours: Vec<&str> = text.lines().filter(|l| l.contains("lumel::") || l.contains("leaks::")).collect();
            println!("  alive: {size} bytes from\n    {}", ours.join("\n    "));
        }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Live heap: (bytes, blocks).
pub fn live() -> (isize, isize) {
    (BYTES.load(Relaxed), BLOCKS.load(Relaxed))
}

/// Allocation calls so far (alloc, zeroed and realloc).
pub fn calls() -> u64 {
    CALLS.load(Relaxed)
}

/// Rounds after warm-up unless a check says (`rounds`).
const ROUNDS: usize = 50;
/// Heap bytes that may come between the middle round and the last: none
/// in a block of its own (blocks may not grow at all), only a buffer that
/// grew in place. A planted leak of one 48-byte block a round fails (`main`).
const SLACK: isize = 256;
/// Commit that may come and go between the middle and the last round, the
/// heaps settled first; more fails only if it comes again ([`Seen`]). A
/// planted 1 MB a round fails, a 16 MB step once does not.
const COMMIT_SLACK: isize = 8 << 20;
/// Handles that may come and go: Windows' own worker threads start and end
/// (seen: up to 8). A planted handle a round fails; checks judged on handles
/// run at least 20 rounds, so one leaked a round shows as 10 or more, in
/// both windows ([`Seen`]).
const HANDLE_SLACK: isize = 8;
/// How many times longer the second window is than the one judged ([`Seen`]).
const CONFIRM: usize = 2;

/// What the process holds at one moment: heap bytes and blocks (this
/// binary's allocator), private bytes and kernel handles (Windows).
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    pub bytes: isize,
    pub blocks: isize,
    pub private: isize,
    pub handles: isize,
}

impl Held {
    pub fn now() -> Held {
        let (bytes, blocks) = live();
        // Freed pages the heaps keep are not held by anything (`Seen`, "Steps and trends").
        #[cfg(windows)]
        lumel::sys::memory::settle();
        #[cfg(windows)]
        if let Some(m) = lumel::sys::memory::now() {
            return Held { bytes, blocks, private: m.private_bytes as isize, handles: m.handles as isize };
        }
        Held { bytes, blocks, ..Held::default() }
    }

    fn minus(self, o: Held) -> Held {
        Held {
            bytes: self.bytes - o.bytes,
            blocks: self.blocks - o.blocks,
            private: self.private - o.private,
            handles: self.handles - o.handles,
        }
    }
}

/// One leak check: `cycle` runs `warm` times, then `rounds` times more; what
/// the process holds after the last round must be no more than after the
/// middle one (comparing rounds far apart: a buffer that doubles makes a step
/// now and then, and a cache that fills in the first half is let be).
pub struct Check {
    pub name: &'static str,
    pub warm: usize,
    pub rounds: usize,
    /// Bytes a cache may still gain in the second half, by design (see `bounded`).
    pub allow: isize,
    /// A leak found and handed to the lane that owns the code (who, where,
    /// the fix): reported, not failed, until fixed; then it fails until this
    /// mark goes, so the check guards the fix from then on.
    pub known: Option<&'static str>,
    /// Private bytes and handles are the graphics driver's to keep (a card's
    /// driver pools freed memory and keeps two handles per device made):
    /// shown, not judged. On WARP they are judged (`leaks/gpu.rs`).
    pub driver: bool,
    pub cycle: Box<dyn FnMut()>,
}

impl Check {
    /// 3 warm-up rounds, then [`ROUNDS`].
    pub fn new(name: &'static str, cycle: impl FnMut() + 'static) -> Check {
        Check { name, warm: 3, rounds: ROUNDS, allow: 0, known: None, driver: false, cycle: Box::new(cycle) }
    }

    /// See [`Check::driver`].
    pub fn driver(self, driver: bool) -> Check {
        Check { driver, ..self }
    }

    /// Fewer rounds for a slow cycle (a scene load takes a fifth of a second).
    pub fn rounds(self, warm: usize, rounds: usize) -> Check {
        Check { warm, rounds, ..self }
    }

    /// See [`Check::known`].
    pub fn known(self, owner: &'static str) -> Check {
        Check { known: Some(owner), ..self }
    }

    /// A cache that grows on purpose up to `bytes`, then stops: it may gain
    /// that much in the second half, never more.
    pub fn bounded(self, bytes: isize) -> Check {
        Check { allow: bytes, ..self }
    }

    /// Warm-up and the first half, then what the process gained (see [`Seen`]).
    fn growth(&mut self) -> Seen {
        // `LEAKS_ROUNDS=200`: more rounds, to see whether a growth levels off.
        if let Some(n) = std::env::var("LEAKS_ROUNDS").ok().and_then(|n| n.parse().ok()) {
            self.rounds = n;
        }
        for _ in 0..self.warm + self.rounds / 2 {
            (self.cycle)();
        }
        let tracing = std::env::var_os("LEAKS_TRACE").is_some();
        if tracing {
            trace::start();
        }
        let middle = Held::now();
        let half = self.rounds - self.rounds / 2;
        let first = self.window(middle, half);
        if tracing {
            trace::report();
        }
        // Windows' counts past their slack: twice as many rounds again, to tell a step from a trend.
        let over = !self.driver && (self.private_over(first) || self.handles_over(first));
        let again = over.then(|| self.window(Held::now(), CONFIRM * half));
        Seen { first, again }
    }

    /// Runs `rounds` rounds; what the process gained over them from `from`.
    /// `LEAKS_SERIES=1` prints the gain after each round.
    fn window(&mut self, from: Held, rounds: usize) -> Held {
        let series = std::env::var_os("LEAKS_SERIES").is_some();
        for round in 1..=rounds {
            (self.cycle)();
            if series {
                let g = Held::now().minus(from);
                let (b, n, p, h) = (g.bytes, g.blocks, g.private / 1024, g.handles);
                println!("  round {round:>3} of {rounds}: {b:>+8} B {n:>+5} blocks {p:>+7} KB commit {h:>+3} handles");
            }
        }
        Held::now().minus(from)
    }

    /// The heap: a bounded cache may also hold more blocks; anything else may not.
    fn heap_over(&self, g: Held) -> bool {
        g.bytes > self.allow + SLACK || (self.allow == 0 && g.blocks > 0)
    }

    fn private_over(&self, g: Held) -> bool {
        g.private > self.allow + COMMIT_SLACK
    }

    fn handles_over(&self, g: Held) -> bool {
        g.handles > HANDLE_SLACK
    }

    /// Whether what the check saw is a leak (see [`Seen`]).
    fn leaked(&self, s: &Seen) -> bool {
        // Past the slack in the window judged and again in the next one.
        let twice = |over: fn(&Check, Held) -> bool| over(self, s.first) && s.again.map_or(true, |a| over(self, a));
        self.heap_over(s.first) || !self.driver && (twice(Check::private_over) || twice(Check::handles_over))
    }
}

/// What a check saw: what the process gained from the middle round to the
/// last (`first`), and, only when private bytes or handles gained more than
/// their slack there, what it gained over twice as many rounds again (`again`).
///
/// # Steps and trends
///
/// The heap is this binary's own count, exact, and judged on `first` alone.
/// Private bytes and handles are Windows' counts and move in steps nothing
/// live makes: a heap keeps freed pages depending on the order threads freed
/// them in (settled before each sample, [`lumel::sys::memory::settle`]),
/// Windows starts and ends its own worker threads, a driver grows a pool
/// once. Such a step comes once; a leak comes again. So a gain past the
/// slack fails only if the next window, [`CONFIRM`] times as long, gains
/// past it too. Twice as long, because a leak need not come every round: a
/// driver's pool hands it out in chunks, and the next chunk after the one
/// the window judged saw can land past a second window as long (32 MB every
/// 30 rounds: one at round 50 of 29-53, the next at 80, past 54-78). Twice
/// as long holds every chunk interval up to twice the judged window (50
/// rounds in a 50-round check, only 8 to 10 in the short checks that run
/// `.rounds(2, 8)`), and a steady leak gains twice its first window's gain
/// there, so noise can't pull it under. A pool that doubles (64 MB, then 64
/// more rounds) still escapes.
/// Not a cap on both windows together: that would fail one driver step
/// bigger than the cap (Vulkan's 32 MB), the very thing this rule lets be.
/// The limit, as before this rule: chunks further apart than the window
/// judged (25 rounds) can fall outside it altogether, so such a leak fails
/// only in some runs; `LEAKS_ROUNDS` widens both windows. The planted checks
/// in `main` hold both sides: a megabyte and a handle a round and 32 MB
/// chunks every 30 rounds outside the heap are caught, one 16 MB step is not.
pub struct Seen {
    pub first: Held,
    pub again: Option<Held>,
}

fn gpu_checks() -> Vec<Check> {
    #[cfg(windows)]
    return gpu::checks().into_iter().chain(gpu12::checks()).chain(posed::checks()).chain(switch::checks()).collect();
    #[cfg(not(windows))]
    Vec::new()
}

/// `bytes` of fresh private pages, written to, never freed: outside the
/// heap, so only private bytes see them (as a driver's or the OS's would be).
#[cfg(windows)]
fn commit_outside_the_heap(bytes: usize) {
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *mut u8, size: usize, kind: u32, protect: u32) -> *mut u8;
    }
    // MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE.
    let p = unsafe { VirtualAlloc(std::ptr::null_mut(), bytes, 0x3000, 4) };
    assert!(!p.is_null(), "VirtualAlloc");
    unsafe { std::ptr::write_bytes(p, 1, bytes) };
}

/// Leaks planted on purpose, each with whether the checks must catch it:
/// every leak must be caught, or the checks can't be trusted, and a step
/// that comes once must not be (see [`Seen`]).
fn planted() -> Vec<(Check, bool)> {
    #[cfg(windows)]
    let (mut round, mut chunked) = (0, 0);
    vec![
        (
            Check::new("planted: one 48-byte block a round", || {
                Box::leak(Box::new([0u8; 48]));
            }),
            true,
        ),
        (
            Check::new("planted: 1 MB a round, touched", || {
                Box::leak(vec![1u8; 1 << 20].into_boxed_slice());
            }),
            true,
        ),
        #[cfg(windows)]
        (
            Check::new("planted: a file handle a round", || {
                // No heap at all, only a handle: only the handle count can see it.
                std::mem::forget(std::fs::File::open("Cargo.toml").unwrap());
            }),
            true,
        ),
        #[cfg(windows)]
        (Check::new("planted: 1 MB a round outside the heap", || commit_outside_the_heap(1 << 20)), true),
        // A leak a driver's pool hands out in 32 MB chunks, one every 30 rounds, placed against
        // the windows: rounds 20, 50, 80, 110. The window judged (rounds 29-53) sees the one at
        // 50; a second window only as long (54-78) would see none.
        #[cfg(windows)]
        (
            Check::new("planted: 32 MB chunks, every 30 rounds", move || {
                chunked += 1;
                if chunked % 30 == 20 {
                    commit_outside_the_heap(32 << 20);
                }
            }),
            true,
        ),
        // Twice the commit slack, once, in the window judged (3 warm-up + 25 rounds come first).
        #[cfg(windows)]
        (
            Check::new("planted: one 16 MB step outside the heap", move || {
                round += 1;
                if round == 31 {
                    commit_outside_the_heap(16 << 20);
                }
            }),
            false,
        ),
    ]
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let wanted = |name: &str| only.is_empty() || only.iter().any(|o| name.contains(o.as_str()));
    let mut failed = Vec::new();
    #[cfg(windows)]
    assert!(lumel::sys::memory::settle(), "Windows refused to settle the heaps (HeapOptimizeResources)");
    for (mut check, leak) in planted() {
        let seen = check.growth();
        let caught = check.leaked(&seen);
        let verdict = match (leak, caught) {
            (true, true) => "caught",
            (true, false) => "MISSED",
            (false, false) => "passed, as a step should",
            (false, true) => "FAILED, though it is one step",
        };
        println!("leaks: {:<44} {verdict}", check.name);
        if caught != leak {
            failed.push(check.name);
        }
    }
    // The card's checks are made after the rest ran: a driver's own threads
    // (and their handles) start with its first device.
    let lists: [fn() -> Vec<Check>; 2] = [cycles::checks, gpu_checks];
    for mut check in lists.into_iter().flat_map(|list| list()).filter(|c| wanted(c.name)) {
        let start = std::time::Instant::now();
        let seen = check.growth();
        let (g, leaked) = (seen.first, check.leaked(&seen));
        let verdict = match (leaked, check.known) {
            (false, None) => "ok",
            (true, None) => "LEAK",
            (true, Some(_)) => "KNOWN",
            (false, Some(_)) => "FIXED",
        };
        println!(
            "leaks: {:<44} {verdict:<5} {:>+9} B {:>+5} blocks {:>+6} KB commit {:>+3} handles, rounds {}-{} ({:.1} s)",
            check.name,
            g.bytes,
            g.blocks,
            g.private / 1024,
            g.handles,
            check.rounds / 2,
            check.rounds,
            start.elapsed().as_secs_f64()
        );
        if let Some(a) = seen.again {
            let trend = if leaked { "grew again: a trend" } else { "a step, not a trend" };
            let (p, h, n) = (a.private / 1024, a.handles, CONFIRM * (check.rounds - check.rounds / 2));
            println!("       then {p:+} KB commit {h:+} handles over {n} rounds more: {trend}");
        }
        match (leaked, check.known) {
            (true, Some(owner)) => println!("       owned by {owner}"),
            (false, Some(_)) => println!("       no longer grows: remove its known(...) mark"),
            _ => {}
        }
        if leaked != check.known.is_some() {
            failed.push(check.name);
        }
    }
    for (name, result) in cycles::pinned().into_iter().filter(|(n, _)| wanted(n)) {
        match result {
            Ok(line) => println!("leaks: {name:<44} ok   {line}"),
            Err(line) => {
                println!("leaks: {name:<44} FAIL {line}");
                failed.push(name);
            }
        }
    }
    #[cfg(windows)]
    let held = gpu::held_checks().into_iter().chain(gpu12::held_checks()).chain(switch::held_checks());
    for (name, result) in held.filter(|(n, _)| wanted(n)) {
        match result {
            Ok(line) => println!("leaks: {name:<44} ok   {line}"),
            Err(line) => {
                println!("leaks: {name:<44} FAIL {line}");
                failed.push(name);
            }
        }
    }
    if !failed.is_empty() {
        eprintln!("leaks: {} check(s) grew: {}", failed.len(), failed.join(", "));
        std::process::exit(1);
    }
}
