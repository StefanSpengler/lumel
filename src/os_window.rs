//! The app's window, made with the Win32 API directly (no window library):
//! opens it, turns its messages into [`Event`]s (the mouse's raw counts
//! too, from `WM_INPUT`), and closes it. Windows only.

use lumel::sys::win32::*;
use std::cell::RefCell;
use std::ptr::{null, null_mut};

/// Something that happened to the window since the last [`Window::poll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A key went down or up. `repeat` = held down and repeating; `shift`
    /// and `ctrl`: held as it went down (for a text field's edit keys).
    Key { code: u32, down: bool, repeat: bool, shift: bool, ctrl: bool },
    /// The mouse moved; client-area pixels.
    Mouse { x: i32, y: i32 },
    /// The mouse itself moved by these counts (raw input: no pointer speed
    /// or acceleration, and it goes on at the screen's edge). Right and down are positive.
    RawMouse { dx: i32, dy: i32 },
    /// A mouse button (left or right) went down or up.
    Button { right: bool, down: bool },
    /// Another mouse button went down or up: 2 middle, 3 and 4 the side buttons.
    OtherButton { button: u8, down: bool },
    /// The scroll wheel turned: 120 a notch, away from the user positive.
    Wheel { delta: i32 },
    /// The client area's new size; zero when minimized.
    Resized { width: usize, height: usize, minimized: bool },
    /// The window moved to a screen with another display scale: its dots per inch (96 is 100%).
    Dpi { dpi: u16 },
    /// A character was typed: one UTF-16 unit (a character past U+FFFF comes as two).
    Char { unit: u16 },
    /// The X button or Alt+F4. The window stays open until the app drops it.
    Close,
    /// Another window took the keyboard: held keys no longer report going up.
    FocusLost,
    /// The window has the keyboard (again).
    FocusGained,
}

/// `wparam`'s flags of the mouse buttons still down (left, right, middle, side 1 and 2).
const MK_BUTTONS: usize = 0x0001 | 0x0002 | 0x0010 | 0x0020 | 0x0040;
const WM_SETFOCUS: u32 = 0x0007;

const WM_SYSCOMMAND: u32 = 0x0112;
const SC_KEYMENU: usize = 0xF100;

thread_local! {
    /// Messages arrive in `wnd_proc`, called by Windows inside `DispatchMessageW`, each with the
    /// window it is for (the studio has its window and, while a game plays apart, the game's).
    static EVENTS: RefCell<Vec<(Hwnd, Event)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    let low = (lparam & 0xffff) as i16 as i32;
    let high = ((lparam >> 16) & 0xffff) as i16 as i32;
    let event = match msg {
        WM_CLOSE => Some(Event::Close),
        WM_SIZE => Some(Event::Resized {
            width: low.max(0) as usize,
            height: high.max(0) as usize,
            minimized: wparam == SIZE_MINIMIZED,
        }),
        WM_DPICHANGED => Some(Event::Dpi { dpi: (wparam & 0xffff) as u16 }),
        WM_CHAR => Some(Event::Char { unit: wparam as u16 }),
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(Event::Key {
            code: wparam as u32,
            down: true,
            repeat: lparam & (1 << 30) != 0,
            // As of this message: Windows keeps the keys' state message by message.
            shift: GetKeyState(vk::SHIFT as i32) < 0,
            // AltGr (typing ą, ż, @ on many layouts) holds Ctrl and Alt: that is no Ctrl shortcut.
            ctrl: GetKeyState(vk::CONTROL as i32) < 0 && GetKeyState(vk::MENU as i32) >= 0,
        }),
        WM_KEYUP | WM_SYSKEYUP => {
            Some(Event::Key { code: wparam as u32, down: false, repeat: false, shift: false, ctrl: false })
        }
        WM_MOUSEMOVE => Some(Event::Mouse { x: low, y: high }),
        WM_INPUT => raw_mouse(lparam),
        // Any button down keeps the mouse's messages coming outside the window,
        // so its release is never lost; the capture ends when the last one goes up.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            SetCapture(hwnd);
            Some(button_event(msg, wparam, true))
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            if wparam & MK_BUTTONS == 0 {
                ReleaseCapture();
            }
            Some(button_event(msg, wparam, false))
        }
        WM_MOUSEWHEEL => Some(Event::Wheel { delta: ((wparam >> 16) & 0xffff) as u16 as i16 as i32 }),
        WM_KILLFOCUS => Some(Event::FocusLost),
        WM_SETFOCUS => Some(Event::FocusGained),
        _ => None,
    };
    if let Some(e) = event {
        EVENTS.with(|q| q.borrow_mut().push((hwnd, e)));
    }
    match msg {
        // The app decides when to close, so it can save a recording first.
        WM_CLOSE => 0,
        // The graphics card paints every pixel; erasing first would flicker.
        WM_ERASEBKGND => 1,
        // A lone Alt would open the (empty) window menu and freeze the frame loop.
        WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU => 0,
        // Side buttons: handled, so Windows doesn't also send "back" and "forward".
        WM_XBUTTONDOWN | WM_XBUTTONUP => 1,
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// A button message's event.
fn button_event(msg: u32, wparam: usize, down: bool) -> Event {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => Event::Button { right: false, down },
        WM_RBUTTONDOWN | WM_RBUTTONUP => Event::Button { right: true, down },
        WM_MBUTTONDOWN | WM_MBUTTONUP => Event::OtherButton { button: 2, down },
        _ => Event::OtherButton { button: if (wparam >> 16) & 0xffff == 2 { 4 } else { 3 }, down },
    }
}

