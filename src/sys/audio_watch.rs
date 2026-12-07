//! Hearing when the default audio output changes: a small COM object
//! implementing `IMMNotificationClient` (slots from `mmdeviceapi.h`),
//! registered with the device enumerator. When Windows picks another
//! default output (headphones plugged in, the old device gone), it raises a
//! flag and sets an event; it does nothing else on Windows' thread.

use super::audio_thread::Event;
use super::com::{Guid, HResult};
use super::wasapi::{Enumerator, PropertyKey, IID_NOTIFICATION_CLIENT, IID_UNKNOWN};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

const E_NOINTERFACE: HResult = 0x8000_4002_u32 as i32;
const RENDER: u32 = 0;
const CONSOLE: u32 = 0;

#[repr(C)]
struct Vtbl {
    query_interface: unsafe extern "system" fn(*mut Watcher, *const Guid, *mut *mut c_void) -> HResult,
    add_ref: unsafe extern "system" fn(*mut Watcher) -> u32,
    release: unsafe extern "system" fn(*mut Watcher) -> u32,
    state_changed: unsafe extern "system" fn(*mut Watcher, *const u16, u32) -> HResult, // 3
    added: unsafe extern "system" fn(*mut Watcher, *const u16) -> HResult,              // 4
    removed: unsafe extern "system" fn(*mut Watcher, *const u16) -> HResult,            // 5
    default_changed: unsafe extern "system" fn(*mut Watcher, u32, u32, *const u16) -> HResult, // 6
    property_changed: unsafe extern "system" fn(*mut Watcher, *const u16, PropertyKey) -> HResult, // 7
}

#[repr(C)]
struct Watcher {
    vtbl: *const Vtbl,
    refs: AtomicU32,
    changed: Arc<AtomicBool>,
    wake: Arc<Event>,
}

static VTBL: Vtbl = Vtbl {
    query_interface,
    add_ref,
    release,
    state_changed,
    added: ignore_device,
    removed: ignore_device,
    default_changed,
    property_changed,
};

unsafe extern "system" fn state_changed(_: *mut Watcher, _: *const u16, _: u32) -> HResult {
    0
}

unsafe extern "system" fn ignore_device(_: *mut Watcher, _: *const u16) -> HResult {
    0
}

unsafe extern "system" fn property_changed(_: *mut Watcher, _: *const u16, _: PropertyKey) -> HResult {
    0
}

unsafe extern "system" fn query_interface(this: *mut Watcher, iid: *const Guid, out: *mut *mut c_void) -> HResult {
    if *iid == IID_UNKNOWN || *iid == IID_NOTIFICATION_CLIENT {
        add_ref(this);
        *out = this as *mut c_void;
        0
    } else {
        *out = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn add_ref(this: *mut Watcher) -> u32 {
    (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: *mut Watcher) -> u32 {
    let left = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        drop(Box::from_raw(this));
    }
    left
}

unsafe extern "system" fn default_changed(this: *mut Watcher, flow: u32, role: u32, _id: *const u16) -> HResult {
    if flow == RENDER && role == CONSOLE {
        (*this).changed.store(true, Ordering::Release);
        (*this).wake.set();
    }
    0
}

/// Registered while alive: raises `changed` and sets `wake` on a new default output.
pub struct DefaultOutputWatch {
    enumerator: Enumerator,
    watcher: *mut Watcher,
}

impl DefaultOutputWatch {
    pub fn new(enumerator: Enumerator, changed: Arc<AtomicBool>, wake: Arc<Event>) -> Result<Self, String> {
        let watcher = Box::into_raw(Box::new(Watcher { vtbl: &VTBL, refs: AtomicU32::new(1), changed, wake }));
        match enumerator.register(watcher as *mut c_void) {
            Ok(()) => Ok(DefaultOutputWatch { enumerator, watcher }),
            Err(e) => {
                unsafe { release(watcher) };
                Err(e)
            }
        }
    }

    pub fn enumerator(&self) -> &Enumerator {
        &self.enumerator
    }
}

impl Drop for DefaultOutputWatch {
    fn drop(&mut self) {
        self.enumerator.unregister(self.watcher as *mut c_void);
        unsafe { release(self.watcher) };
    }
}
