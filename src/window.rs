//! The interactive window: turns keys and mouse into one input per fixed
//! step, moves the player exactly as `lumel play` does, and shows each
//! frame blended between the last two steps so motion stays smooth at any
//! frame rate. R records the steps to a script that `play` replays exactly.
//! A scene file given with `--scene FILE.scene` reloads when it changes (`live`).
//! Every key is also listed in `cli::USAGE` and docs/guide.md; keep the three in step.
//! In a game made by `lumel export` (a pack is mounted) the window is the
//! game's: its name as the title, and none of the dev tools (the toggle
//! keys, R, F2, live reload, the stats title); the scene's binds work as always.
//!
//! The game loop: handle the window's messages, run as many fixed 60 Hz
//! steps as real time asks for, draw one frame (on the graphics card, or on
//! the processor with `--cpu`), and present it. On the graphics card each
//! frame first waits until the window can take it, and with vsync presenting
//! waits for the monitor, so the processor sleeps between frames instead of
//! spinning. `--seconds N` closes after N seconds and prints a JSON report.
//!
//! In detail: wait until the swap chain can take a frame
//! (`wait_for_window`: at most one frame queued, so input is read as late as
//! possible), handle messages, advance `Player` in fixed 60 Hz steps, draw the
//! frame blended between the last two steps (the blending never feeds back),
//! then `present` with vsync. `--cpu` waits right before `present` instead
//! (waiting first would make its 16 ms frames miss every other refresh).
//! Minimized, it waits for the next message instead of drawing; fully covered
//! (present reports occluded), it sleeps 16 ms between frames. The scene's
//! live-reload poll is in this loop, never in the step.
//!
//! The renderer: the scene's `renderer` (Direct3D 12 or Vulkan; `--vulkan` or `--d3d12` wins
//! at the start, and the property then names it; one that can't start
//! gives way to the other). When it changes, after the steps and before the frame, the
//! window switches (`card_switch`): the world is not touched, the old
//! renderer keeps drawing if the new one can't start, and the property says
//! so again. `--cpu` draws on the processor whatever it says.
//!
//! Sound: once the game has a cue, each step's sound events go to the live
//! device ([`Output`]; silent with `--mute` or `LUMEL_MUTE=1`), committed
//! through the step's end. A world without sounds never opens the device.
//! Changed sound files reload with the scene's live reload.

use crate::cli::{Backend, Cli};
use crate::frames::Histogram;
use crate::json::JsonLine;
use crate::live::SceneFileWatch;
use crate::mouse_look::{Look, Turns};
use crate::os_window::{Event, Window};
use crate::ui_run::Session;
use lumel::audio::{Output, OutputSettings};
use lumel::camera::Camera;
use lumel::card_switch::{Kind, Opener, Times};
use lumel::control::bind::{BindInput, Button, Cursor};
use lumel::control::script::{Script, StartSettings, MAX_FRAMES};
use lumel::control::{milli_degrees_to_radians, Input, Mode, Player, Toggle, UiKey, STEP, STEPS_PER_SECOND};
use lumel::demo::World;
use lumel::game::{self, Game};
use lumel::gpu12::WindowCard;
use lumel::render::RenderSettings;
use lumel::render::Renderer;
use lumel::scene_file::SceneFileTextures;
use lumel::sound::GameSound;
use lumel::sys::win32::{process_cpu_seconds, qpc_ms, qpc_now, vk, INFINITE, WHEEL_DELTA};
use lumel::ui::{Request, Values};
use std::collections::{HashSet, VecDeque};
use std::time::Instant;

const SCREENSHOT_FILE: &str = "screenshot.png";
const RECORDING_FILE: &str = "recording.txt";
/// Longest stall (in seconds) that is caught up on afterwards; longer ones are skipped.
const MAX_CATCH_UP: f32 = 0.25;

const TOGGLES: [(u32, Toggle); 6] = [
    (vk::letter(b'F'), Toggle::Shadows),
    (vk::letter(b'T'), Toggle::Antialias),
    (vk::letter(b'V'), Toggle::View),
    (vk::letter(b'B'), Toggle::Boxes),
    (vk::letter(b'P'), Toggle::Pause),
    (vk::letter(b'G'), Toggle::Mode),
];

/// What a key not bound by the scene does as a dev tool.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DevKey {
    Toggle(Toggle),
    /// R: start or stop a recording.
    Record,
    /// F2: save a picture.
    Screenshot,
}

/// The dev tool on key `code`; none at all in a game made by `lumel export` (`dev` false).
fn dev_key(code: u32, dev: bool) -> Option<DevKey> {
    if !dev {
        return None;
    }
    match TOGGLES.iter().find(|(k, _)| *k == code) {
        Some(&(_, toggle)) => Some(DevKey::Toggle(toggle)),
        None if code == vk::letter(b'R') => Some(DevKey::Record),
        None if code == vk::F2 => Some(DevKey::Screenshot),
        None => None,
    }
}

/// A bound mouse button went down or up: the step hears it, and `held` keeps
/// what is down so losing the keyboard can let it go.
fn bound_button(pending: &mut Input, held: &mut u64, b: Button, down: bool) {
    if down {
        (pending.bound_down, *held) = (pending.bound_down | b.bit(), *held | b.bit());
    } else if *held & b.bit() != 0 {
        (pending.bound_up, *held) = (pending.bound_up | b.bit(), *held & !b.bit());
    }
}

/// The bindable key with this code, if the scene binds it (then it does
/// only that, R's recording and F2's picture included; Escape is never
/// bound: `Button` has no Escape).
fn bound_key(game: &Game, code: u32) -> Option<Button> {
    Button::from_virtual_key(code).filter(|&b| game.binds(BindInput::Button(b)))
}

/// The key with this code, if scripts hear it while it keeps its job (`watch`).
fn heard_key(game: &Game, code: u32) -> Option<Button> {
    Button::from_virtual_key(code).filter(|&b| game.hears(b))
}

/// Puts a mouse move's counts on the axes the scene binds into `input`;
/// what is left turns the view.
fn bound_axes(game: &Game, input: &mut Input, (dx, dy): (i32, i32)) -> (i32, i32) {
    let (x, y) = (game.binds(BindInput::MouseX), game.binds(BindInput::MouseY));
    input.mouse[0] = input.mouse[0].saturating_add(if x { dx } else { 0 });
    input.mouse[1] = input.mouse[1].saturating_add(if y { dy } else { 0 });
    (if x { 0 } else { dx }, if y { 0 } else { dy })
}

/// Runs `game` in a window; `textures` are the images of the scene file
/// (`cli.scene_file`) as already read, which live reload keeps current.
/// Draws through the scene's `renderer` (Direct3D 12 unless it says
/// otherwise; `--vulkan` starts on Vulkan, which draws the world without UI) and
/// switches when that property changes (`card_switch`).
pub fn run(
    mut game: Game,
    cpu: Renderer,
    camera: Camera,
    cli: &Cli,
    textures: Option<SceneFileTextures>,
    mut session: Session,
) -> Result<(), String> {
    let opener = Opener {
        software: matches!(cli.backend(), Backend::Gpu { software: true }),
        ray_shadows: cli.ray_shadows,
        fail: Opener::fail_from_env(),
    };
    // A game made by `lumel export` has its name in the title and no dev
    // tools: no debug keys, recording, screenshots, live reload or stats.
    let shipped = lumel::assets::mounted().map(|pack| pack.meta.name.as_str());
    // The scene's window-size, fullscreen, vsync and antialias; the command line's flags win.
    let seen = WindowOptions::of(&game);
    let size = if cli.size_given { (cli.width, cli.height) } else { seen.size };
    let window = Window::open(shipped.unwrap_or("lumel"), size.0, size.1)?;
    let (width, height) = window.size();
    session.state.size = (width.max(1), height.max(1));
    let mut settings = cpu.settings;
    settings.antialias &= game.take_antialias().unwrap_or(true);
    // `--vulkan` (with `--ray-shadows`, Vulkan traces them), else the scene's.
    let mut kind = first_renderer(&mut game, renderer_flag(cli));
    let size = (width.max(1), height.max(1));
    // SAFETY (both): `window` outlives the renderer: `run_on` drops the renderer before returning.
    let gpu = match unsafe { opener.for_window(kind, window.hwnd(), size, settings) } {
        Ok(gpu) => gpu,
        // The renderer asked for can't start (Direct3D 12 falls back to WARP by itself first):
        // the other one draws, and the property says so.
        Err(e) => {
            eprintln!("warning: {} couldn't start ({e}); drawing with {}", kind.name(), kind.other().name());
            kind = kind.other();
            say_renderer(&mut game, kind);
            unsafe { opener.for_window(kind, window.hwnd(), size, settings)? }
        }
    };
    let seen = WindowOptions::of(&game);
    let start = Start { window, seen, settings, gpu: (gpu, kind, opener) };
    run_on((game, camera, textures, session), cli, start)
}

/// The window and its first renderer, as [`run`] opened them.
struct Start {
    window: Window,
    seen: WindowOptions,
    settings: RenderSettings,
    gpu: (Box<dyn WindowCard>, Kind, Opener),
}

/// The renderer the command line names (`--vulkan`, `--d3d12`), which wins over the scene's.
fn renderer_flag(cli: &Cli) -> Option<Kind> {
    [(cli.vulkan, Kind::Vulkan), (cli.d3d12, Kind::D3d12)].into_iter().find(|f| f.0).map(|f| f.1)
}