/// The mouse's move in a `WM_INPUT` message, if it is a mouse that moved.
unsafe fn raw_mouse(handle: isize) -> Option<Event> {
    let mut input = std::mem::MaybeUninit::<RawInputMouse>::zeroed();
    let mut size = std::mem::size_of::<RawInputMouse>() as u32;
    let header = std::mem::size_of::<RawInputHeader>() as u32;
    let read = GetRawInputData(handle as *mut _, RID_INPUT, input.as_mut_ptr().cast(), &mut size, header);
    // A keyboard's or another device's input is smaller or larger: not ours.
    if read == u32::MAX || read < std::mem::size_of::<RawInputMouse>() as u32 {
        return None;
    }
    let input = input.assume_init();
    let m = input.mouse;
    let moved = input.header.kind == RIM_TYPEMOUSE && m.flags & MOUSE_MOVE_ABSOLUTE == 0;
    (moved && (m.last_x, m.last_y) != (0, 0)).then_some(Event::RawMouse { dx: m.last_x, dy: m.last_y })
}

pub struct Window {
    hwnd: Hwnd,
    /// The cursor is hidden and kept inside the window (a scene's `cursor locked`).
    locked: std::cell::Cell<bool>,
    /// While fullscreen: where the framed window was, to go back to.
    framed: std::cell::Cell<Option<Rect>>,
}

