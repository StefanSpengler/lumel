//! Runs work on several threads at once, with no extra dependencies.
//!
//! Parallel passes split their image into more bands than threads (see
//! [`rows_per_band`]) and let idle threads pick up the next band, so a thread
//! that got cheap rows (sky) helps with expensive ones (objects).

use std::sync::Mutex;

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
    let queue = Mutex::new(items.into_iter().enumerate());
    let mut results: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let next = queue.lock().expect("work queue poisoned").next();
                        match next {
                            Some((index, item)) => done.push((index, work(item))),
                            None => return done,
                        }
                    }
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().expect("worker thread panicked")).collect()
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, r)| r).collect()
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
    fn bands_have_at_least_one_row_and_cover_the_image() {
        for (height, threads) in [(1, 16), (7, 1), (720, 16), (0, 4)] {
            let rows = rows_per_band(height, threads);
            assert!(rows >= 1);
            assert!(rows * (threads * BANDS_PER_THREAD) >= height);
        }
        assert_eq!(rows_per_band(720, usize::MAX), 1, "a huge thread count must not overflow");
    }
}