/// The renderer the window starts on: the command line's ([`renderer_flag`]), else the scene's `renderer`, which then names it (scripts
/// read what draws, and the scene's own value set again is a change that switches).
fn first_renderer(game: &mut Game, flag: Option<Kind>) -> Kind {
    let scene = WindowOptions::of(game).renderer;
    let kind = flag.unwrap_or(scene);
    if kind != scene {
        say_renderer(game, kind);
    }
    kind
}

/// The renderer to switch to now: the scene's `renderer` changed since the
/// last frame (`seen`) to one that isn't drawing; never on the processor (`--cpu`).
fn switch_to(seen: &WindowOptions, wanted: &WindowOptions, kind: Kind, cpu: bool) -> Option<Kind> {
    (wanted.renderer != seen.renderer && wanted.renderer != kind && !cpu).then_some(wanted.renderer)
}

/// Said once when the renderer drawing has no UI yet, whether it came from
/// `--vulkan` or the scene's `renderer`.
fn no_ui_warning(kind: Kind) -> String {
    let api = match kind {
        Kind::D3d12 => "Direct3D 12",
        Kind::Vulkan => "Vulkan",
    };
    format!("{api} doesn't draw UI yet; the window shows the world without it")
}

/// Puts `kind` in the scene's `renderer`, so a script reads what draws and setting the old one again retries.
fn say_renderer(game: &mut Game, kind: Kind) {
    use lumel::control::command::{Ease, SceneValue, Value};
    let _ = game.set_scene(SceneValue::Renderer, Value::Name(kind.name().into()), 0.0, Ease::Linear);
}

