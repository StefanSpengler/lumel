//! `lumel edit`: the studio in its own window, drawn on the graphics card.
//! Window messages become one [`Input`] per fixed step (60 a second, the
//! same steps a run file makes); each frame draws the studio once. With no
//! scene named it opens the last one with its view camera and panel sizes
//! (`prefs.rs`), else `scenes/demo.scene`. Closing with unsaved edits asks
//! once in the output panel: a second close discards them.

use super::input::{self, Input, Key};
use super::prefs::Prefs;
use super::Studio;
use crate::cli::Cli;
use crate::os_window::{Event, Window};
use lumel::control::STEP;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::sys::win32::vk;
use std::time::Instant;

/// The scene opened when none is named and none was open last time.
const FIRST_SCENE: &str = "scenes/demo.scene";

/// The shortcut a key going down is, if any.
fn shortcut(code: u32, ctrl: bool, shift: bool) -> Option<Key> {
    const F5: u32 = 0x74;
    const F10: u32 = 0x79;
    let letter = |c: u8| code == vk::letter(c);
    Some(match code {
        _ if ctrl && letter(b'S') => Key::Save,
        _ if ctrl && letter(b'Z') && shift => Key::Redo,
        _ if ctrl && letter(b'Z') => Key::Undo,
        _ if ctrl && letter(b'Y') => Key::Redo,
        _ if ctrl && letter(b'F') => Key::Find,
        _ if ctrl && letter(b'A') => Key::SelectAll,
        vk::ESCAPE => Key::Escape,
        F5 if shift => Key::Stop,
        F5 => Key::Play,
        F10 => Key::Step,
        _ if !ctrl && letter(b'F') => Key::Frame,
        _ => return None,
    })
}

/// The fly key a key code is.
fn fly_bit(code: u32) -> Option<u8> {
    let letter = |c: u8| code == vk::letter(c);
    Some(match code {
        _ if letter(b'W') => input::W,
        _ if letter(b'A') => input::A,
        _ if letter(b'S') => input::S,
        _ if letter(b'D') => input::D,
        _ if letter(b'E') => input::UP,
        vk::SPACE => input::UP,
        _ if letter(b'Q') => input::DOWN,
        vk::SHIFT => input::FAST,
        _ => return None,
    })
}

pub fn run(path: Option<&str>, cli: &Cli) -> Result<(), String> {
    let mut prefs = Prefs::load();
    let last = prefs.scene.clone().filter(|p| std::path::Path::new(p).exists());
    let scene = match path {
        Some(p) => p.to_string(),
        None => last.clone().unwrap_or_else(|| FIRST_SCENE.to_string()),
    };
    if last.as_deref() != Some(scene.as_str()) {
        // The saved view camera belongs to the scene it was saved with.
        prefs.camera = None;
    }
    let window = Window::open(&format!("{scene} - Lumel studio"), cli.width.max(1600), cli.height.max(900))?;
    let (mut width, mut height) = window.size();
    let mut studio = Studio::open(&scene, super::UI_FILE, (width.max(1), height.max(1)), prefs)?;
    studio.state.dpi = window.dpi().clamp(48, 480);
    let options = GpuOptions { software: false, debug: std::env::var_os("LUMEL_GPU_DEBUG").is_some() };
    // SAFETY: `window` outlives `gpu`: `gpu` is declared later, so it drops first.
    let mut gpu =
        unsafe { GpuRenderer::for_window(window.hwnd(), width.max(1), height.max(1), studio.settings, options)? };
    let mut glyphs = lumel::text::Glyphs::default();
    let mut pending = Input::default();
    let (mut held, mut right, mut high_unit) = (0u8, false, None::<u16>);
    let (mut lag, mut last) = (0.0f32, Instant::now());
    let mut asked_close = false;
    loop {
        for event in window.poll(0) {
            let typing = studio.field_focused();
            if let Some(t) = crate::window::field_typing(&event, || window.clipboard(), &mut high_unit) {
                if typing {
                    pending.typed.push_str(&t);
                }
            }
            match event {
                Event::Close if studio.doc.dirty() && !asked_close => {
                    asked_close = true;
                    studio
                        .say("warning", "Unsaved edits: Ctrl+S saves them; close again to leave without saving".into());
                }
                Event::Close => {
                    studio.prefs.camera = Some((studio.camera.position, studio.camera.yaw, studio.camera.pitch));
                    if let Err(e) = studio.prefs.save() {
                        eprintln!("{e}");
                    }
                    return Ok(());
                }
                Event::Key { code, down: true, shift, ctrl, .. } => {
                    if let Some(k) = shortcut(code, ctrl, shift) {
                        pending.keys.push(k);
                    }
                    if let Some(bit) = fly_bit(code).filter(|_| !ctrl) {
                        held |= bit;
                    }
                    pending.ctrl = ctrl;
                    pending.shift = shift;
                }
                Event::Key { code, down: false, .. } => {
                    if let Some(bit) = fly_bit(code) {
                        held &= !bit;
                    }
                }
                Event::Mouse { x, y } => {
                    pending.pointer = Some([x.clamp(-32000, 32000) as i16, y.clamp(-32000, 32000) as i16])
                }
                Event::RawMouse { dx, dy } if right => pending.look = [pending.look[0] + dx, pending.look[1] + dy],
                Event::Button { right: false, down } => {
                    if down {
                        pending.click = true;
                    } else {
                        pending.release = true;
                    }
                }
                Event::Button { right: true, down } => {
                    right = down;
                    if down {
                        pending.right_down = true;
                    } else {
                        pending.right_up = true;
                    }
                    window.lock_cursor(down);
                }
                Event::Wheel { delta } => pending.wheel += (delta / 120) as i16,
                Event::Resized { width: w, height: h, minimized: false } if w > 0 && h > 0 => {
                    (width, height) = (w, h);
                    gpu.resize(w, h)?;
                    pending.resize = Some((w, h));
                }
                Event::Dpi { dpi } => studio.state.dpi = dpi.clamp(48, 480),
                Event::FocusLost => held = 0,
                _ => {}
            }
        }
        let now = Instant::now();
        let spent = now - last;
        last = now;
        studio.frame_ms = spent.as_secs_f32() * 1000.0;
        lag = (lag + spent.as_secs_f32()).min(0.25);
        while lag >= STEP {
            pending.held = held;
            let input = std::mem::take(&mut pending);
            studio.step(&input);
            // Modifiers stay as they are until a key changes them.
            (pending.ctrl, pending.shift) = (input.ctrl, input.shift);
            lag -= STEP;
        }
        let title = format!("{}{} - Lumel studio", studio.doc.path, if studio.doc.dirty() { " (unsaved)" } else { "" });
        window.set_title(&title);
        if !window.minimized() {
            studio.draw_gpu(&mut gpu, &mut glyphs)?;
            gpu.present(true)?;
        }
        let _ = (width, height);
    }
}
