//! `lumel edit`: the studio in its own window, drawn on the graphics card
//! (through Direct3D 11, or 12 with `--d3d12`; its play window too).
//! Window messages become one [`Input`] per fixed step (60 a second, the
//! same steps a run file makes); each frame draws the studio once. With no
//! scene named it opens the last one with its view camera and panel sizes
//! (`prefs.rs`), else `scenes/demo.scene`. Closing with unsaved edits asks
//! once in the output panel: a second close discards them. Play "in a
//! separate window" opens a game window beside the studio: it takes the
//! game's keys and mouse while the studio stays usable; Stop (or closing
//! it, or Escape there) closes it.

use super::input::{self, Input, Key};
use super::prefs::Prefs;
use super::Studio;
use crate::cli::{Backend, Cli};
use crate::os_window::{Event, Window};
use lumel::control::STEP;
use lumel::gpu::{GpuOptions, GpuRenderer};
use lumel::gpu12::{D3d12Renderer, WindowCard};
use lumel::render::RenderSettings;
use lumel::sys::win32::vk;
use std::time::Instant;

/// Makes a window's renderer: for the window, at its size, with these settings.
/// The window must outlive it.
type Make<'a, G> = &'a dyn Fn(*mut std::ffi::c_void, (usize, usize), RenderSettings) -> Result<G, String>;

/// The separate play window: its renderer first, so it drops before the window.
struct GameWindow<G> {
    gpu: G,
    window: Window,
    /// Fly keys held, the right button down, mouse counts since the last step.
    held: u8,
    right: bool,
    look: [i32; 2],
}

impl<G: WindowCard> GameWindow<G> {
    fn open(studio: &Studio, make: Make<G>) -> Result<GameWindow<G>, String> {
        let (w, h) = super::run::GAME_WINDOW;
        let window = Window::open(&format!("{} - Lumel game", studio.doc.path), w, h)?;
        let (w, h) = window.size();
        // `window` outlives `gpu`: the struct drops `gpu` first.
        let gpu = make(window.hwnd(), (w.max(1), h.max(1)), studio.settings)?;
        Ok(GameWindow { gpu, window, held: 0, right: false, look: [0, 0] })
    }

    /// The window's events: the game's keys and mouse kept for the next step; whether to stop.
    fn events(&mut self) -> Result<bool, String> {
        let mut stop = false;
        for event in self.window.poll(0) {
            match event {
                Event::Close | Event::Key { code: vk::ESCAPE, down: true, .. } => stop = true,
                Event::Key { code: 0x74, down: true, shift: true, .. } => stop = true,
                Event::Key { code, down, .. } => {
                    if let Some(bit) = fly_bit(code) {
                        self.held = if down { self.held | bit } else { self.held & !bit };
                    }
                }
                Event::RawMouse { dx, dy } if self.right => self.look = [self.look[0] + dx, self.look[1] + dy],
                Event::Button { right: true, down } => {
                    self.right = down;
                    self.window.lock_cursor(down);
                }
                Event::Resized { width, height, minimized: false } if width > 0 && height > 0 => {
                    self.gpu.resize(width, height)?
                }
                Event::FocusLost => (self.held, self.right) = (0, false),
                _ => {}
            }
        }
        Ok(stop)
    }

    /// The game's input for one step (the mouse's turn goes to the first step of a frame).
    fn input(&mut self, sensitivity: f32) -> lumel::control::Input {
        let look = std::mem::take(&mut self.look);
        let keys = Input { held: self.held, look, ..Input::default() };
        super::look::game_input(&keys, false, self.right, sensitivity)
    }
}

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
        _ if !ctrl && letter(b'W') => Key::MoveTool,
        _ if !ctrl && letter(b'E') => Key::RotateTool,
        _ if !ctrl && letter(b'R') => Key::ScaleTool,
        vk::UP => Key::Up,
        vk::DOWN => Key::Down,
        vk::LEFT => Key::Left,
        vk::RIGHT => Key::Right,
        vk::RETURN => Key::Enter,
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
    let (width, height) = window.size();
    let mut studio = Studio::open(&scene, super::UI_FILE, (width.max(1), height.max(1)), prefs)?;
    studio.state.dpi = window.dpi().clamp(48, 480);
    let software = matches!(cli.backend(), Backend::Gpu { software: true });
    let debug = std::env::var_os("LUMEL_GPU_DEBUG").is_some();
    // SAFETY (both): `run_on` drops every renderer it makes before its window.
    match cli.d3d12 {
        true => run_on(window, studio, &|hwnd, (w, h), settings| unsafe {
            D3d12Renderer::for_window(hwnd, w, h, settings, software)
        }),
        false => run_on(window, studio, &|hwnd, (w, h), settings| unsafe {
            GpuRenderer::for_window(hwnd, w, h, settings, GpuOptions { software, debug })
        }),
    }
}

/// The studio's whole run in `window`, on renderers `make` makes (one for the window, one per play window).
fn run_on<G: WindowCard>(window: Window, mut studio: Studio, make: Make<G>) -> Result<(), String> {
    let (mut width, mut height) = window.size();
    // `window` outlives `gpu`: `gpu` is declared later, so it drops first.
    let mut gpu = make(window.hwnd(), (width.max(1), height.max(1)), studio.settings)?;
    let mut game_window: Option<GameWindow<G>> = None;
    let mut glyphs = lumel::text::Glyphs::default();
    let mut pending = Input::default();
    let (mut held, mut right, mut high_unit) = (0u8, false, None::<u16>);
    let (mut lag, mut last) = (0.0f32, Instant::now());
    loop {
        for event in window.poll(0) {
            let typing = studio.field_focused();
            if let Some(t) = crate::window::field_typing(&event, || window.clipboard(), &mut high_unit) {
                if typing {
                    pending.typed.push_str(&t);
                }
            }
            match event {
                Event::Close if !studio.may_close() => {}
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
        // The separate play window opens with Play and closes with Stop.
        match (&mut game_window, studio.separate()) {
            (None, true) => match GameWindow::open(&studio, make) {
                Ok(g) => game_window = Some(g),
                Err(e) => {
                    studio.say("error", format!("the game's window: {e}"));
                    studio.stop();
                }
            },
            (Some(_), false) => game_window = None,
            (Some(g), true) => {
                if g.events()? {
                    studio.stop();
                    game_window = None;
                }
            }
            (None, false) => {}
        }
        let now = Instant::now();
        let spent = now - last;
        last = now;
        studio.frame_ms = spent.as_secs_f32() * 1000.0;
        lag = (lag + spent.as_secs_f32()).min(0.25);
        while lag >= STEP {
            pending.held = held;
            if let Some(g) = game_window.as_mut().filter(|_| studio.separate()) {
                studio.play_input = Some(g.input(studio.game.mouse().sensitivity));
            }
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
        if let Some(g) = game_window.as_mut().filter(|g| !g.window.minimized() && studio.separate()) {
            studio.draw_game_gpu(&mut g.gpu)?;
            g.gpu.present(false)?;
        }
        let _ = (width, height);
    }
}