/// The window's whole run.
fn run_on(
    (mut game, camera, textures, mut session): (Game, Camera, Option<SceneFileTextures>, Session),
    cli: &Cli,
    Start { window, mut seen, mut settings, gpu: (gpu, kind, opener) }: Start,
) -> Result<(), String> {
    // Locals, so the renderer drops before `window` (a parameter) at every return.
    let (mut gpu, mut kind) = (gpu, kind);
    // A game made by `lumel export` (a pack is mounted) has no dev tools.
    let dev = lumel::assets::mounted().is_none();
    window.set_fullscreen(seen.fullscreen);
    let mut vsync = cli.vsync && seen.vsync;
    let (mut width, mut height) = window.size();
    session.state.dpi = clamp_dpi(window.dpi());
    // Where the mouse is, for a click on a menu.
    let mut mouse_at: Option<[i16; 2]> = None;
    let mut fps_now = 0u32;
    // The UI's glyphs, each baked once for the whole run.
    let mut glyphs = lumel::text::Glyphs::default();
    // A switch of renderer waiting for its first frame: when it was asked for, and its times.
    let mut switching: Option<(i64, Times)> = None;
    // The UI isn't drawn on every renderer yet: said once, and the world is drawn without it.
    let mut said_no_ui = false;
    // Nor depth of field, on a renderer without it: said once too.
    let mut said_no_dof = false;
    // Nor fog (Vulkan): said once too.
    let mut said_no_fog = false;
    // Nor bounce light (Vulkan): said once too.
    let mut said_no_bounce = false;
    let mut cpu =
        (cli.backend() == Backend::Cpu).then(|| Renderer::with_settings(width.max(1), height.max(1), settings));

    let mut player = Player::new(camera, cli.time, false);
    // A scene with `player walk` starts walking.
    player.set_mode(game.mode());
    // The camera and time before the last step; frames are blended from here.
    let (mut camera_before, mut time_before) = (player.camera, player.time());
    // Presses and mouse turns waiting for the next step.
    let mut pending = Input::default();
    // Typing for a text field waiting for the next step, and the first half of a character past U+FFFF.
    let (mut typed, mut high_unit) = (String::new(), None::<u16>);
    let mut recording: Option<Script> = None;
    let mut held: HashSet<u32> = HashSet::new();
    let (mut buttons, mut last_mouse): (u8, Option<(i32, i32)>) = (0, None);
    // Raw mouse counts have arrived (then pixel moves no longer turn the view).
    let mut raw = false;
    // The window has the keyboard (the cursor locks only then; Windows says so
    // as the window opens), and the wheel's part of a notch.
    let (mut focused, mut wheel_left) = (false, 0i32);
    // Bound keys and buttons down now: losing the keyboard lets them go.
    let mut bound_held = 0u64;
    let mut locked = false;
    let mut look = Look::default();
    // The mouse's turn in the last step, in radians: already in the player's
    // yaw and pitch, so frames show it whole instead of blending it in.
    let mut stepped_turn = [0.0f32; 2];
    let (mut lag, mut last_frame) = (0.0f32, Instant::now());
    let mut title = TitleClock::new();
    let mut report = Report::new();
    let mut visible = true;
    // A wait not yet followed by a present (minimized in between): don't wait again.
    let mut waited = false;
    // Live reload: the scene file is looked at about twice a second.
    let mut watch =
        cli.scene_file.as_deref().filter(|_| dev).map(|path| SceneFileWatch::new(path, textures)).transpose()?;
    let mut last_look = Instant::now();
    // Said in the title until the next recording starts.
    let mut notice = String::new();
    // The sound device, from the first step with a cue on, and the bank version it has.
    let mut audio: Option<(Output, u64)> = None;

    'frames: loop {
        // Seconds left of a `--seconds` run; checked first so a minimized window quits too.
        let left = cli.seconds.map(|s| s as f64 - report.elapsed());
        if left.is_some_and(|l| l <= 0.0) {
            break;
        }
        if visible && !waited && !window.minimized() && cpu.is_none() {
            // Sleep until the window can take a frame, then read input: the least lag.
            // Not for --cpu (it waits before presenting): its 16 ms frames would miss every other refresh.
            gpu.wait_for_window();
            waited = true;
        }
        // Minimized, sleep until something happens (or the run's time is up).
        let wait_ms = match (window.minimized(), left) {
            (false, _) => 0,
            (true, None) => INFINITE,
            (true, Some(l)) => (l * 1000.0).ceil().max(1.0) as u32,
        };
        let mut screenshot = false;
        // `cursor locked`: hidden and every move turns, while no menu takes the mouse.
        let lock = game.cursor() == Cursor::Locked && focused && session.state.input_screen(&session.ui).is_none();
        if lock != locked {
            (locked, last_mouse) = (lock, None);
        }
        window.lock_cursor(locked && !window.minimized());
        for event in window.poll(wait_ms) {
            // A text field being edited takes the typing and its edit keys (Escape, Up and Down still move on).
            if editing(&session) {
                if let Some(text) = field_typing(&event, || window.clipboard(), &mut high_unit) {
                    typed.push_str(&text);
                    continue;
                }
            }
            if let Some(key) = ui_key(&session, &event) {
                pending = pending.press_ui(key);
            }
            match event {
                Event::Close => break 'frames,
                // Escape goes to the UI when a shown screen takes it; else it quits, as without UI.
                _ if quits(&session, &event) => break 'frames,
                Event::Key { code: vk::ESCAPE, .. } => {}
                Event::Key { code, down: true, repeat: false, .. } => {
                    focused = true;
                    // A key the scene binds does only what its bind lines say.
                    let bound = bound_key(&game, code);
                    // A key scripts `watch` is heard too, and still does its job.
                    if let Some(b) = bound.or_else(|| heard_key(&game, code)) {
                        pending.bound_down |= b.bit();
                        bound_held |= b.bit();
                    }
                    let tool = dev_key(code, dev).filter(|_| bound.is_none());
                    if let Some(DevKey::Toggle(toggle)) = tool {
                        pending = pending.press(toggle);
                    }
                    // R records and F2 saves a picture, unless the scene binds them.
                    if tool == Some(DevKey::Record) {
                        let place = (cli.world, watch.as_mut());
                        recording = toggle_recording(recording.take(), &mut game, &mut player, &settings, place);
                        if let Some(script) = &mut recording {
                            record_ui(script, &session);
                        }
                        (camera_before, time_before, stepped_turn) = (player.camera, player.time(), [0.0; 2]);
                        notice.clear();
                    }
                    screenshot |= tool == Some(DevKey::Screenshot);
                    if bound.is_none() {
                        held.insert(code);
                    }
                }
                Event::Key { code, down, .. } => {
                    if !down {
                        // Bound or heard when pressed, so its release fires (a binding taken away meanwhile too).
                        if let Some(b) = Button::from_virtual_key(code).filter(|b| bound_held & b.bit() != 0) {
                            pending.bound_up |= b.bit();
                            bound_held &= !b.bit();
                        }
                        held.remove(&code);
                    }
                }
                Event::Mouse { x, y } => {
                    let at = [x.clamp(-32768, 32767) as i16, y.clamp(-32768, 32767) as i16];
                    // A menu, or a script that reads the mouse (`mouse`), gets where it is.
                    let wanted = session.state.input_screen(&session.ui).is_some() || game.wants_pointer();
                    if wanted && mouse_at != Some(at) {
                        pending.pointer = Some(at);
                    }
                    mouse_at = Some(at);
                    if buttons > 0 || locked {
                        // Pixels stand in for counts only until raw input arrives.
                        if let (Some((lx, ly)), false) = (last_mouse, raw) {
                            let counts = bound_axes(&game, &mut pending, (x - lx, y - ly));
                            look.add(&mut pending, counts, session.mouse(&game));
                        }
                        last_mouse = Some((x, y));
                    }
                }
                Event::RawMouse { dx, dy } => {
                    raw = true;
                    if buttons > 0 || locked {
                        let counts = bound_axes(&game, &mut pending, (dx, dy));
                        look.add(&mut pending, counts, session.mouse(&game));
                    }
                }
                Event::Button { right, down } => {
                    focused = true;
                    let ui_key = match (right, down) {
                        (false, true) => Some(UiKey::Click),
                        (true, true) => Some(UiKey::RightClick),
                        (false, false) => Some(UiKey::Release),
                        (true, false) => None,
                    };
                    if let Some(key) = ui_key.filter(|_| session.state.input_screen(&session.ui).is_some()) {
                        pending.pointer = mouse_at;
                        pending = pending.press_ui(key);
                    }
                    let b = if right { Button::MOUSE_RIGHT } else { Button::MOUSE_LEFT };
                    if game.binds(BindInput::Button(b)) || (!down && bound_held & b.bit() != 0) {
                        // A bound button does what its bind lines say, not drag the view.
                        bound_button(&mut pending, &mut bound_held, b, down);
                        continue;
                    }
                    if game.hears(b) {
                        // Heard by scripts (`watch`), and it still drags the view.
                        bound_button(&mut pending, &mut bound_held, b, down);
                    }
                    let bit = if right { 2 } else { 1 };
                    buttons = if down { buttons | bit } else { buttons & !bit };
                    if buttons == 0 {
                        last_mouse = None;
                    }
                }
                Event::OtherButton { button, down } => {
                    let b = [Button::MOUSE_MIDDLE, Button::MOUSE_4, Button::MOUSE_5][(button - 2).min(2) as usize];
                    if game.binds(BindInput::Button(b)) || game.hears(b) || (!down && bound_held & b.bit() != 0) {
                        bound_button(&mut pending, &mut bound_held, b, down);
                    }
                }
                Event::Wheel { delta } => {
                    // A scene that binds the wheel, or a menu (its scrolling lists), gets it.
                    if game.binds(BindInput::Wheel) || session.state.input_screen(&session.ui).is_some() {
                        // Whole notches go to the step; a part of one waits for the rest.
                        wheel_left += delta;
                        let notches = wheel_left / WHEEL_DELTA;
                        wheel_left -= notches * WHEEL_DELTA;
                        pending.wheel = pending.wheel.saturating_add(notches.clamp(-32768, 32767) as i16);
                    }
                }
                Event::Resized { width: w, height: h, minimized } => {
                    if !minimized && w > 0 && h > 0 && (w, h) != (width, height) {
                        (width, height) = (w, h);
                        resized(&mut session, &mut pending, (w, h));
                        gpu.resize(width, height)?;
                        if cpu.is_some() {
                            cpu = Some(Renderer::with_settings(width, height, settings));
                        }
                    }
                }
                Event::FocusLost => {
                    held.clear();
                    (buttons, last_mouse, focused) = (0, None, false);
                    // Their releases won't arrive: `release` bindings fire now.
                    pending.bound_up |= std::mem::take(&mut bound_held);
                }
                Event::Dpi { dpi } => match session.ui.is_empty() {
                    // Like a resize: a step event with UI files, so a recording replays it.
                    true => session.state.dpi = clamp_dpi(dpi),
                    false => pending.dpi = Some(clamp_dpi(dpi)),
                },
                Event::FocusGained => focused = true,
                // Typing only counts in a text field (above).
                Event::Char { .. } => {}
            }
        }
        if window.minimized() {
            // Nothing to show; `poll` sleeps until the window comes back.
            last_frame = Instant::now();
            continue;
        }
        if let Some(w) = watch.as_mut().filter(|_| last_look.elapsed().as_secs_f32() >= 0.5) {
            last_look = Instant::now();
            let mut ui_paths = None;
            if let Some(old) = w.check(&mut game, &mut player) {
                // The world jumps to the new one: no blending from the old.
                (camera_before, time_before, stepped_turn) = (player.camera, player.time(), [0.0; 2]);
                println!("reloaded {}", w.path());
                if let Some(script) = recording.take() {
                    notice = end_recording_on_reload(script, w.path(), &old);
                }
                // Its `ui` lines may name other files now.
                let scene_file = std::fs::read_to_string(w.path()).map(|text| lumel::scene_file::parse(&text).0);
                ui_paths = scene_file.ok().map(|scene_file| session.paths_for(w.path(), &scene_file));
            }
            let scene_changed = ui_paths.is_some();
            if session.reload(ui_paths) {
                println!("reloaded the UI");
                session.load_sound();
            } else if scene_changed {
                session.load_sound();
            }
            match session.sound.reload() {
                Ok(true) => println!("reloaded the sounds"),
                Ok(false) => {}
                Err(e) => eprintln!("error: {e}"),
            }
        } else if dev && watch.is_none() && last_look.elapsed().as_secs_f32() >= 0.5 {
            last_look = Instant::now();
            if session.reload(None) {
                println!("reloaded the UI");
                session.load_sound();
            }
            match session.sound.reload() {
                Ok(true) => println!("reloaded the sounds"),
                Ok(false) => {}
                Err(e) => eprintln!("error: {e}"),
            }
        }

        // Input is in: from here to the frame on screen is the input lag.
        let input_at = qpc_now();
        let now = Instant::now();
        lag += (now - last_frame).as_secs_f32().min(MAX_CATCH_UP);
        last_frame = now;
        // The move keys the held buttons make (W forward unless the scene binds W otherwise).
        let down = held.iter().filter_map(|&c| Button::from_virtual_key(c)).fold(bound_held, |d, b| d | b.bit());
        let keys = game.held_moves(down);
        while lag >= STEP {
            let input = keys.iter().fold(std::mem::take(&mut pending), |input, &key| input.hold(key));
            // A menu taking the mouse: the step drops the turn, so the frames show none.
            let menu = session.state.takes_turns(&session.ui);
            stepped_turn = if menu { [0.0; 2] } else { input.turn.map(milli_degrees_to_radians) };
            (camera_before, time_before) = (player.camera, player.time());
            session.state.typed = std::mem::take(&mut typed);
            if step(&mut player, &mut game, &mut settings, input, &mut recording, &mut session) {
                // Sent back to the start: show it there, not sliding across the world.
                (camera_before, stepped_turn) = (player.camera, [0.0; 2]);
            }
            feed_sound(&mut audio, &session.sound, cli.mute);
            if let Some(text) = session.copied.take() {
                window.set_clipboard(&text);
            }
            lag -= STEP;
            if session.quit {
                break 'frames;
            }
            follow_scene(&mut watch, &session);
        }

        // An options screen or a script changed the window: its size comes back as `Resized`.
        let mut wanted = WindowOptions::of(&game);
        if wanted != seen {
            if wanted.size != seen.size {
                window.set_size(wanted.size.0, wanted.size.1);
            }
            window.set_fullscreen(wanted.fullscreen);
            // `renderer` changed: the world runs on, only the card's side is made anew (--cpu draws on the processor).
            if let Some(to) = switch_to(&seen, &wanted, kind, cpu.is_some()) {
                let asked = qpc_now();
                let place = (&mut gpu, &mut kind);
                if let Some(times) = switch_renderer(place, &window, to, (&opener, &mut game))? {
                    switching = Some((asked, times));
                    said_no_ui = false;
                }
                wanted.renderer = WindowOptions::of(&game).renderer;
            }
            (vsync, seen) = (cli.vsync && wanted.vsync, wanted);
        }
        // `--no-aa` wins over a scene's or a menu's `antialias on` too.
        settings.antialias &= cli.antialias;
        let blend = lag / STEP;
        let pending_turn =
            if session.state.takes_turns(&session.ui) { [0.0; 2] } else { pending.turn.map(milli_degrees_to_radians) };
        let turns = Turns { stepped: stepped_turn, pending: pending_turn, blend };
        let limits = player.pitch_limits;
        let shown = match game.cameras().filter(|c| c.begun()) {
            Some(cameras) => cameras.camera(&turns.pose(cameras, limits)),
            // A fresh world (a reload, a recording's start) places its first camera at its first step.
            None if game.cameras().is_some() => game.view(&player),
            None => Camera {
                position: camera_before.position.lerp(player.camera.position, blend),
                yaw: turns.yaw(camera_before.yaw, player.camera.yaw),
                pitch: turns.pitch(camera_before.pitch, player.camera.pitch, limits),
                ..player.camera
            },
        };
        // The player's body (scenes with cameras) stands where the frame's eyes are.
        game.place_body(camera_before.position.lerp(player.camera.position, blend));
        let time = time_before + (player.time() - time_before) * blend;
        // Tweens and attached objects show their in-between place, as spinners and movers do.
        game.blend_frame(blend, time);
        // The live view, plus every camera shown in a corner (`show on`), in draw order.
        let panes = game.panes(&player, shown, blend);
        let scene = game.scene();
        let pins = match panes.first() {
            Some(pane) => lumel::ui::pins(&session.ui, &game, &pane.camera, width as f32 / height.max(1) as f32),
            None => Default::default(),
        };
        let values = Values { fps: fps_now, pins, ..Values::of(&game) };
        let ui = session.frame((width, height), &values);
        let panes = session.fit(panes, (width, height), &values);
        let triangles = match &mut cpu {
            Some(r) => {
                r.settings = settings;
                let stats = r.render_panes(scene, &panes, time);
                crate::headless::draw_ui(r, &ui, &mut glyphs);
                gpu.show_pixels(r.pixels(), r.width(), r.height())?;
                stats.triangles
            }
            None => {
                gpu.set_settings(settings);
                if let (Some(w), false) = (lumel::gpu12::depth_of_field_warning(&*gpu, &panes), said_no_dof) {
                    eprintln!("{w}");
                    said_no_dof = true;
                }
                if let (Some(w), false) = (lumel::gpu12::fog_warning(&*gpu, scene), said_no_fog) {
                    eprintln!("{w}");
                    said_no_fog = true;
                }
                if let (Some(w), false) = (lumel::gpu12::bounce_warning(&*gpu, scene), said_no_bounce) {
                    eprintln!("{w}");
                    said_no_bounce = true;
                }
                let triangles = gpu.render_panes(scene, &panes, time)?.triangles;
                if gpu.draws_ui() {
                    gpu.draw_ui(&ui, &mut glyphs)?;
                } else if !ui.parts.is_empty() && !said_no_ui {
                    eprintln!("warning: {}", no_ui_warning(kind));
                    said_no_ui = true;
                }
                triangles
            }
        };
        if screenshot {
            // Read before presenting: a shown buffer's pixels are gone.
            match gpu.pixels().and_then(|p| lumel::png::save(SCREENSHOT_FILE, width, height, &p)) {
                Ok(()) => println!("saved {SCREENSHOT_FILE}"),
                Err(e) => eprintln!("{e}"),
            }
        }
        if cpu.is_some() && visible {
            // --cpu waits here instead: its frame is already drawn, and the
            // swap chain only throttles a frame queue that someone waits on.
            gpu.wait_for_window();
        }
        report.worked(qpc_ms(input_at, qpc_now()));
        visible = gpu.present(vsync)?;
        waited = false;
        if let Some((asked, times)) = switching.take().filter(|_| dev) {
            let (ms, made, over) = (qpc_ms(asked, qpc_now()), times.open_ms, times.hand_over_ms);
            println!(
                "renderer {}: first frame {ms:.0} ms after the switch (made {made:.0}, window {over:.0})",
                kind.name()
            );
        }
        if cli.seconds.is_some() {
            // Asking Windows when frames were shown costs processor time; only for the report.
            report.presented(gpu.present_count(), input_at);
            report.shown(gpu.last_shown());
        }
        if !visible {
            // Covered up completely: don't spin while nobody can see it.
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        crate::headless::report_debug_messages(gpu.as_ref());

        report.frame();
        if let Some(fps) = title.tick() {
            fps_now = fps.round() as u32;
            if !dev {
                continue;
            }
            let what = if cpu.is_some() { "CPU".to_string() } else { gpu.label() };
            let gpu_ms = gpu
                .times()
                .filter(|_| cpu.is_none())
                .map(|t| format!(" | {:.2} ms on GPU", t.shadow + t.pixels + t.post));
            let on_off = |b: bool| if b { "on" } else { "off" };
            let score = if game.keeps_score() { format!(" | score {}", game.score()) } else { String::new() };
            // A broken scene file comes first: it is what needs fixing.
            let broken = watch.as_ref().and_then(|w| w.error.as_deref()).map(|e| format!(" | scene error: {e}"));
            let broken_ui = session.error.as_deref().map(|e| format!(" | UI error: {e}")).unwrap_or_default();
            let broken = broken.unwrap_or_default() + &broken_ui;
            window.set_title(&format!(
                "lumel{broken}{notice}{score} | {fps:.0} FPS | {what}{} | {triangles} triangles | shadows {} (F) | anti-aliasing {} (T) | view {} (V) | boxes {} (B) | {} (G){}{}",
                gpu_ms.unwrap_or_default(),
                on_off(settings.shadows),
                on_off(settings.antialias),
                settings.view.name(),
                on_off(settings.boxes),
                player.mode.name(),
                if player.paused { " | paused (P)" } else { "" },
                match &recording {
                    Some(s) => format!(" | recording {:.0} s (R)", s.steps.len() as f32 / STEPS_PER_SECOND as f32),
                    None => String::new(),
                },
            ));
        }
    }
    if let Some(script) = recording {
        save_recording(&script);
    }
    if cli.seconds.is_some() {
        let renderer = if cpu.is_some() { "cpu" } else { "gpu" };
        println!("{}", report.finish(renderer, gpu.adapter(), (width, height), vsync));
    }
    Ok(())
}

