//! The interactive window: turns keys and mouse into one input per fixed
//! step, moves the player exactly as `rust3d play` does, and shows each
//! frame blended between the last two steps so motion stays smooth at any
//! frame rate. R records the steps to a script that `play` replays exactly.
//! Every key is also listed in `cli::USAGE` and README.md; keep the three in step.

use minifb::{Key as WindowKey, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};
use rust3d::camera::Camera;
use rust3d::control::script::{Script, StartSettings, MAX_FRAMES};
use rust3d::control::{radians_to_milli_degrees, Input, Key, Player, Toggle, STEP, STEPS_PER_SECOND};
use rust3d::render::Renderer;
use rust3d::scene::Scene;
use std::time::Instant;

/// Radians per pixel of mouse drag.
const MOUSE_SENSITIVITY: f32 = 0.005;
const SCREENSHOT_FILE: &str = "screenshot.png";
const RECORDING_FILE: &str = "recording.txt";
/// Longest stall (in seconds) that is caught up on afterwards; longer ones are skipped.
const MAX_CATCH_UP: f32 = 0.25;

const HELD: [(WindowKey, Key); 12] = [
    (WindowKey::W, Key::W),
    (WindowKey::A, Key::A),
    (WindowKey::S, Key::S),
    (WindowKey::D, Key::D),
    (WindowKey::Space, Key::Space),
    (WindowKey::Q, Key::Q),
    (WindowKey::LeftShift, Key::Shift),
    (WindowKey::RightShift, Key::Shift),
    (WindowKey::Up, Key::Up),
    (WindowKey::Down, Key::Down),
    (WindowKey::Left, Key::Left),
    (WindowKey::Right, Key::Right),
];

const TOGGLES: [(WindowKey, Toggle); 5] = [
    (WindowKey::F, Toggle::Shadows),
    (WindowKey::T, Toggle::Antialias),
    (WindowKey::V, Toggle::View),
    (WindowKey::B, Toggle::Boxes),
    (WindowKey::P, Toggle::Pause),
];

pub fn run(scene: &Scene, renderer: &mut Renderer, camera: Camera, time: f32) -> Result<(), String> {
    let (width, height) = (renderer.width(), renderer.height());
    let mut window = Window::new("rust3d", width, height, WindowOptions::default())
        .map_err(|e| format!("can't open a window: {e}"))?;
    window.set_target_fps(144);

    let mut player = Player::new(camera, time, false);
    // The camera and time before the last step; frames are blended from here.
    let (mut camera_before, mut time_before) = (player.camera, player.time());
    // Presses and mouse turns waiting for the next step.
    let mut pending = Input::default();
    let mut recording: Option<Script> = None;
    let (mut lag, mut last_frame, mut last_mouse) = (0.0f32, Instant::now(), None);
    let (mut frames, mut fps_timer) = (0u32, Instant::now());

    while window.is_open() && !window.is_key_down(WindowKey::Escape) {
        let now = Instant::now();
        lag += (now - last_frame).as_secs_f32().min(MAX_CATCH_UP);
        last_frame = now;

        for (key, toggle) in TOGGLES {
            if window.is_key_pressed(key, KeyRepeat::No) {
                pending = pending.press(toggle);
            }
        }
        if window.is_key_pressed(WindowKey::R, KeyRepeat::No) {
            recording = match recording.take() {
                Some(script) => {
                    save_recording(&script);
                    None
                }
                None => {
                    // Start the clock afresh so the script's start time is exactly the window's.
                    player.restart_clock();
                    Some(Script {
                        camera: Some(player.camera),
                        time: Some(player.time()),
                        paused: player.paused,
                        settings: StartSettings::of(&renderer.settings),
                        steps: Vec::new(),
                    })
                }
            };
        }
        last_mouse = mouse_turn(&window, &mut pending, last_mouse);
        let held: Vec<Key> = HELD.iter().filter(|(k, _)| window.is_key_down(*k)).map(|&(_, key)| key).collect();

        while lag >= STEP {
            let input = held.iter().fold(std::mem::take(&mut pending), |input, &key| input.hold(key));
            (camera_before, time_before) = (player.camera, player.time());
            player.advance(&input, &mut renderer.settings);
            if let Some(script) = &mut recording {
                script.steps.push(input);
                // `play` reads at most this many frames, so stop here.
                if script.steps.len() == MAX_FRAMES {
                    save_recording(script);
                    println!("recording stopped: one hour is the longest a script can be");
                    recording = None;
                }
            }
            lag -= STEP;
        }

        let blend = lag / STEP;
        let shown = Camera {
            position: camera_before.position.lerp(player.camera.position, blend),
            yaw: camera_before.yaw + (player.camera.yaw - camera_before.yaw) * blend,
            pitch: camera_before.pitch + (player.camera.pitch - camera_before.pitch) * blend,
            ..player.camera
        };
        let stats = renderer.render(scene, &shown, time_before + (player.time() - time_before) * blend);
        window
            .update_with_buffer(renderer.pixels(), width, height)
            .map_err(|e| format!("can't show the frame: {e}"))?;

        if window.is_key_pressed(WindowKey::F2, KeyRepeat::No) {
            match rust3d::png::save(SCREENSHOT_FILE, width, height, renderer.pixels()) {
                Ok(()) => println!("saved {SCREENSHOT_FILE}"),
                Err(e) => eprintln!("{e}"),
            }
        }

        frames += 1;
        let elapsed = fps_timer.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            let on_off = |b: bool| if b { "on" } else { "off" };
            let settings = &renderer.settings;
            window.set_title(&format!(
                "rust3d | {:.0} FPS | {} triangles | shadows {} (F) | anti-aliasing {} (T) | view {} (V) | boxes {} (B){}{}",
                frames as f32 / elapsed,
                stats.triangles,
                on_off(settings.shadows),
                on_off(settings.antialias),
                settings.view.name(),
                on_off(settings.boxes),
                if player.paused { " | paused (P)" } else { "" },
                match &recording {
                    Some(s) => format!(" | recording {:.0} s (R)", s.steps.len() as f32 / STEPS_PER_SECOND as f32),
                    None => String::new(),
                },
            ));
            (frames, fps_timer) = (0, Instant::now());
        }
    }
    if let Some(script) = recording {
        save_recording(&script);
    }
    Ok(())
}

/// Adds the mouse drag since last frame to the pending turn. Returns the
/// mouse position to compare with next frame.
fn mouse_turn(window: &Window, pending: &mut Input, last: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let dragging = window.get_mouse_down(MouseButton::Left) || window.get_mouse_down(MouseButton::Right);
    let (mx, my) = window.get_mouse_pos(MouseMode::Pass).filter(|_| dragging)?;
    if let Some((lx, ly)) = last {
        pending.turn[0] += radians_to_milli_degrees((mx - lx) * MOUSE_SENSITIVITY);
        pending.turn[1] += radians_to_milli_degrees(-(my - ly) * MOUSE_SENSITIVITY);
    }
    Some((mx, my))
}

fn save_recording(script: &Script) {
    match std::fs::write(RECORDING_FILE, script.to_text()) {
        Ok(()) => println!(
            "saved {RECORDING_FILE} ({} frames). Replay it: rust3d play {RECORDING_FILE} --film film.png",
            script.steps.len()
        ),
        Err(e) => eprintln!("can't write {RECORDING_FILE}: {e}"),
    }
}
