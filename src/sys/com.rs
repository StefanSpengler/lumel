//! COM basics: result codes, interface ids, and [`Com`], an owned interface
//! pointer. A COM object is a pointer to a table of functions; a method is
//! called by its slot in that table (slot numbers come from the SDK headers,
//! counting inherited methods first). [`Com`] releases its reference when
//! dropped, so nothing leaks and nothing is freed twice.

use std::ffi::c_void;
use std::ptr::NonNull;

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
        unsafe { com_call!(self, 2, fn() -> u32) };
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