/// The scene's window properties (`window-size`, `fullscreen`, `vsync`, `renderer`) as the window uses them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowOptions {
    size: (usize, usize),
    fullscreen: bool,
    vsync: bool,
    renderer: Kind,
}

impl WindowOptions {
    fn of(game: &Game) -> WindowOptions {
        use lumel::control::command::{SceneValue, Value};
        let on = |p: SceneValue| game.scene_property(p) == Value::Switch(true);
        let size = match game.scene_property(SceneValue::WindowSize) {
            Value::Numbers([w, h, ..]) => (w.round() as usize, h.round() as usize),
            _ => (1280, 720),
        };
        let renderer = match game.scene_property(SceneValue::Renderer) {
            Value::Name(name) => Kind::from_name(&name).unwrap_or(Kind::D3d12),
            _ => Kind::D3d12,
        };
        WindowOptions { size, fullscreen: on(SceneValue::Fullscreen), vsync: on(SceneValue::Vsync), renderer }
    }
}

/// Switches the window's renderer to `to` (`card_switch`). On a failure the
/// old one keeps drawing, the reason is printed, and the scene's `renderer`
/// says the old one again; only a window left with no renderer is an error.
fn switch_renderer(
    (gpu, kind): (&mut Box<dyn WindowCard>, &mut Kind),
    window: &Window,
    to: Kind,
    (opener, game): (&Opener, &mut Game),
) -> Result<Option<Times>, String> {
    // SAFETY: the window outlives the renderer (`run_on`).
    match unsafe { lumel::card_switch::switch(gpu, window.hwnd(), to, opener) } {
        Ok(times) => {
            *kind = to;
            Ok(Some(times))
        }
        Err(f) if f.window_lost => Err(format!("switching to {} failed: {}", to.name(), f.why)),
        Err(f) => {
            eprintln!("warning: can't switch to {}: {}; {} keeps drawing", to.name(), f.why, kind.name());
            say_renderer(game, *kind);
            Ok(None)
        }
    }
}

/// One fixed step of the window: the player and the world move exactly as in
/// `play` ([`game::advance`]), and the input goes into the recording if one
/// runs. True if the player was sent back to the start.
fn step(
    player: &mut Player,
    game: &mut Game,
    settings: &mut lumel::render::RenderSettings,
    input: Input,
    recording: &mut Option<Script>,
    session: &mut Session,
) -> bool {
    let typed = session.state.typed.clone();
    let stepped = session.step(player, game, &input, settings);
    if let Some(script) = recording {
        if !typed.is_empty() {
            script.typed.push((script.steps.len(), typed));
        }
        script.steps.push(input);
        // `play` reads at most this many frames, so stop here.
        if script.steps.len() == MAX_FRAMES {
            save_recording(script);
            println!("recording stopped: one hour is the longest a script can be");
            *recording = None;
        }
    }
    let restarted = stepped.requests.iter().any(|r| matches!(r, Request::Restart | Request::Scene(_)));
    restarted || stepped.events.iter().any(game::Event::sends_back) || game.player_sent()
}

/// Sends the last step's sound events to the device, which starts with the
/// first cue (a bigger bank goes first, so the events can use it).
fn feed_sound(audio: &mut Option<(Output, u64)>, sound: &GameSound, mute: bool) {
    if audio.is_none() && !sound.active() {
        return;
    }
    let (output, version) = audio.get_or_insert_with(|| {
        // At the step whose events go first: a game that gets its first cue late starts on time.
        let start = sound.time().saturating_sub(lumel::audio::STEP);
        let settings = OutputSettings { mute, start, ..OutputSettings::default() };
        (Output::start(sound.bank().clone(), settings), sound.bank_version)
    });
    if *version != sound.bank_version {
        output.set_bank(sound.bank().clone(), sound.bank_from());
        *version = sound.bank_version;
    }
    for e in sound.last_events() {
        output.send(*e);
    }
    output.commit(sound.bank(), sound.time());
}

/// After a `scene FILE` action: live reload watches the scene running now.
fn follow_scene(watch: &mut Option<SceneFileWatch>, session: &Session) {
    let Some(path) = session.scene() else { return };
    if watch.as_ref().is_some_and(|w| w.path() == path) {
        return;
    }
    match SceneFileWatch::new(path, None) {
        Ok(new) => *watch = Some(new),
        Err(e) => eprintln!("error: {e}"),
    }
}

/// R: saves the recording that runs, or starts one. In a scene, a new one
/// starts from a fresh load of it at the current camera and clock (as `play`
/// starts), so the coins already taken and doors already open don't differ.
fn toggle_recording(
    recording: Option<Script>,
    game: &mut Game,
    player: &mut Player,
    settings: &lumel::render::RenderSettings,
    (world, mut watch): (World, Option<&mut SceneFileWatch>),
) -> Option<Script> {
    match recording {
        Some(script) => {
            save_recording(&script);
            None
        }
        None => {
            if let Some(watch) = watch.as_deref_mut() {
                // (`fresh` also brings the fingerprint up to date with the models.)
                // As play starts it: no carried values and no saves, so the replay matches.
                match watch.fresh(game.carry_fresh()) {
                    Ok(fresh) => *game = fresh,
                    Err(e) => {
                        eprintln!("can't start a recording: {e}");
                        return None;
                    }
                }
            }
            Some(new_recording(player, settings, (world, watch.as_deref())))
        }
    }
}

