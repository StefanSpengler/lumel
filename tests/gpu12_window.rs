//! The window's path on Direct3D 12 shows the menus: a window of our own, far
//! off every screen (never focused, not on the taskbar), gets the menu world
//! with its UI and text presented into it, and what Windows prints of that
//! window (`PrintWindow`, this window alone, never the screen) is the
//! headless picture of the same with the CPU's UI over it. A PC without a
//! graphics card with Direct3D 12 skips.

#![cfg(windows)]

use lumel::control::Player;
use lumel::game::Game;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{Pane, RenderSettings};
use lumel::sys::win32::{CreateWindowExW, DestroyWindow, GetModuleHandleW, Hwnd, WS_POPUP};
use lumel::text::Glyphs;
use lumel::ui::{self, Ui, UiState, Values};
use std::ffi::c_void;

const W: usize = 640;
const H: usize = 360;

#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    x_per_meter: i32,
    y_per_meter: i32,
    used: u32,
    important: u32,
    colors: [u32; 1],
}

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: Hwnd, dc: *mut c_void, flags: u32) -> i32;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
}

/// Not on the taskbar, never focused.
const WS_EX_TOOLWINDOW: u32 = 0x80;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SW_SHOWNOACTIVATE: i32 = 4;

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: *mut c_void) -> *mut c_void;
    fn CreateDIBSection(
        dc: *mut c_void,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(dc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    fn DeleteDC(dc: *mut c_void) -> i32;
}

/// What Windows prints of `hwnd` (its whole content, as the compositor has it), as `0x00RRGGBB`.
fn print(hwnd: Hwnd) -> Option<Vec<u32>> {
    let info = BitmapInfo {
        size: 40,
        width: W as i32,
        height: -(H as i32),
        planes: 1,
        bits: 32,
        compression: 0,
        image_size: 0,
        x_per_meter: 0,
        y_per_meter: 0,
        used: 0,
        important: 0,
        colors: [0],
    };
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
        assert!(!bitmap.is_null(), "a bitmap to print into");
        let old = SelectObject(dc, bitmap);
        // PW_RENDERFULLCONTENT: what Direct3D presented, too.
        let printed = PrintWindow(hwnd, dc, 2);
        let pixels = std::slice::from_raw_parts(bits as *const u32, W * H).iter().map(|p| p & 0xff_ffff).collect();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        (printed != 0).then_some(pixels)
    }
}

/// The menu world after one step, its camera, and its menu and HUD (every screen shown) laid out.
fn menu() -> (Game, Pane, ui::Frame) {
    let path = "scenes/menu.scene";
    let (scene_file, _, textures) = lumel::scene_file::read_with_images(path).unwrap();
    let game = Game::from_scene_file_with(&scene_file, std::path::Path::new("scenes"), &textures).unwrap();
    let mut player = Player::new(game.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    let pane = Pane::full(game.view(&player));
    let ui = Ui::read(&["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()]).unwrap();
    let state = UiState::start(&ui);
    let laid = ui::layout(&ui, &state, (W, H), &Values::default());
    let frame = ui::frame(&ui, &state, &laid);
    (game, pane, frame)
}

#[test]
fn a_direct3d_12_window_shows_the_menus_as_drawn_headless() {
    match D3d12Renderer::headless(16, 16, RenderSettings::default(), false) {
        Ok(gpu) if !gpu.software() => {}
        _ => {
            eprintln!("skipped: no graphics card with Direct3D 12 here");
            return;
        }
    }
    let (game, pane, frame) = menu();
    assert!(frame.parts.iter().any(|p| matches!(p, ui::Part::Text(_))), "the menu has text");
    // The headless frame, with the CPU's UI rule (`ui/draw.rs`) over it.
    let mut headless = D3d12Renderer::headless(W, H, RenderSettings::default(), false).unwrap();
    headless.render_panes(game.scene(), &[pane], 0.0).unwrap();
    let mut expected = headless.pixels().unwrap();
    drop(headless);
    ui::draw_frame(&frame, &mut expected, W, H, &mut Glyphs::default());

    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let null = std::ptr::null_mut();
    // Far off every screen, never focused and not on the taskbar: Windows
    // prints only a window it composes, so it is shown where no one sees it.
    let (x, y, style) = (-32000, -32000, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE);
    let (w, h) = (W as i32, H as i32);
    let hwnd = unsafe {
        CreateWindowExW(style, class.as_ptr(), class.as_ptr(), WS_POPUP, x, y, w, h, null, null, instance, null)
    };
    assert!(!hwnd.is_null(), "an off-screen window opens");
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    // SAFETY: the window is destroyed only after the renderer drops.
    let mut gpu = unsafe { D3d12Renderer::for_window(hwnd, W, H, RenderSettings::default(), false) }.unwrap();
    let mut glyphs = Glyphs::default();
    let mut drawn = Vec::new();
    // A few frames, as the window shows them; then the compositor has the last.
    for _ in 0..3 {
        gpu.render_panes(game.scene(), &[pane], 0.0).unwrap();
        gpu.draw_ui(&frame, &mut glyphs).unwrap();
        drawn = gpu.pixels().unwrap();
        gpu.present(false).unwrap();
    }
    gpu.finish().unwrap();
    let mut printed = None;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        printed = print(hwnd);
        if printed.as_ref().is_some_and(|p| lumel::compare::compare(&expected, p, W, 3).different == 0) {
            break;
        }
    }
    drop(gpu);
    unsafe { DestroyWindow(hwnd) };

    let d = lumel::compare::compare(&expected, &drawn, W, 3);
    assert_eq!(d.different, 0, "Direct3D 12 drew the menu differently: {} pixels, max {}", d.different, d.max);
    let printed = printed.expect("Windows printed the window");
    let blank = printed.iter().all(|&p| p == printed[0]);
    assert!(!blank, "the window printed one color: {:06x}", printed[0]);
    let d = lumel::compare::compare(&expected, &printed, W, 3);
    assert_eq!(d.different, 0, "the window shows other pixels: {} differ, max {}, at {:?}", d.different, d.max, d.area);
}
