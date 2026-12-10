//! COM basics: result codes, interface ids, and [`Com`], an owned interface
//! pointer. A COM object is a pointer to a table of functions; a method is
//! called by its slot in that table (slot numbers come from the SDK headers,
//! counting inherited methods first). [`Com`] releases its reference when
//! dropped, so nothing leaks and nothing is freed twice; never during an
//! [`alone`] call on another thread (why: there).

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::RwLock;

/// A COM result: negative means failure.
pub type HResult = i32;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// Turns a failed result into a message naming the call that failed.
pub fn check(hr: HResult, what: &str) -> Result<(), String> {
    if hr >= 0 {
        Ok(())
    } else {
        Err(format!("{what} failed (error 0x{:08X})", hr as u32))
    }
}

/// Calls method `slot` of a [`Com`] with the given argument types:
/// `com_call!(com, 7, fn(u32) -> HResult, 5)`. Use inside `unsafe`.
#[macro_export]
macro_rules! com_call {
    ($com:expr, $slot:expr, fn($($ty:ty),* $(,)?) -> $ret:ty $(, $arg:expr)* $(,)?) => {{
        let f: unsafe extern "system" fn(*mut ::std::ffi::c_void $(, $ty)*) -> $ret = $com.method($slot);
        f($com.as_raw() $(, $arg)*)
    }};
}

/// One owned reference to a COM interface.
pub struct Com(NonNull<c_void>);

/// References this process holds through [`Com`] right now (leak tests watch it).
static LIVE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// How many [`Com`] references are held right now: devices, resources, views,
/// shaders and the rest. A number that climbs while nothing new is kept is a leak.
pub fn live() -> isize {
    LIVE.load(std::sync::atomic::Ordering::Relaxed)
}

fn count(n: isize) {
    LIVE.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

/// Held shared by every [`Com`] release and [`beside`] call, and by [`alone`] by itself.
static RELEASES: RwLock<()> = RwLock::new(());

/// Runs `f` while no [`Com`] is let go, and no [`beside`] call runs, on any
/// other thread. For calls a driver leaves unsafe beside those: NVIDIA's
/// Direct3D 12 driver (576.02, with the NVIDIA App's overlay loaded into the
/// process) keeps a pointer per device that making a command queue sets and
/// letting that queue go clears, unlocked, while making or letting go of a
/// resource on another thread reads it twice; cleared in between, the second
/// read is null and the process dies. A process gets one device per card, so
/// renderers on several threads share it (`tests/gpu12_threads.rs`).
/// `f` must not let go of a [`Com`]: that would wait for this call.
pub fn alone<T>(f: impl FnOnce() -> T) -> T {
    let _alone = RELEASES.write().unwrap_or_else(|e| e.into_inner());
    f()
}

/// Runs `f` beside releases and other `beside` calls, never during an [`alone`] one.
pub fn beside<T>(f: impl FnOnce() -> T) -> T {
    let _beside = RELEASES.read().unwrap_or_else(|e| e.into_inner());
    f()
}

// Direct3D 12 devices and resources, and DXGI objects, may be used from any thread.
unsafe impl Send for Com {}

impl Com {
    /// Takes over a reference handed out through an out pointer; `None` for null.
    ///
    /// # Safety
    /// `raw` must be null or a COM interface pointer whose reference the caller owns.
    pub unsafe fn from_raw(raw: *mut c_void) -> Option<Com> {
        NonNull::new(raw).map(|p| {
            count(1);
            Com(p)
        })
    }

    pub fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    /// The function in slot `index` of this interface's table.
    ///
    /// # Safety
    /// `F` must be the exact `extern "system"` function type of that slot.
    pub unsafe fn method<F: Copy>(&self, index: usize) -> F {
        assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<usize>(), "a COM method is one function pointer");
        let table = *(self.0.as_ptr() as *const *const usize);
        std::mem::transmute_copy(&*table.add(index))
    }

    /// Asks the object for another of its interfaces (`QueryInterface`).
    pub fn query(&self, iid: &Guid) -> Result<Com, String> {
        let mut out = std::ptr::null_mut();
        unsafe {
            check(com_call!(self, 0, fn(*const Guid, *mut *mut c_void) -> HResult, iid, &mut out), "QueryInterface")?;
            Com::from_raw(out).ok_or_else(|| "QueryInterface gave nothing".to_string())
        }
    }

    /// Lets go of this reference inside [`alone`] (a command queue's).
    pub fn release_alone(self) {
        alone(|| unsafe { com_call!(self, 2, fn() -> u32) });
        count(-1);
        std::mem::forget(self);
    }
}

impl Clone for Com {
    fn clone(&self) -> Self {
        unsafe { com_call!(self, 1, fn() -> u32) };
        count(1);
        Com(self.0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        beside(|| unsafe { com_call!(self, 2, fn() -> u32) });
        count(-1);
    }
}

/// Runs `f` with an out pointer and wraps what it wrote, for the many
/// `Create...(..., &mut out)` calls.
pub fn create(what: &str, f: impl FnOnce(*mut *mut c_void) -> HResult) -> Result<Com, String> {
    let mut out = std::ptr::null_mut();
    check(f(&mut out), what)?;
    unsafe { Com::from_raw(out) }.ok_or_else(|| format!("{what} gave nothing"))
}