/// An empty recording that starts where the window is now: the world (or
/// the scene file, as given on the command line, so relative to the folder
/// the recording is saved in, with the scene's fingerprint), the camera,
/// the time and the settings, so `play` replays it in the same place.
fn new_recording(
    player: &mut Player,
    settings: &lumel::render::RenderSettings,
    (world, watch): (World, Option<&SceneFileWatch>),
) -> Script {
    // Start the clock afresh so the script's start time is exactly the window's.
    player.restart_clock();
    Script {
        world: watch.is_none().then(|| world.tag()),
        scene: watch.map(|w| w.path().to_string()),
        fingerprint: watch.map(|w| w.fingerprint),
        camera: Some(player.camera),
        time: Some(player.time()),
        paused: player.paused,
        // Always said, so a replay walks or flies as the window did; mid-walk, the body's exact state.
        mode: Some(player.mode),
        walker: (player.mode == Mode::Walk).then_some(player.walker),
        settings: StartSettings::of(settings),
        ..Script::default()
    }
}

/// A recording with UI files names the extra ones (`--ui`) and the UI's
/// state now, so `play` starts it where the window was.
fn record_ui(script: &mut Script, session: &Session) {
    if !session.ui.is_empty() {
        script.ui = session.extra().to_vec();
        script.ui_state = Some(session.state.to_words(&session.ui));
    }
}

/// Escape quits when no shown screen takes it, as without UI; its
/// auto-repeat never does (a held Escape that just hid the last menu).
fn quits(session: &Session, event: &Event) -> bool {
    matches!(event, Event::Key { code: vk::ESCAPE, down: true, repeat: false, .. })
        && session.state.back_screen(&session.ui).is_none()
}

/// The window's new size reaches the UI: with UI files as a step event, so
/// a recording replays its clicks at the size they were made at; without
/// any, straight into the state (nothing to record), so UI files that a
/// reload brings start at the real size.
fn resized(session: &mut Session, pending: &mut Input, (w, h): (usize, usize)) {
    let size = [w.min(u16::MAX as usize) as u16, h.min(u16::MAX as usize) as u16];
    match session.ui.is_empty() {
        true => session.state.size = (size[0] as usize, size[1] as usize),
        false => pending.resize = Some(size),
    }
}

/// Whether a text field has the keyboard: the focused button edits a value.
fn editing(session: &Session) -> bool {
    session.state.focused(&session.ui).is_some_and(|f| session.ui.nodes[f].edit.is_some())
}

/// What a window event types into the text field being edited: characters,
/// edit keys (as `Edit` characters) and a paste's text; empty for any other
/// key going down, so it neither reaches the game nor its bindings. `None`:
/// not the field's (Escape, Up, Down, Tab, keys going up, the mouse...).
pub(crate) fn field_typing(
    event: &Event,
    clipboard: impl FnOnce() -> Option<String>,
    high_unit: &mut Option<u16>,
) -> Option<String> {
    use lumel::ui::field::Edit;
    match *event {
        Event::Char { unit } => {
            let text = match (high_unit.take(), unit) {
                (_, 0xD800..=0xDBFF) => {
                    *high_unit = Some(unit);
                    return Some(String::new());
                }
                (Some(high), 0xDC00..=0xDFFF) => String::from_utf16_lossy(&[high, unit]),
                (_, unit) => {
                    char::from_u32(unit as u32).filter(|c| !c.is_control()).map(String::from).unwrap_or_default()
                }
            };
            Some(plain(&text))
        }
        Event::Key { code, down: true, shift, ctrl, .. } => {
            let letter = |c: u8| ctrl && code == vk::letter(c);
            let edit = match code {
                _ if letter(b'V') || (shift && code == vk::INSERT) => {
                    // A paste is typed text: one line, its control characters as spaces.
                    let text = clipboard().unwrap_or_default();
                    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                    return Some(plain(text.trim_end()));
                }
                vk::LEFT => Edit::Left.code(shift, ctrl),
                vk::RIGHT => Edit::Right.code(shift, ctrl),
                vk::HOME => Edit::Home.code(shift, ctrl),
                vk::END => Edit::End.code(shift, ctrl),
                vk::BACK => Edit::Backspace.code(false, ctrl),
                vk::DELETE if shift => Edit::Cut.code(false, false),
                vk::DELETE => Edit::Delete.code(false, ctrl),
                vk::INSERT if ctrl => Edit::Copy.code(false, false),
                vk::RETURN => Edit::Submit.code(false, false),
                _ if letter(b'A') => Edit::SelectAll.code(false, false),
                _ if letter(b'C') => Edit::Copy.code(false, false),
                _ if letter(b'X') => Edit::Cut.code(false, false),
                _ if letter(b'Z') && shift => Edit::Redo.code(false, false),
                _ if letter(b'Z') => Edit::Undo.code(false, false),
                _ if letter(b'Y') => Edit::Redo.code(false, false),
                vk::ESCAPE | vk::UP | vk::DOWN | vk::TAB => return None,
                // Any other key types through WM_CHAR, or does nothing here.
                _ => return Some(String::new()),
            };
            Some(edit.to_string())
        }
        _ => None,
    }
}

/// Typed text without the characters edit keys travel as (they would act as keys, not text).
fn plain(text: &str) -> String {
    text.chars().filter(|&c| lumel::ui::field::Edit::decode(c).is_none()).collect()
}

/// A screen's DPI within what scripts accept (an old Windows answers 0).
fn clamp_dpi(dpi: u16) -> u16 {
    let (lo, hi) = lumel::ui::DPIS;
    if dpi == 0 {
        96
    } else {
        dpi.clamp(lo, hi)
    }
}

/// The menu key a window event presses, if the UI wants it: arrows and
/// Enter while a shown screen takes keys (also W A S D and Space with
/// `input ui`), Escape while one takes it. Held keys go on as before; the
/// step decides what the game still gets.
fn ui_key(session: &Session, event: &Event) -> Option<UiKey> {
    // Auto-repeat presses nothing: a held Escape or Enter is one press.
    let Event::Key { code, down: true, repeat: false, .. } = *event else { return None };
    let (ui, state) = (&session.ui, &session.state);
    if code == vk::ESCAPE {
        return state.back_screen(ui).map(|_| UiKey::Back);
    }
    state.input_screen(ui)?;
    let every = state.takes_every_key(ui);
    match code {
        vk::UP => Some(UiKey::Up),
        vk::DOWN => Some(UiKey::Down),
        vk::LEFT => Some(UiKey::Left),
        vk::RIGHT => Some(UiKey::Right),
        vk::RETURN => Some(UiKey::Accept),
        vk::SPACE if every => Some(UiKey::Accept),
        c if every && c == vk::letter(b'W') => Some(UiKey::Up),
        c if every && c == vk::letter(b'S') => Some(UiKey::Down),
        c if every && c == vk::letter(b'A') => Some(UiKey::Left),
        c if every && c == vk::letter(b'D') => Some(UiKey::Right),
        _ => None,
    }
}

/// Counts frames for the title's FPS, twice a second.
struct TitleClock {
    frames: u32,
    since: Instant,
}

impl TitleClock {
    fn new() -> Self {
        TitleClock { frames: 0, since: Instant::now() }
    }

    /// Frames per second when it is time to update the title.
    fn tick(&mut self) -> Option<f32> {
        self.frames += 1;
        let elapsed = self.since.elapsed().as_secs_f32();
        (elapsed >= 0.5).then(|| {
            let fps = self.frames as f32 / elapsed;
            *self = TitleClock::new();
            fps
        })
    }
}

/// What `--seconds` reports: frame rate, frame-time spread and pacing, how
/// much of each frame the work took, input lag, and how much of the
/// processor this process used while the window ran. Every time goes into
/// a fixed histogram (`frames::Histogram`), so a long run stays the same size.
struct Report {
    start: Instant,
    cpu_start: f64,
    last: Instant,
    /// Present to present.
    frame_ms: Histogram,
    /// How much one frame's length differs from the one before: even pacing is near 0,
    /// alternating 8 and 16 ms frames show as 8.
    jitter_ms: Histogram,
    last_frame_ms: Option<f64>,
    /// From reading input to handing the frame to `present`: the frame's work, without the wait for the monitor.
    work_ms: Histogram,
    started: bool,
    /// Frames presented but not yet seen on screen: (present number, when input was read).
    waiting: VecDeque<(u32, i64)>,
    /// Input lag of each frame seen on screen: input read to the refresh that showed it.
    lag_ms: Histogram,
}

impl Report {
    fn new() -> Self {
        let now = Instant::now();
        Report {
            start: now,
            cpu_start: process_cpu_seconds(),
            last: now,
            frame_ms: Histogram::default(),
            jitter_ms: Histogram::default(),
            last_frame_ms: None,
            work_ms: Histogram::default(),
            started: false,
            waiting: VecDeque::new(),
            lag_ms: Histogram::default(),
        }
    }

    /// The frame's work took `ms`, input to present.
    fn worked(&mut self, ms: f64) {
        if self.started {
            self.work_ms.add(ms);
        }
    }

    /// Frame number `count` went to the window with input read at `input_at`.
    fn presented(&mut self, count: Option<u32>, input_at: i64) {
        if let Some(n) = count {
            self.waiting.push_back((n, input_at));
            if self.waiting.len() > 16 {
                self.waiting.pop_front(); // never shown (minimized, covered)
            }
        }
    }

