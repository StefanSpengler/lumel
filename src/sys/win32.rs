//! Win32: making a window, reading its messages (keys, mouse, raw mouse
//! counts, size, close),
//! and how much processor time this process has used. Values from the
//! Windows 10 SDK's `winuser.h`.

use std::ffi::c_void;

pub type Hwnd = *mut c_void;
pub type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

#[repr(C)]
pub struct WndClassExW {
    pub size: u32,
    pub style: u32,
    pub wnd_proc: WndProc,
    pub cls_extra: i32,
    pub wnd_extra: i32,
    pub instance: *mut c_void,
    pub icon: *mut c_void,
    pub cursor: *mut c_void,
    pub background: *mut c_void,
    pub menu_name: *const u16,
    pub class_name: *const u16,
    pub icon_small: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct Msg {
    pub hwnd: Hwnd,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: Point,
    pub private: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}

impl FileTime {
    /// In seconds (file times count 100-nanosecond steps).
    pub fn seconds(self) -> f64 {
        (((self.high as u64) << 32) | self.low as u64) as f64 / 1e7
    }
}

#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassExW(class: *const WndClassExW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    pub fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    pub fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    pub fn TranslateMessage(msg: *const Msg) -> i32;
    pub fn DispatchMessageW(msg: *const Msg) -> isize;
    pub fn MsgWaitForMultipleObjects(
        count: u32,
        handles: *const *mut c_void,
        wait_all: i32,
        milliseconds: u32,
        wake_mask: u32,
    ) -> u32;
    pub fn DestroyWindow(hwnd: Hwnd) -> i32;
    pub fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
    pub fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    pub fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex_style: u32) -> i32;
    pub fn LoadCursorW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    /// `name` may be a resource ID (`MAKEINTRESOURCE`: the number as a pointer); null if there is none.
    pub fn LoadIconW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    pub fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, style: u32) -> i32;
    pub fn SetCapture(hwnd: Hwnd) -> Hwnd;
    pub fn ReleaseCapture() -> i32;
    pub fn IsIconic(hwnd: Hwnd) -> i32;
    pub fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    /// The dots per inch of the screen the window is on (96 is 100%); Windows 10 1607 and later.
    pub fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    /// A key's state as of the message being handled: negative while it is down.
    pub fn GetKeyState(key: i32) -> i16;
    pub fn OpenClipboard(owner: Hwnd) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn GetClipboardData(format: u32) -> *mut c_void;
    pub fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    pub fn RegisterRawInputDevices(devices: *const RawInputDevice, count: u32, size: u32) -> i32;
    pub fn GetRawInputData(input: *mut c_void, command: u32, data: *mut c_void, size: *mut u32, header: u32) -> u32;
    /// Shows (1) or hides (0) the cursor: a counter, shown while it is 0 or more; returns the new count.
    pub fn ShowCursor(show: i32) -> i32;
    /// Keeps the cursor inside `rect` (screen pixels); null frees it.
    pub fn ClipCursor(rect: *const Rect) -> i32;
    pub fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> i32;
    pub fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    pub fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    /// The whole window's place on the screen, frame included.
    pub fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    pub fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    pub fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> *mut c_void;
    pub fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
}

/// `MONITORINFO`: a screen's whole area and the part not under the taskbar.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MonitorInfo {
    pub size: u32,
    pub monitor: Rect,
    pub work: Rect,
    pub flags: u32,
}

/// `GetWindowLongPtrW`'s index of the window's style.
pub const GWL_STYLE: i32 = -16;
/// A window with no frame (fullscreen).
pub const WS_POPUP: u32 = 0x8000_0000;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
/// The frame changed with the style: Windows works out the drawing area again.
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SWP_NOOWNERZORDER: u32 = 0x0200;
/// `MonitorFromWindow`: the screen the window is most on.
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;

/// `RAWINPUTDEVICE`: which device's raw input a window wants.
#[repr(C)]
pub struct RawInputDevice {
    pub usage_page: u16,
    pub usage: u16,
    pub flags: u32,
    pub target: Hwnd,
}

/// `RAWINPUTHEADER`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawInputHeader {
    pub kind: u32,
    pub size: u32,
    pub device: *mut c_void,
    pub wparam: usize,
}

/// `RAWMOUSE`: the mouse's own counts, before pointer speed and acceleration.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawMouse {
    pub flags: u16,
    /// `usButtonFlags` and `usButtonData` (a union with `ulButtons`).
    pub buttons: u32,
    pub raw_buttons: u32,
    pub last_x: i32,
    pub last_y: i32,
    pub extra: u32,
}

/// `RAWINPUT` for a mouse.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawInputMouse {
    pub header: RawInputHeader,
    pub mouse: RawMouse,
}

/// Generic desktop controls, mouse (`HID_USAGE_PAGE_GENERIC`, `HID_USAGE_GENERIC_MOUSE`).
pub const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
pub const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
pub const RID_INPUT: u32 = 0x1000_0003;
pub const RIM_TYPEMOUSE: u32 = 0;
/// `RAWMOUSE::usFlags`: the counts are a position (remote desktop, tablets), not a move.
pub const MOUSE_MOVE_ABSOLUTE: u16 = 0x01;

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    /// Null (or `INVALID_HANDLE_VALUE`) when a GUI program was started with nowhere to write.
    pub fn GetStdHandle(which: u32) -> *mut c_void;
    /// `ATTACH_PARENT_PROCESS`: write to the console of the program that started this one.
    pub fn AttachConsole(process: u32) -> i32;
    pub fn GetCurrentProcess() -> *mut c_void;
    pub fn GetProcessTimes(
        process: *mut c_void,
        creation: *mut FileTime,
        exit: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    pub fn WaitForSingleObjectEx(handle: *mut c_void, milliseconds: u32, alertable: i32) -> u32;
    pub fn QueryPerformanceCounter(count: *mut i64) -> i32;
    pub fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    pub fn CloseHandle(handle: *mut c_void) -> i32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    pub fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    pub fn GlobalUnlock(memory: *mut c_void) -> i32;
    pub fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    pub fn GlobalSize(memory: *mut c_void) -> usize;
    pub fn GetCurrentThread() -> *mut c_void;
    pub fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
}

