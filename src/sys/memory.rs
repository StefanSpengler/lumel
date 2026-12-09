//! This process's memory and handles as Windows counts them
//! (`K32GetProcessMemoryInfo`, `GetProcessHandleCount`, both in kernel32):
//! what `bench` and `soak` report and the leak checks watch. Private bytes
//! (commit) is the leak measure: it counts every page the process owns,
//! including what COM, the sound device and the graphics driver allocate
//! outside Rust's heap. The working set is only what sits in RAM right now.

use super::win32::GetCurrentProcess;
use std::ffi::c_void;

/// `PROCESS_MEMORY_COUNTERS_EX` (psapi.h).
#[repr(C)]
#[derive(Default)]
struct Counters {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged_pool: usize,
    quota_paged_pool: usize,
    quota_peak_non_paged_pool: usize,
    quota_non_paged_pool: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, cb: u32) -> i32;
    fn GetProcessHandleCount(process: *mut c_void, count: *mut u32) -> i32;
}

/// This process's memory, in bytes, and its open kernel handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub working_set: usize,
    pub peak_working_set: usize,
    /// Commit: every private page, in RAM or not (`PrivateUsage`).
    pub private_bytes: usize,
    pub handles: u32,
}

/// The numbers now; `None` if Windows won't say.
pub fn now() -> Option<Memory> {
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Counters::default() };
    let mut handles = 0;
    unsafe {
        let me = GetCurrentProcess();
        if K32GetProcessMemoryInfo(me, &mut c, c.cb) == 0 || GetProcessHandleCount(me, &mut handles) == 0 {
            return None;
        }
    }
    Some(Memory { working_set: c.working_set, peak_working_set: c.peak_working_set, private_bytes: c.private, handles })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_big_allocation_shows_in_private_bytes() {
        let before = super::now().expect("Windows gives the numbers");
        // black_box: else the compiler drops an allocation nothing reads.
        let big = std::hint::black_box(vec![1u8; 64 << 20]);
        let after = super::now().unwrap();
        // Half of it: other tests' threads free memory meanwhile (seen: 64 MB showing as 59.9).
        assert!(after.private_bytes >= before.private_bytes + (32 << 20), "{before:?} {after:?}");
        assert!(after.handles > 0 && after.working_set > 0);
        drop(big);
    }
}