    /// The monitor has shown up to frame `shown.0`, at time `shown.1`.
    fn shown(&mut self, shown: Option<(u32, i64)>) {
        let Some((newest, at)) = shown else { return };
        while let Some(&(n, input_at)) = self.waiting.front() {
            if n > newest {
                break;
            }
            // Only the newest one's refresh time is known; older ones were replaced or shown earlier.
            if n == newest {
                self.lag_ms.add(qpc_ms(input_at, at));
            }
            self.waiting.pop_front();
        }
    }

    fn frame(&mut self) {
        let now = Instant::now();
        if !self.started {
            // The first frame includes startup; measure from its end.
            *self = Report { started: true, ..Report::new() };
            return;
        }
        let ms = (now - self.last).as_secs_f64() * 1000.0;
        self.frame_ms.add(ms);
        if let Some(before) = self.last_frame_ms {
            self.jitter_ms.add((ms - before).abs());
        }
        (self.last, self.last_frame_ms) = (now, Some(ms));
    }

    fn elapsed(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// The `--seconds` line. After the keys it always had: `frame_ms_worst`,
    /// `frames_late` (frames over 1.5 times the median: a missed refresh),
    /// `frame_jitter_ms_p99` (how much a frame's length differs from the one
    /// before, near 0 when evenly paced), and `work_ms_p99` and
    /// `work_ms_worst` (input read to present: the frame's own work, the budget's share).
    fn finish(self, renderer: &str, adapter: &str, size: (usize, usize), vsync: bool) -> String {
        let seconds = self.elapsed();
        let cpu = process_cpu_seconds() - self.cpu_start;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let frames = self.frame_ms.len();
        let (median, p99) =
            (self.frame_ms.percentile(0.5).unwrap_or(0.0), self.frame_ms.percentile(0.99).unwrap_or(0.0));
        let (lag_median, lag_p99) = (self.lag_ms.percentile(0.5), self.lag_ms.percentile(0.99));
        let line = JsonLine::start()
            .str("command", "window")
            .str("renderer", renderer)
            .str("adapter", adapter)
            .int("width", size.0)
            .int("height", size.1)
            .bool("vsync", vsync)
            .num("seconds", seconds)
            .int("frames", frames)
            .num("fps", frames as f64 / seconds.max(1e-9))
            .num("frame_ms_median", median)
            .num("frame_ms_p99", p99)
            .num("cpu_percent", 100.0 * cpu / (seconds * cores).max(1e-9))
            .num("cpu_threads_busy", cpu / seconds.max(1e-9));
        // From reading input to the monitor showing the frame (null if Windows gave no frame statistics).
        let line = match (lag_median, lag_p99) {
            (Some(m), Some(p)) => line.num("input_lag_ms_median", m).num("input_lag_ms_p99", p),
            _ => line.null("input_lag_ms_median").null("input_lag_ms_p99"),
        };
        line.int("input_lag_frames", self.lag_ms.len())
            .num("frame_ms_worst", self.frame_ms.max())
            .int("frames_late", self.frame_ms.above(median * 1.5))
            .num("frame_jitter_ms_p99", self.jitter_ms.percentile(0.99).unwrap_or(0.0))
            .num("work_ms_p99", self.work_ms.percentile(0.99).unwrap_or(0.0))
            .num("work_ms_worst", self.work_ms.max())
            .finish()
    }
}

/// A reload ends a recording: it was made in the old scene, so it is saved
/// pointing at a copy of that scene, where it still replays. Returns what
/// the title says.
fn end_recording_on_reload(mut script: Script, path: &str, old_text: &str) -> String {
    match crate::live::keep_scene_copy(path, old_text) {
        Ok(copy) => {
            script.scene = Some(copy.clone());
            save_recording(&script);
            format!(" | recording saved with the old scene in {copy} (the scene reloaded)")
        }
        Err(e) => {
            eprintln!("{e}");
            save_recording(&script);
            " | recording saved, but its scene copy wasn't (the scene reloaded)".into()
        }
    }
}

fn save_recording(script: &Script) {
    match std::fs::write(RECORDING_FILE, script.to_text()) {
        Ok(()) => println!(
            "saved {RECORDING_FILE} ({} frames). Replay it: lumel play {RECORDING_FILE} --film film.png",
            script.steps.len()
        ),
        Err(e) => eprintln!("can't write {RECORDING_FILE}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumel::control::script::WorldTag;
    use lumel::control::Key;

    #[test]
    fn an_exported_game_has_no_dev_keys() {
        let shipped: Vec<u32> = (0..=255).filter(|&code| dev_key(code, false).is_some()).collect();
        assert!(shipped.is_empty(), "keys still doing dev tools in a game: {shipped:?}");
        let dev = (0..=255).filter(|&code| dev_key(code, true).is_some()).count();
        assert_eq!(dev, TOGGLES.len() + 2, "F T V B P G, R and F2 in lumel.exe");
    }

    #[test]
    fn a_bound_button_goes_up_once_and_only_after_it_went_down() {
        let (mut pending, mut held) = (Input::default(), 0u64);
        let aim = Button::MOUSE_RIGHT;
        bound_button(&mut pending, &mut held, aim, false);
        assert_eq!((pending.bound_up, held), (0, 0), "a release without a press (it went down elsewhere)");
        bound_button(&mut pending, &mut held, aim, true);
        assert_eq!((pending.bound_down, held), (aim.bit(), aim.bit()));
        // Losing the keyboard lets it go, as the window does on FocusLost.
        pending.bound_up |= std::mem::take(&mut held);
        assert_eq!(pending.bound_up, aim.bit());
        bound_button(&mut pending, &mut held, aim, false);
        assert_eq!(held, 0, "the late release changes nothing more");
    }

    #[test]
    fn a_recording_names_the_world_it_was_made_in() {
        let world = World::Stress { objects: 777 };
        let mut player = Player::new(world.default_camera(), 1.0, false);
        let mut script = new_recording(&mut player, &Default::default(), (world, None));
        script.steps.push(Input::default().hold(Key::W));
        let back = Script::parse(&script.to_text()).unwrap();
        assert_eq!(back.world, Some(WorldTag::Stress { objects: 777 }));
        assert_eq!(World::from_tag(back.world), world);
    }

    /// A coin, a button that starts a door, and a spawner, on a floor.
    const SCENE: &str = "lumel scene 1\nstart 0 1 6 0 0\nobject coin\n  shape box\n  at 0 1 2\n  size 0.5\n  \
        spin 0 2 0\n  collectible\nobject button\n  shape box\n  at 0 1 0\n  solid off\n  trigger start door\nobject door\n  \
        shape box\n  at 0 1 -3\n  mover 0 4 -3 1 waiting\nobject maker\n  at 0 1 -5\n  spawner 0.5 3 coin copy\n\
        object coin copy\n  shape box\n  size 0.5\n  collectible\n  template\nobject floor\n  shape grid 30 4\n";

    #[test]
    fn the_window_and_play_reach_the_same_world_at_every_step() {
        let scene_file = lumel::scene_file::parse(SCENE).0;
        let fresh = || Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let (mut game, mut settings) = (fresh(), lumel::render::RenderSettings::default());
        let mut player = Player::new(scene_file.start_camera(), 1.0, false);
        let mut recording = Some(new_recording(&mut player, &settings, (World::Demo, None)));
        let mut states = Vec::new();
        for i in 0..400 {
            let mut input = if i % 200 < 150 { Input::default().hold(Key::W) } else { Input::default().hold(Key::S) };
            if i == 200 || i == 230 {
                input = input.press(Toggle::Pause);
            }
            // Walk from step 50 to 300 (G), jumping now and then.
            if i == 50 || i == 300 {
                input = input.press(Toggle::Mode);
            }
            if i % 70 < 10 {
                input = input.hold(Key::Space);
            }
            step(&mut player, &mut game, &mut settings, input, &mut recording, &mut Session::none());
            states.push((game.summary(), player));
        }
        assert!(game.score() >= 2, "the run collects something: {}", game.summary());
        assert!(states.iter().any(|(_, p)| p.mode == Mode::Walk && !p.walker.on_ground), "it jumped while walking");
        assert!(states.iter().any(|(_, p)| p.walker.standing_on.is_some()), "it stood on the floor");

        let script = Script::parse(&recording.unwrap().to_text()).unwrap();
        let (mut replayed, mut replay_settings) = (fresh(), lumel::render::RenderSettings::default());
        script.settings.apply(&mut replay_settings);
        let mut replay_player = crate::play::start_player(&script, &replayed, scene_file.start_camera(), 9.0);
        let mut k = 0;
        replay(&mut replayed, &mut replay_player, &mut replay_settings, &script.steps, |frame, g, p| {
            assert_eq!((g.summary(), *p), states[frame - 1], "step {frame}");
            k = frame;
        });
        assert_eq!(k, 400);
    }

    /// A walk scene: a floor, a moving platform, a step, a wall and a coin.
    const WALK_SCENE: &str = "lumel scene 1\nstart 3 2.101 0 0 0\nplayer walk\nobject floor\n  shape box\n  \
        at 0 -0.5 0\n  size 40 1 40\nobject lift\n  shape box\n  at 3 0.25 0\n  size 3 0.5 3\n  mover 3 2 -4 2\n\
        object step\n  shape box\n  at -3 0.15 2\n  size 2 0.3 2\nobject wall\n  shape box\n  at 0 1.5 -8\n  \
        size 12 3 1\nobject coin\n  shape box\n  at -3 0.6 0\n  size 0.4\n  collectible\n";

    #[test]
    fn a_1200_step_walk_is_the_same_twice_and_in_play() {
        let scene_file = lumel::scene_file::parse(WALK_SCENE).0;
        let fresh = || Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let run = || {
            let (mut game, mut settings) = (fresh(), lumel::render::RenderSettings::default());
            let mut player = Player::new(scene_file.start_camera(), 0.0, false);
            player.set_mode(game.mode());
            let mut recording = Some(new_recording(&mut player, &settings, (World::Demo, None)));
            let mut states = Vec::new();
            for i in 0..1200u32 {
                let keys = [Key::W, Key::A, Key::S, Key::D];
                let mut input = Input::default().hold(keys[(i / 90) as usize % 4]);
                input.turn = [((i / 40) % 3) as i32 * 900 - 900, 0];
                if i % 110 < 15 {
                    input = input.hold(Key::Space);
                }
                step(&mut player, &mut game, &mut settings, input, &mut recording, &mut Session::none());
                states.push((game.summary(), player, game.touched().join(",")));
            }
            (states, recording.unwrap())
        };
        let (states, recording) = run();
        assert_eq!(run().0, states, "the same 1,200 steps give the same world twice");
        assert!(states.iter().any(|(_, p, _)| p.walker.standing_on == Some(1)), "it rode the lift");
        assert!(states.iter().any(|(_, p, _)| !p.walker.on_ground), "it jumped");
        let walls = states.iter().filter(|(_, _, hit)| hit.split(',').any(|h| ["step", "wall"].contains(&h)));
        assert!(walls.count() > 0, "it walked into the step or the wall");

        let script = Script::parse(&recording.to_text()).unwrap();
        assert_eq!(script.mode, Some(Mode::Walk), "the recording says it walks");
        let (mut replayed, mut replay_settings) = (fresh(), lumel::render::RenderSettings::default());
        let mut replay_player = crate::play::start_player(&script, &replayed, scene_file.start_camera(), 9.0);
        let mut k = 0;
        replay(&mut replayed, &mut replay_player, &mut replay_settings, &script.steps, |f, g, p| {
            assert_eq!((g.summary(), *p, g.touched().join(",")), states[f - 1], "step {f}");
            k = f;
        });
        assert_eq!(k, 1200);
    }

    #[test]
    fn starting_on_vulkan_by_flag_says_so_and_the_scenes_d3d12_then_switches() {
        use lumel::control::command::{Ease, SceneValue, Value};
        let scene_file = lumel::scene_file::parse("lumel scene 1\nrenderer d3d12\n").0;
        let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        // `--vulkan`: Vulkan draws, and the property says it, so scripts read what draws.
        let kind = first_renderer(&mut game, Some(Kind::Vulkan));
        assert_eq!(kind, Kind::Vulkan);
        assert_eq!(game.scene_property(SceneValue::Renderer), Value::Name("vulkan".into()));
        let seen = WindowOptions::of(&game);
        // Setting the scene's own d3d12 (a bind, a script) is a change, and switches.
        game.set_scene(SceneValue::Renderer, Value::Name("d3d12".into()), 0.0, Ease::Linear).unwrap();
        let wanted = WindowOptions::of(&game);
        assert_eq!(switch_to(&seen, &wanted, kind, false), Some(Kind::D3d12));
        assert_eq!(switch_to(&seen, &wanted, kind, true), None, "--cpu never switches");
        // Without the flag: the scene's (Direct3D 12 when it says none), and nothing to say.
        let scene_file = lumel::scene_file::parse("lumel scene 1\n").0;
        let mut plain = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        assert_eq!(first_renderer(&mut plain, None), Kind::D3d12);
        assert!(plain.scene_props().is_none(), "the property was left as the file has it");
        // A renderer that can't start gives way to the other.
        assert_eq!((Kind::D3d12.other(), Kind::Vulkan.other()), (Kind::Vulkan, Kind::D3d12));
    }

    #[test]
    fn the_command_lines_renderer_wins_over_the_scenes() {
        use lumel::control::command::{SceneValue, Value};
        let cli = |args: &str| crate::cli::parse_os(args.split_whitespace().map(Into::into)).unwrap();
        let vulkan_scene = || {
            let scene_file = lumel::scene_file::parse("lumel scene 1\nrenderer vulkan\n").0;
            Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap()
        };
        let mut game = vulkan_scene();
        assert_eq!(first_renderer(&mut game, renderer_flag(&cli("--d3d12"))), Kind::D3d12, "--d3d12 wins");
        assert_eq!(game.scene_property(SceneValue::Renderer), Value::Name("d3d12".into()));
        assert_eq!(first_renderer(&mut vulkan_scene(), renderer_flag(&cli("--gpu"))), Kind::Vulkan, "--gpu names none");
        assert_eq!(first_renderer(&mut vulkan_scene(), renderer_flag(&cli("--vulkan"))), Kind::Vulkan);
        assert!(crate::cli::parse_os(["--vulkan", "--d3d12"].map(Into::into)).is_err(), "one renderer at a time");
    }

    #[test]
    fn the_no_ui_warning_names_the_api_not_the_flag() {
        // Vulkan may come from the scene's `renderer`, not only `--vulkan`.
        let said = no_ui_warning(Kind::Vulkan);
        assert_eq!(said, "Vulkan doesn't draw UI yet; the window shows the world without it");
    }

    #[test]
    fn falling_out_of_the_world_cuts_to_the_start_like_a_kill() {
        let scene_file = lumel::scene_file::parse("lumel scene 1\nstart 0 1.6 0 0 0\nplayer walk\n").0;
        let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        player.set_mode(game.mode());
        let mut settings = lumel::render::RenderSettings::default();
        player.camera.position.y = -60.0;
        let back = step(&mut player, &mut game, &mut settings, Input::default(), &mut None, &mut Session::none());
        assert!(back, "no blend from below");
        assert_eq!(player.camera.position, scene_file.start_camera().position);
    }

    #[test]
    fn a_recording_started_mid_run_replays_to_the_same_world() {
        let dir = std::env::temp_dir().join(format!("lumel-midrun-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("here.scene");
        std::fs::write(&path, SCENE).unwrap();
        let path = path.to_str().unwrap();
        let scene_file = lumel::scene_file::parse(SCENE).0;
        let fresh = || Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
        let (mut game, mut settings) = (fresh(), lumel::render::RenderSettings::default());
        let mut player = Player::new(scene_file.start_camera(), 1.0, false);
        let mut watch = SceneFileWatch::new(path, None).unwrap();
        let mut recording = None;
        let mut states = Vec::new();
        for i in 0..400 {
            if i == 100 {
                assert!(game.score() >= 1 && game.steps() == 100, "a coin is gone already: {}", game.summary());
                recording =
                    toggle_recording(recording, &mut game, &mut player, &settings, (World::Demo, Some(&mut watch)));
            }
            let input = if i % 200 < 150 { Input::default().hold(Key::W) } else { Input::default().hold(Key::S) };
            step(&mut player, &mut game, &mut settings, input, &mut recording, &mut Session::none());
            if i >= 100 {
                states.push((game.summary(), player));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        let script = Script::parse(&recording.unwrap().to_text()).unwrap();
        assert_eq!(script.steps.len(), 300);
        let (mut replayed, mut replay_settings) = (fresh(), lumel::render::RenderSettings::default());
        script.settings.apply(&mut replay_settings);
        let mut replay_player = crate::play::start_player(&script, &replayed, scene_file.start_camera(), 9.0);
        replay(&mut replayed, &mut replay_player, &mut replay_settings, &script.steps, |f, g, p| {
            assert_eq!((g.summary(), *p), states[f - 1], "step {f} of the recording");
        });
    }

    /// The menu scene's UI, its start menu up.
    fn menu_session(scene: Option<&str>) -> Session {
        let files = ["scenes/menu.ui".to_string(), "scenes/hud.ui".to_string()];
        Session::new(&files, &[], scene, World::Demo, (1280, 720)).unwrap()
    }

    #[test]
    fn a_text_field_gets_characters_edit_keys_and_pastes_and_swallows_other_keys() {
        use lumel::ui::field::Edit;
        let key = |code, shift, ctrl| Event::Key { code, down: true, repeat: false, shift, ctrl };
        let mut high = None;
        let mut typing = |e: Event| field_typing(&e, || Some("two\r\nlines\u{F710}\n".into()), &mut high);
        assert_eq!(typing(Event::Char { unit: 0xF710 }), Some(String::new()), "an edit key's character is no text");
        assert_eq!(typing(Event::Char { unit: 'é' as u16 }), Some("é".into()));
        // A character past U+FFFF arrives as two units.
        assert_eq!(typing(Event::Char { unit: 0xD83D }), Some(String::new()));
        assert_eq!(typing(Event::Char { unit: 0xDE00 }), Some("😀".into()));
        assert_eq!(typing(Event::Char { unit: 0x08 }), Some(String::new()), "Backspace's character is its key's job");
        assert_eq!(typing(key(vk::LEFT, true, true)), Some(Edit::Left.code(true, true).to_string()));
        assert_eq!(typing(key(vk::letter(b'Z'), true, true)), Some(Edit::Redo.code(false, false).to_string()));
        assert_eq!(typing(key(vk::letter(b'V'), false, true)), Some("two  lines".into()), "one line");
        assert_eq!(typing(key(vk::letter(b'G'), false, false)), Some(String::new()), "G doesn't reach the game");
        assert_eq!(typing(key(vk::ESCAPE, false, false)), None);
        assert_eq!(typing(key(vk::DOWN, false, false)), None, "Down moves to the next button");
    }

    #[test]
    fn a_resize_without_ui_still_reaches_the_ui_state_and_one_with_ui_is_a_step_event() {
        let mut session = Session::none();
        let mut pending = Input::default();
        resized(&mut session, &mut pending, (2560, 1440));
        assert_eq!((session.state.size, pending.resize), ((2560, 1440), None), "UI files a reload adds start there");
        let mut menu = menu_session(None);
        resized(&mut menu, &mut pending, (800, 600));
        assert_eq!((menu.state.size, pending.resize), ((1280, 720), Some([800, 600])), "recorded on the next step");
    }

    #[test]
    fn a_held_escape_never_quits_by_repeating() {
        let escape = |repeat| Event::Key { code: vk::ESCAPE, down: true, repeat, shift: false, ctrl: false };
        let none = Session::none();
        assert!(quits(&none, &escape(false)), "without UI Escape quits, as before");
        assert!(!quits(&none, &escape(true)), "the repeat of an Escape that hid the last menu does not");
        assert!(!quits(&menu_session(None), &escape(false)), "a menu takes it");
    }

    #[test]
    fn auto_repeat_presses_nothing_in_a_menu() {
        let session = menu_session(None);
        let key = |code, repeat| Event::Key { code, down: true, repeat, shift: false, ctrl: false };
        assert_eq!(ui_key(&session, &key(vk::RETURN, false)), Some(UiKey::Accept));
        assert_eq!(ui_key(&session, &key(vk::ESCAPE, false)), Some(UiKey::Back));
        for code in [vk::RETURN, vk::ESCAPE, vk::DOWN, vk::SPACE] {
            assert_eq!(ui_key(&session, &key(code, true)), None, "held Escape must not run the menu's `back quit`");
        }
    }

    #[test]
    fn a_scene_action_cuts_to_the_new_start_and_live_reload_follows_it() {
        let dir = std::env::temp_dir().join(format!("lumel-next-scene-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ui = "lumel ui 1\nscreen m\n  input ui\n  shown\nbutton m/next\n  press scene two.scene\n\
            button m/again\n  press restart\n";
        std::fs::write(dir.join("m.ui"), ui).unwrap();
        std::fs::write(dir.join("one.scene"), "lumel scene 1\nstart 0 1 6 0 0\nui m.ui\n").unwrap();
        std::fs::write(dir.join("two.scene"), "lumel scene 1\nstart 5 1 5 0 0\nui m.ui\n").unwrap();
        let one = dir.join("one.scene").to_str().unwrap().to_string();
        let mut session =
            Session::new(&[dir.join("m.ui").to_str().unwrap().into()], &[], Some(&one), World::Demo, (1280, 720))
                .unwrap();
        let mut watch = Some(SceneFileWatch::new(&one, None).unwrap());
        let scene_file = lumel::scene_file::read(&one).unwrap().0;
        let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        let mut settings = lumel::render::RenderSettings::default();
        let press = Input::default().press_ui(UiKey::Accept);
        let back = step(&mut player, &mut game, &mut settings, press, &mut None, &mut session);
        follow_scene(&mut watch, &session);
        let two = dir.join("two.scene").to_str().unwrap().to_string();
        assert!(back, "no blended frame sliding from the old scene's spot");
        assert_eq!(player.camera.position.x, 5.0, "at the new scene's start");
        assert_eq!(watch.as_ref().map(|w| w.path()), Some(two.as_str()), "R and edits go to the scene running now");
        let down = Input::default().press_ui(UiKey::Down);
        step(&mut player, &mut game, &mut settings, down, &mut None, &mut session);
        let back = step(&mut player, &mut game, &mut settings, press, &mut None, &mut session);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(back, "restart cuts too");
    }

    #[test]
    fn a_window_resized_while_recording_replays_its_clicks_the_same() {
        let scene_file = lumel::scene_file::read("scenes/menu.scene").unwrap().0;
        let fresh = || Game::from_scene_file(&scene_file, std::path::Path::new("scenes")).unwrap();
        let (mut game, mut settings) = (fresh(), lumel::render::RenderSettings::default());
        let mut player = Player::new(scene_file.start_camera(), 0.0, false);
        let mut session = menu_session(Some("scenes/menu.scene"));
        let mut recording = Some(new_recording(&mut player, &settings, (World::Demo, None)));
        record_ui(recording.as_mut().unwrap(), &session);
        // Resized to 640x360, then a click on Options where it is at that size.
        let mut resized = Input::default();
        resized.resize = Some([640, 360]);
        step(&mut player, &mut game, &mut settings, resized, &mut recording, &mut session);
        let mut click = Input::default().press_ui(UiKey::Click);
        click.pointer = Some(session.middle_of("menu/options", (640, 360), None, &Values::of(&game)).unwrap());
        step(&mut player, &mut game, &mut settings, click, &mut recording, &mut session);
        assert!(session.state.stack.contains(&session.ui.screen("options").unwrap()), "the click opened Options");

        let script = Script::parse(&recording.unwrap().to_text()).unwrap();
        let mut again = menu_session(Some("scenes/menu.scene"));
        again.state = lumel::ui::UiState::from_words(&again.ui, script.ui_state.as_deref().unwrap()).unwrap();
        let (mut replayed, mut player2) =
            (fresh(), crate::play::start_player(&script, &game, scene_file.start_camera(), 9.0));
        crate::play::replay(
            &mut replayed,
            &mut player2,
            &mut settings,
            &mut again,
            (&script.steps, &[], &[], &[], &script.typed),
            |_, _, _, _, _, _| {},
        )
        .unwrap();
        assert_eq!(again.state, session.state, "the replay opened Options too");
    }

    /// `play::replay` without UI, calling `each` with the frame, the world and the player.
    fn replay(
        game: &mut Game,
        player: &mut Player,
        settings: &mut lumel::render::RenderSettings,
        steps: &[Input],
        mut each: impl FnMut(usize, &Game, &Player),
    ) {
        let mut session = Session::none();
        crate::play::replay(game, player, settings, &mut session, (steps, &[], &[], &[], &[]), |f, g, p, _, _, _| {
            each(f, g, p)
        })
        .unwrap();
    }

    #[test]
    fn a_recording_takes_the_fingerprint_of_the_models_as_they_are_now() {
        let dir = std::env::temp_dir().join(format!("lumel-rec-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let obj = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        std::fs::write(dir.join("tri.obj"), obj).unwrap();
        let path = dir.join("here.scene");
        std::fs::write(&path, "lumel scene 1\nobject tri\n  shape model tri.obj\n").unwrap();
        let mut watch = SceneFileWatch::new(path.to_str().unwrap(), None).unwrap();
        // The model changes; the scene file doesn't, so nothing reloads.
        std::fs::write(dir.join("tri.obj"), obj.replace("v 0 1 0", "v 0 2 0")).unwrap();
        let mut game = Game::from_scene(Default::default(), Camera::new(Default::default()));
        let mut player = Player::new(Camera::new(Default::default()), 0.0, false);
        let place = (World::Demo, Some(&mut watch));
        let script = toggle_recording(None, &mut game, &mut player, &Default::default(), place).unwrap();
        let now = lumel::scene_file::read(path.to_str().unwrap()).unwrap().0.fingerprint(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(script.fingerprint, Some(now), "play would refuse a recording that matches");
    }

    #[test]
    fn a_recording_made_in_a_scene_names_the_scene_file() {
        let mut player = Player::new(World::Demo.default_camera(), 1.0, false);
        let watch = SceneFileWatch::new("scenes/demo.scene", None).unwrap();
        let mut script = new_recording(&mut player, &Default::default(), (World::Demo, Some(&watch)));
        script.steps.push(Input::default());
        let text = script.to_text();
        let scenes = std::path::Path::new("scenes");
        let fingerprint = lumel::scene_file::read("scenes/demo.scene").unwrap().0.fingerprint(scenes);
        assert!(text.contains(&format!("\nscene scenes/demo.scene {fingerprint:016x}\n")), "{text}");
        assert!(!text.contains("world"), "{text}");
        let back = Script::parse(&text).unwrap();
        assert_eq!((back.scene.as_deref(), back.fingerprint), (Some("scenes/demo.scene"), Some(fingerprint)));
    }

    #[test]
    fn the_window_sends_each_step_of_sound_to_a_muted_device_and_none_without_sound() {
        let mut settings = lumel::render::RenderSettings::default();
        let mut run = |path: &str, steps: usize| {
            let (scene_file, _) = lumel::scene_file::read(path).unwrap();
            let dir = std::path::Path::new(path).parent().unwrap();
            let mut game = Game::from_scene_file(&scene_file, dir).unwrap();
            let mut player = Player::new(scene_file.start_camera(), 1.0, false);
            let ui = crate::ui_run::paths(Some((path, &scene_file)), &[]);
            let mut session = Session::new(&ui, &[], Some(path), World::Demo, (1280, 720)).unwrap();
            let mut audio = None;
            for i in 0..steps {
                let input =
                    if i == 2 { Input::default().press_ui(UiKey::Accept) } else { Input::default().hold(Key::W) };
                session.step(&mut player, &mut game, &input, &mut settings);
                feed_sound(&mut audio, &session.sound, true);
            }
            audio.map(|(output, _): (Output, u64)| (output.stats(), session.sound.time()))
        };
        assert!(run("scenes/menu.scene", 30).is_none(), "a scene without sounds opens no device");
        let (stats, time) = run("scenes/sound.scene", 120).expect("a scene with sounds plays");
        assert_eq!(time, 120 * 800);
        assert_eq!((stats.dropped, stats.held, stats.device.as_deref()), (0, 0, None), "{stats:?}");
    }
}
