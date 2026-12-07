//! What a sound thread needs from Windows besides WASAPI: COM on the thread
//! (multithreaded apartment), "Pro Audio" scheduling from avrt
//! (`AvSetMmThreadCharacteristicsW`), and auto-reset event handles to wait on.

use super::com::HResult;
use super::win32::CloseHandle;
use std::ffi::c_void;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> HResult;
    fn CoUninitialize();
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attributes: *mut c_void, manual_reset: i32, initial: i32, name: *const u16) -> *mut c_void;
    fn SetEvent(event: *mut c_void) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const *mut c_void, wait_all: i32, ms: u32) -> u32;
}

#[link(name = "avrt")]
extern "system" {
    fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> *mut c_void;
    fn AvRevertMmThreadCharacteristics(handle: *mut c_void) -> i32;
}

const WAIT_TIMEOUT: u32 = 258;

/// COM for this thread (multithreaded apartment), undone when dropped.
pub struct ComThread(bool);

impl ComThread {
    pub fn init() -> ComThread {
        ComThread(unsafe { CoInitializeEx(std::ptr::null_mut(), 0) } >= 0)
    }
}

impl Drop for ComThread {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Asks Windows to schedule this thread as "Pro Audio" until dropped (None if refused).
pub struct ProAudio(*mut c_void);

impl ProAudio {
    pub fn start() -> Option<ProAudio> {
        let name = super::win32::wide("Pro Audio");
        let mut index = 0;
        let h = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
        (!h.is_null()).then_some(ProAudio(h))
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        unsafe { AvRevertMmThreadCharacteristics(self.0) };
    }
}

/// An auto-reset event handle.
pub struct Event(*mut c_void);

unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    pub fn new() -> Result<Event, String> {
        let h = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
        if h.is_null() {
            Err("CreateEventW failed".into())
        } else {
            Ok(Event(h))
        }
    }

    pub fn set(&self) {
        unsafe { SetEvent(self.0) };
    }

    pub fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Waits until one of (at most 4) events is set (its index) or `ms` pass (None).
pub fn wait_any(events: &[&Event], ms: u32) -> Option<usize> {
    let mut handles = [std::ptr::null_mut(); 4];
    for (h, e) in handles.iter_mut().zip(events) {
        *h = e.0;
    }
    let r = unsafe { WaitForMultipleObjects(events.len().min(4) as u32, handles.as_ptr(), 0, ms) };
    (r != WAIT_TIMEOUT && (r as usize) < events.len()).then_some(r as usize)
}
