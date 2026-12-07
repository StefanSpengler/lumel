//! Runs work on several threads at once, with no extra dependencies.
//!
//! Parallel passes split their image into more bands than threads (see
//! [`rows_per_band`]) and let idle threads pick up the next band, so a thread
//! that got cheap rows (sky) helps with expensive ones (objects).
//!
//! The helper threads are started once and then sleep between calls, because
//! starting fresh threads for every pass of every frame cost more than some
//! passes themselves. The calling thread always works too.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

/// Bands per thread. More bands balance the load better; each band costs a little setup.
const BANDS_PER_THREAD: usize = 4;

/// Number of hardware threads, or 1 if unknown.
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// How many rows each band gets when `threads` threads share an image `height` rows tall.
/// Always at least 1.
pub fn rows_per_band(height: usize, threads: usize) -> usize {
    let bands = threads.max(1).saturating_mul(BANDS_PER_THREAD).min(height.max(1));
    height.div_ceil(bands).max(1)
}

/// Calls `work` once for every item, using up to `threads` threads, and
/// returns the results in the same order as `items`.
pub fn run_each<T: Send, R: Send>(items: Vec<T>, threads: usize, work: impl Fn(T) -> R + Sync) -> Vec<R> {
    let threads = threads.clamp(1, items.len().max(1));
    if threads == 1 {
        return items.into_iter().map(work).collect();
    }
    let count = items.len();
    let items: Vec<Mutex<Option<T>>> = items.into_iter().map(|item| Mutex::new(Some(item))).collect();
    let results: Vec<Mutex<Option<R>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    // Every thread that runs this takes the next unclaimed item until none are left.
    let job = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        if index >= count {
            return;
        }
        let item = lock(&items[index]).take().expect("each item is taken once");
        let result = work(item);
        *lock(&results[index]) = Some(result);
    };
    if !Pool::get().run(&job, threads - 1) {
        // The pool is serving another caller (tests render in parallel): use fresh threads.
        std::thread::scope(|s| {
            for _ in 1..threads {
                s.spawn(job);
            }
            job();
        });
    }
    results.into_iter().map(|r| r.into_inner().unwrap_or_else(|e| e.into_inner()).expect("every item ran")).collect()
}