/// Processor cycles this thread has run so far: unlike the wall clock, time
/// spent waiting, or pushed aside by other programs, doesn't count.
pub fn thread_cycles() -> u64 {
    let mut n = 0;
    // SAFETY: the pseudo handle of this thread and a valid place for the count.
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut n) };
    n
}

/// The clipboard's text format (UTF-16 with a closing NUL), and movable global memory for it.
pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;

/// The clipboard's text, if it holds text (and no other window has it open).
///
/// # Safety
/// `owner` is a live window of this process, or null.
pub unsafe fn clipboard_text(owner: Hwnd) -> Option<String> {
    unsafe {
        if OpenClipboard(owner) == 0 {
            return None;
        }
        let memory = GetClipboardData(CF_UNICODETEXT);
        let mut text = None;
        if !memory.is_null() {
            let at = GlobalLock(memory) as *const u16;
            if !at.is_null() {
                // Up to the closing NUL, never past the block (another program may have left it out).
                let most = GlobalSize(memory) / 2;
                let mut n = 0;
                while n < most && *at.add(n) != 0 {
                    n += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(at, n)));
                GlobalUnlock(memory);
            }
        }
        CloseClipboard();
        text
    }
}

/// Puts `text` on the clipboard; false if Windows refused.
///
/// # Safety
/// `owner` is a live window of this process, or null.
pub unsafe fn set_clipboard_text(owner: Hwnd, text: &str) -> bool {
    let units = wide(text);
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        if memory.is_null() {
            return false;
        }
        let at = GlobalLock(memory) as *mut u16;
        if at.is_null() {
            GlobalFree(memory);
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), at, units.len());
        GlobalUnlock(memory);
        if OpenClipboard(owner) == 0 {
            GlobalFree(memory);
            return false;
        }
        EmptyClipboard();
        // On success the clipboard owns the memory; on failure it is still ours to free.
        let ok = !SetClipboardData(CF_UNICODETEXT, memory).is_null();
        if !ok {
            GlobalFree(memory);
        }
        CloseClipboard();
        ok
    }
}

pub const CS_HREDRAW: u32 = 0x2;
pub const CS_VREDRAW: u32 = 0x1;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
pub const IDC_ARROW: usize = 32512;
/// The icon `lumel export` writes (its `RT_GROUP_ICON` ID).
pub const GAME_ICON: usize = 1;
pub const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
pub const STD_ERROR_HANDLE: u32 = -12i32 as u32;
pub const ATTACH_PARENT_PROCESS: u32 = -1i32 as u32;
/// `MessageBoxW` style: an error icon, OK only.
pub const MB_ICONERROR: u32 = 0x10;
pub const PM_REMOVE: u32 = 0x1;
/// Wake on any message.
pub const QS_ALLINPUT: u32 = 0x04FF;
/// Wait with no time limit.
pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
/// The window moved to a screen with another scale: `wparam`'s low word is the new DPI.
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
/// A typed character (from `TranslateMessage`): one UTF-16 unit in `wparam`.
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_INPUT: u32 = 0x00FF;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const WM_XBUTTONUP: u32 = 0x020C;
/// One notch of the scroll wheel in `WM_MOUSEWHEEL`'s delta.
pub const WHEEL_DELTA: i32 = 120;
pub const SIZE_MINIMIZED: usize = 1;

/// Virtual-key codes for the keys the app uses.
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    /// Alt.
    pub const MENU: u32 = 0x12;
    pub const ESCAPE: u32 = 0x1B;
    pub const SPACE: u32 = 0x20;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const INSERT: u32 = 0x2D;
    pub const DELETE: u32 = 0x2E;
    pub const F2: u32 = 0x71;
    /// Letter keys are their capital ASCII code.
    pub const fn letter(c: u8) -> u32 {
        c as u32
    }
}

/// UTF-16 with a closing NUL, for the `W` functions.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Processor time this process has used so far (user + kernel), in seconds.
pub fn process_cpu_seconds() -> f64 {
    let (mut c, mut e, mut k, mut u) = Default::default();
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    if ok == 0 {
        0.0
    } else {
        k.seconds() + u.seconds()
    }
}

/// The high-resolution clock DXGI's frame statistics use, in ticks.
pub fn qpc_now() -> i64 {
    let mut t = 0;
    unsafe { QueryPerformanceCounter(&mut t) };
    t
}

/// Milliseconds between two [`qpc_now`] ticks.
pub fn qpc_ms(from: i64, to: i64) -> f64 {
    let mut f = 0;
    unsafe { QueryPerformanceFrequency(&mut f) };
    (to - from) as f64 * 1000.0 / f.max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn raw_input_structs_have_the_sdks_sizes_and_offsets() {
        // winuser.h on 64-bit Windows: RAWINPUTDEVICE 16, RAWINPUTHEADER 24, RAWMOUSE 24.
        assert_eq!(std::mem::size_of::<RawInputDevice>(), 16);
        assert_eq!(std::mem::size_of::<RawInputHeader>(), 24);
        assert_eq!(std::mem::size_of::<RawInputMouse>(), 48);
        assert_eq!(std::mem::offset_of!(RawMouse, last_x), 12);
    }
}