impl Window {
    /// Opens a window whose drawing area is `width` x `height` pixels.
    pub fn open(title: &str, width: usize, height: usize) -> Result<Window, String> {
        let class = wide("lumel");
        unsafe {
            // Real pixels on scaled monitors, so the picture isn't stretched and blurred.
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = GetModuleHandleW(null());
            let wc = WndClassExW {
                size: std::mem::size_of::<WndClassExW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                wnd_proc,
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                // A game made by `lumel export` has its icon; lumel.exe has none (null: Windows' default).
                icon: LoadIconW(instance, GAME_ICON as *const u16),
                cursor: LoadCursorW(null_mut(), IDC_ARROW as *const u16),
                background: null_mut(),
                menu_name: null(),
                class_name: class.as_ptr(),
                icon_small: null_mut(),
            };
            // A second window in the same process finds the class already registered; that's fine.
            RegisterClassExW(&wc);
            let mut rect = Rect { left: 0, top: 0, right: width as i32, bottom: height as i32 };
            AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide(title).as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err("can't open a window".to_string());
            }
            // The mouse's own counts, sent to whichever of the app's windows has the keyboard
            // (if Windows refuses, looking falls back to the pointer's pixels).
            let mouse = RawInputDevice {
                usage_page: HID_USAGE_PAGE_GENERIC,
                usage: HID_USAGE_GENERIC_MOUSE,
                flags: 0,
                target: null_mut(),
            };
            RegisterRawInputDevices(&mouse, 1, std::mem::size_of::<RawInputDevice>() as u32);
            Ok(Window { hwnd, locked: std::cell::Cell::new(false), framed: std::cell::Cell::new(None) })
        }
    }

    /// Hides the cursor and keeps it inside the drawing area (`true`), or
    /// gives it back. Called every frame: the clip follows a moved window.
    pub fn lock_cursor(&self, lock: bool) {
        let changed = lock != self.locked.get();
        if changed {
            self.locked.set(lock);
            unsafe { ShowCursor(i32::from(!lock)) };
        }
        unsafe {
            if !lock {
                if changed {
                    ClipCursor(null());
                }
                return;
            }
            let mut r = Rect::default();
            GetClientRect(self.hwnd, &mut r);
            let (mut a, mut b) = (Point { x: r.left, y: r.top }, Point { x: r.right, y: r.bottom });
            ClientToScreen(self.hwnd, &mut a);
            ClientToScreen(self.hwnd, &mut b);
            ClipCursor(&Rect { left: a.x, top: a.y, right: b.x, bottom: b.y });
        }
    }

    pub fn hwnd(&self) -> Hwnd {
        self.hwnd
    }

    /// Covers the whole screen it is most on, borderless (`true`), or goes
    /// back to its frame where it was. Its size changes come as `Resized`.
    pub fn set_fullscreen(&self, on: bool) {
        if on == self.framed.get().is_some() {
            return;
        }
        // SAFETY: `hwnd` is this window, open until it drops; the rects are ours.
        unsafe {
            let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED;
            if on {
                let mut was = Rect::default();
                GetWindowRect(self.hwnd, &mut was);
                let mut screen =
                    MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, ..MonitorInfo::default() };
                if GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut screen) == 0 {
                    return;
                }
                self.framed.set(Some(was));
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as isize);
                let m = screen.monitor;
                SetWindowPos(self.hwnd, null_mut(), m.left, m.top, m.right - m.left, m.bottom - m.top, flags);
            } else if let Some(r) = self.framed.take() {
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE) as isize);
                SetWindowPos(self.hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
            }
        }
    }

    /// Makes the drawing area `width` by `height` pixels (fullscreen: the size it comes back to).
    pub fn set_size(&self, width: usize, height: usize) {
        let mut rect = Rect { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        // SAFETY: as above.
        unsafe {
            AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0);
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            match self.framed.get() {
                Some(r) => self.framed.set(Some(Rect { right: r.left + w, bottom: r.top + h, ..r })),
                None => {
                    SetWindowPos(self.hwnd, null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    }

    /// The drawing area's size in pixels.
    pub fn size(&self) -> (usize, usize) {
        let mut r = Rect::default();
        unsafe { GetClientRect(self.hwnd, &mut r) };
        ((r.right - r.left).max(0) as usize, (r.bottom - r.top).max(0) as usize)
    }

    /// The clipboard's text, if it holds text.
    pub fn clipboard(&self) -> Option<String> {
        // SAFETY: `hwnd` is this window, open until it drops.
        unsafe { clipboard_text(self.hwnd) }
    }

    /// Puts `text` on the clipboard.
    pub fn set_clipboard(&self, text: &str) -> bool {
        // SAFETY: as above.
        unsafe { set_clipboard_text(self.hwnd, text) }
    }

    /// The dots per inch of the screen the window is on (96 is 100%).
    pub fn dpi(&self) -> u16 {
        unsafe { GetDpiForWindow(self.hwnd) as u16 }
    }

    pub fn minimized(&self) -> bool {
        unsafe { IsIconic(self.hwnd) != 0 }
    }

    pub fn set_title(&self, title: &str) {
        unsafe { SetWindowTextW(self.hwnd, wide(title).as_ptr()) };
    }

    /// Handles every waiting message and returns what happened. It first
    /// sleeps until a message arrives or `wait_ms` pass (0: don't sleep,
    /// [`INFINITE`]: no limit), so a minimized window costs no processor time.
    pub fn poll(&self, wait_ms: u32) -> Vec<Event> {
        unsafe {
            if wait_ms > 0 {
                MsgWaitForMultipleObjects(0, null(), 0, wait_ms, QS_ALLINPUT);
            }
            let mut msg: Msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // This window's events; another window's wait for its own poll.
        EVENTS.with(|q| {
            let mut q = q.borrow_mut();
            let (mine, others): (Vec<_>, Vec<_>) = q.drain(..).partition(|(h, _)| *h == self.hwnd);
            *q = others;
            mine.into_iter().map(|(_, e)| e).collect()
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.lock_cursor(false);
        unsafe { DestroyWindow(self.hwnd) };
        // DestroyWindow queues a few last messages; handle them so nothing is left behind.
        let _ = self.poll(0);
    }
}