/// Locks `m`, ignoring poisoning (nothing panics while holding these locks).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The job helpers run: a borrowed closure. [`Pool::run`] waits until no
/// helper uses it any more before returning, so the borrow outlives every use.
struct Job(*const (dyn Fn() + Sync + 'static));

// SAFETY: the closure is `Sync`, so calling it from other threads is fine;
// `Pool::run` keeps it alive while helpers hold the pointer.
unsafe impl Send for Job {}

#[derive(Default)]
struct State {
    /// The job of the current call, if any.
    job: Option<Job>,
    /// Counts calls, so a helper joins each call at most once.
    call: u64,
    /// How many more helpers may still join the current call.
    seats: usize,
    /// Helpers inside the job right now.
    running: usize,
    /// A helper's job panicked during the current call.
    panicked: bool,
    /// A caller owns the pool.
    busy: bool,
    /// Helper threads started so far.
    helpers: usize,
}

struct Pool {
    state: Mutex<State>,
    /// Wakes helpers when a call starts.
    wake: Condvar,
    /// Wakes the caller when the last helper leaves the job.
    done: Condvar,
}

impl Pool {
    fn get() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| Pool { state: Mutex::default(), wake: Condvar::new(), done: Condvar::new() })
    }

    /// Runs `job` on the calling thread and on up to `helpers` pool threads,
    /// and returns once every one of them has finished it. Returns false
    /// (without running anything) if another caller is using the pool.
    fn run(&'static self, job: &(dyn Fn() + Sync), helpers: usize) -> bool {
        {
            let mut state = lock(&self.state);
            if state.busy {
                return false;
            }
            while state.helpers < helpers {
                let started = std::thread::Builder::new().name("lumel worker".into()).spawn(move || self.serve());
                if started.is_err() {
                    break; // fewer helpers; the caller still finishes every item
                }
                state.helpers += 1;
            }
            // SAFETY: only the lifetime is erased. `Finish` below waits until
            // no helper is running the job and clears it before `job` goes away.
            let job: *const (dyn Fn() + Sync + '_) = job;
            state.job = Some(Job(unsafe {
                std::mem::transmute::<*const (dyn Fn() + Sync + '_), *const (dyn Fn() + Sync + 'static)>(job)
            }));
            state.call += 1;
            state.seats = helpers;
            state.panicked = false;
            state.busy = true;
        }
        self.wake.notify_all();

        /// Closes the call even if the caller's own share panics.
        struct Finish(&'static Pool);
        impl Drop for Finish {
            fn drop(&mut self) {
                let mut state = lock(&self.0.state);
                state.seats = 0;
                while state.running > 0 {
                    state = self.0.done.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                state.job = None;
                state.busy = false;
                let panicked = std::mem::take(&mut state.panicked);
                drop(state);
                if panicked && !std::thread::panicking() {
                    panic!("worker thread panicked");
                }
            }
        }
        let finish = Finish(self);
        job();
        drop(finish);
        true
    }

    /// A helper thread: sleeps until a call has a free seat, runs the job, repeats.
    fn serve(&self) {
        let mut seen = 0;
        let mut state = lock(&self.state);
        loop {
            if state.call != seen && state.seats > 0 {
                seen = state.call;
                state.seats -= 1;
                state.running += 1;
                let job = state.job.as_ref().expect("a call with seats has a job").0;
                drop(state);
                // SAFETY: the caller waits for `running` to reach 0 before the job is dropped.
                let ok = catch_unwind(AssertUnwindSafe(|| unsafe { (*job)() })).is_ok();
                state = lock(&self.state);
                state.running -= 1;
                state.panicked |= !ok;
                if state.running == 0 {
                    self.done.notify_all();
                }
            } else {
                state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_input_order_for_any_thread_count() {
        let want: Vec<u64> = (0..100).map(|i| i * i).collect();
        for threads in [1, 2, 8, 200] {
            assert_eq!(run_each((0..100u64).collect(), threads, |i| i * i), want);
        }
    }

    #[test]
    fn empty_input_gives_empty_output() {
        assert!(run_each(Vec::<u8>::new(), 4, |i| i).is_empty());
    }

    #[test]
    fn many_calls_from_several_threads_at_once_all_get_their_own_results() {
        std::thread::scope(|s| {
            for t in 0..4u64 {
                s.spawn(move || {
                    for round in 0..200u64 {
                        let got = run_each((0..37u64).collect(), 6, |i| i * 1000 + t * 100 + round % 7);
                        let want: Vec<u64> = (0..37).map(|i| i * 1000 + t * 100 + round % 7).collect();
                        assert_eq!(got, want);
                    }
                });
            }
        });
    }

    #[test]
    fn a_panic_in_any_item_reaches_the_caller_and_the_pool_keeps_working() {
        for bad in [0, 5, 63] {
            let result = catch_unwind(|| {
                run_each((0..64).collect(), 8, |i: i32| {
                    assert!(i != bad, "item {bad} fails");
                    i
                })
            });
            assert!(result.is_err(), "item {bad}");
        }
        assert_eq!(run_each((0..64).collect(), 8, |i: i32| i + 1), (1..65).collect::<Vec<_>>());
    }

    #[test]
    fn bands_have_at_least_one_row_and_cover_the_image() {
        for (height, threads) in [(1, 16), (7, 1), (720, 16), (0, 4)] {
            let rows = rows_per_band(height, threads);
            assert!(rows >= 1);
            assert!(rows * (threads * BANDS_PER_THREAD) >= height);
        }
        assert_eq!(rows_per_band(720, usize::MAX), 1, "a huge thread count must not overflow");
    }
}
