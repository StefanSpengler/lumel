//! The interactive window: reads keys and mouse, moves the camera, renders,
//! and shows the frame. All drawing happens in the library; this file only
//! handles input and display. Every key is also listed in `cli::USAGE` and
//! README.md; keep the three in step.

use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};
use rust3d::camera::Camera;
use rust3d::math::Vec3;
use rust3d::render::Renderer;
use rust3d::scene::Scene;
use std::time::Instant;

const MOVE_SPEED: f32 = 5.0;
const FAST_MOVE_SPEED: f32 = 14.0;
/// Radians per second for the arrow keys.
const TURN_SPEED: f32 = 1.8;
/// Radians per pixel of mouse drag.
const MOUSE_SENSITIVITY: f32 = 0.005;
const SCREENSHOT_FILE: &str = "screenshot.png";

pub fn run(scene: &Scene, renderer: &mut Renderer, mut camera: Camera) -> Result<(), String> {
    let (width, height) = (renderer.width(), renderer.height());
    let mut window = Window::new("rust3d", width, height, WindowOptions::default())
        .map_err(|e| format!("can't open a window: {e}"))?;
    window.set_target_fps(144);

    let mut last_frame = Instant::now();
    let mut anim_time = 0.0f32;
    let mut paused = false;
    let mut last_mouse: Option<(f32, f32)> = None;
    let (mut frames, mut fps_timer) = (0u32, Instant::now());

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let now = Instant::now();
        let dt = (now - last_frame).as_secs_f32().min(0.1);
        last_frame = now;
        if !paused {
            anim_time += dt;
        }

        if window.is_key_pressed(Key::F, KeyRepeat::No) {
            renderer.settings.shadows = !renderer.settings.shadows;
        }
        if window.is_key_pressed(Key::T, KeyRepeat::No) {
            renderer.settings.antialias = !renderer.settings.antialias;
        }
        if window.is_key_pressed(Key::P, KeyRepeat::No) {
            paused = !paused;
        }
        if window.is_key_pressed(Key::V, KeyRepeat::No) {
            renderer.settings.view = renderer.settings.view.next();
        }
        if window.is_key_pressed(Key::B, KeyRepeat::No) {
            renderer.settings.boxes = !renderer.settings.boxes;
        }

        last_mouse = mouse_look(&window, &mut camera, last_mouse);
        move_camera(&window, &mut camera, dt);

        let stats = renderer.render(scene, &camera, anim_time);
        window
            .update_with_buffer(renderer.pixels(), width, height)
            .map_err(|e| format!("can't show the frame: {e}"))?;

        if window.is_key_pressed(Key::F2, KeyRepeat::No) {
            match rust3d::png::save(SCREENSHOT_FILE, width, height, renderer.pixels()) {
                Ok(()) => println!("saved {SCREENSHOT_FILE}"),
                Err(e) => eprintln!("{e}"),
            }
        }

        frames += 1;
        let elapsed = fps_timer.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            let on_off = |b: bool| if b { "on" } else { "off" };
            window.set_title(&format!(
                "rust3d | {:.0} FPS | {} triangles | shadows {} (F) | anti-aliasing {} (T) | view {} (V) | boxes {} (B){}",
                frames as f32 / elapsed,
                stats.triangles,
                on_off(renderer.settings.shadows),
                on_off(renderer.settings.antialias),
                renderer.settings.view.name(),
                on_off(renderer.settings.boxes),
                if paused { " | paused (P)" } else { "" }
            ));
            (frames, fps_timer) = (0, Instant::now());
        }
    }
    Ok(())
}

/// Turns the camera while a mouse button is held. Returns the mouse position to compare with next frame.
fn mouse_look(window: &Window, camera: &mut Camera, last: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let dragging = window.get_mouse_down(MouseButton::Left) || window.get_mouse_down(MouseButton::Right);
    let (mx, my) = window.get_mouse_pos(MouseMode::Pass).filter(|_| dragging)?;
    if let Some((lx, ly)) = last {
        camera.rotate((mx - lx) * MOUSE_SENSITIVITY, -(my - ly) * MOUSE_SENSITIVITY);
    }
    Some((mx, my))
}

/// Arrow keys turn; W A S D move along the ground; Space and Q move up and down.
fn move_camera(window: &Window, camera: &mut Camera, dt: f32) {
    let axis = |pos: Key, neg: Key| {
        f32::from(u8::from(window.is_key_down(pos))) - f32::from(u8::from(window.is_key_down(neg)))
    };
    camera.rotate(axis(Key::Right, Key::Left) * TURN_SPEED * dt, axis(Key::Up, Key::Down) * TURN_SPEED * dt);

    let f = camera.forward();
    let flat_forward = Vec3::new(f.x, 0.0, f.z).normalize();
    let step = flat_forward * axis(Key::W, Key::S)
        + camera.right() * axis(Key::D, Key::A)
        + Vec3::UP * axis(Key::Space, Key::Q);
    if step.length() > 0.0 {
        let fast = window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift);
        camera.position += step.normalize() * (if fast { FAST_MOVE_SPEED } else { MOVE_SPEED } * dt);
    }
}
