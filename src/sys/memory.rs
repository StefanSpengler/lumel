//! This process's memory and handles as Windows counts them
//! (`K32GetProcessMemoryInfo`, `GetProcessHandleCount`, both in kernel32):
//! what `bench` and `soak` report and the leak checks watch. Private bytes
//! (commit) is the leak measure: it counts every page the process owns,
//! including what COM, the sound device and the graphics driver allocate
//! outside Rust's heap. The working set is only what sits in RAM right now.
//! [`video_memory`] is what the process holds on the graphics card.

use super::com::{check, create, Guid, HResult};
use super::d3d12::IID_FACTORY4;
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
    fn HeapSetInformation(heap: *mut c_void, class: u32, info: *const c_void, len: usize) -> i32;
}

/// `HEAP_OPTIMIZE_RESOURCES_INFORMATION` (winnt.h), version 1.
#[repr(C)]
struct Optimize {
    version: u32,
    flags: u32,
}

/// Asks every heap in this process to give back the pages it keeps free
/// (`HeapSetInformation(NULL, HeapOptimizeResources)`, Windows 8.1 and
/// later): what a heap keeps after a free depends on the order threads
/// freed in, so without this, private bytes swing by megabytes from one
/// moment to the next with nothing live changing (bounce light on four
/// threads: 0 to +7.3 MB a round, the live heap exactly flat). Only free
/// pages go, so a leak shows as before. False if Windows refused. Not for a
/// process whose other threads are measuring memory meanwhile (the lib's
/// tests): it can take tens of MB from under them. `tests/leaks.rs` checks it.
pub fn settle() -> bool {
    let info = Optimize { version: 1, flags: 0 };
    let len = std::mem::size_of::<Optimize>();
    // HeapOptimizeResources (3); a null heap means every heap of the process.
    unsafe { HeapSetInformation(std::ptr::null_mut(), 3, (&info as *const Optimize).cast(), len) != 0 }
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

#[link(name = "dxgi")]
extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const Guid, factory: *mut *mut c_void) -> HResult;
}

/// `DXGI_QUERY_VIDEO_MEMORY_INFO`.
#[repr(C)]
#[derive(Default)]
struct VideoMemory {
    budget: u64,
    current_usage: u64,
    available_for_reservation: u64,
    current_reservation: u64,
}

const IID_ADAPTER3: Guid =
    Guid { data1: 0x645967a4, data2: 0x1392, data3: 0x4310, data4: [0xa7, 0x98, 0x80, 0x53, 0xce, 0x3e, 0x93, 0xfd] };

/// The video memory this process uses on the default adapter (adapter 0),
/// in bytes (`IDXGIAdapter3::QueryVideoMemoryInfo`, local segment group,
/// `dxgi1_4.h`): whatever API made it, so Direct3D 11 and 12 compare on equal terms.
pub fn video_memory() -> Result<u64, String> {
    let factory = create("CreateDXGIFactory2", |out| unsafe { CreateDXGIFactory2(0, &IID_FACTORY4, out) })?;
    // IDXGIFactory1::EnumAdapters1 (12).
    let adapter =
        create("EnumAdapters1", |out| unsafe { com_call!(factory, 12, fn(u32, *mut *mut c_void) -> HResult, 0, out) })?;
    let adapter3 = adapter.query(&IID_ADAPTER3)?;
    let mut info = VideoMemory::default();
    // IDXGIAdapter3::QueryVideoMemoryInfo (14): node 0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL (0).
    let hr = unsafe { com_call!(adapter3, 14, fn(u32, u32, *mut VideoMemory) -> HResult, 0, 0, &mut info) };
    check(hr, "QueryVideoMemoryInfo")?;
    Ok(info.current_usage)
}

#[cfg(test)]
mod tests {
    #[test]
    fn video_memory_has_the_sdk_layout() {
        assert_eq!(std::mem::size_of::<super::VideoMemory>(), 32);
        // No graphics card (a server, a sandbox) is fine; one that answers gives a number.
        let _ = super::video_memory();
    }

    #[test]
    fn a_big_allocation_shows_in_private_bytes() {
        // Other tests' threads free memory meanwhile (seen: 64 MB showing as 59.9, and under
        // load as 31.1), so it gets five tries: a count that misses the allocation misses it in all.
        let mut seen = Vec::new();
        for _ in 0..5 {
            let before = super::now().expect("Windows gives the numbers");
            // black_box: else the compiler drops an allocation nothing reads.
            let big = std::hint::black_box(vec![1u8; 64 << 20]);
            let after = super::now().unwrap();
            drop(big);
            assert!(after.handles > 0 && after.working_set > 0);
            // Half of it at least.
            if after.private_bytes >= before.private_bytes + (32 << 20) {
                return;
            }
            seen.push((before, after));
        }
        panic!("64 MB never showed in private bytes: {seen:?}");
    }
}
