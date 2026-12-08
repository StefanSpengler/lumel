//! (ignored) What an orbit camera with wall collision costs each step on the
//! stress world (every object solid): the same walking run with and without
//! the camera, 15 runs each in turns, median and spread of microseconds a
//! step, and the difference. Release builds only.
//! `cargo test --release --test camera_speed -- --ignored --nocapture`

use lumel::control::{Input, Key, Mode, Player};
use lumel::demo::{build_stress, World, STRESS_OBJECTS};
use lumel::game::{advance, Cameras, Game};
use lumel::render::RenderSettings;
use std::time::Instant;

const STEPS: usize = 1200;

const STRESS: World = World::Stress { objects: STRESS_OBJECTS };

const ORBIT: &str = "lumel scene 1\ncamera follow\n  mode orbit\n  shoulder 0.5\n  smooth 0.05\n  collide 0.2\n";

/// The orbit plus the building blocks at work every step: a looping track on
/// fov, offset and roll, and a wheel binding turned every step.
const BLOCKS: &str = "lumel scene 1\nbind wheel add camera follow distance -0.01\n\
    camera follow\n  mode orbit\n  offset 0.5 1.6 0\n  smooth 0.05\n  collide 0.2\n\
    track sway\n  camera follow\n  loop\n  playing\n  key 0 fov 60\n  key 1 fov 70 smooth\n  key 2 fov 60\n\
    key 0 offset 0.5 1.6 0\n  key 2 offset -0.5 1.6 0\n  key 0 rotate 0 0 0\n  key 1 rotate 0 0 5\n  key 2 rotate 0 0 0\n";

fn world(scene: Option<&str>) -> Game {
    let mut game = Game::from_scene(build_stress(STRESS_OBJECTS), STRESS.default_camera());
    if let Some(text) = scene {
        let (scene_file, problems) = lumel::scene_file::parse(text);
        assert!(problems.iter().all(|p| !p.error), "{problems:?}");
        game.set_binds(&scene_file);
        game.set_cameras(Cameras::new(scene_file.camera_setup().unwrap()));
    }
    game
}

/// Microseconds a step of a 20 s walk through the world, turning as it goes.
fn run(scene: Option<&str>) -> f64 {
    let mut game = world(scene);
    let mut player = Player::new(STRESS.default_camera(), 0.0, false);
    player.set_mode(Mode::Walk);
    let mut settings = RenderSettings::default();
    let started = Instant::now();
    for i in 0..STEPS {
        let mut input = Input::default().hold(Key::W).hold(Key::Shift);
        input.turn = [((i / 90) % 3) as i32 * 400 - 400, 0];
        input.wheel = (i % 2) as i16 * 2 - 1;
        advance(&mut player, &mut game, &input, &mut settings);
    }
    if scene.is_some() {
        assert!(game.camera_report(&player).is_some_and(|r| r.wanted > 0.0));
    }
    started.elapsed().as_secs_f64() * 1e6 / STEPS as f64
}

fn spread(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[0], v[v.len() - 1])
}

#[test]
#[ignore]
fn orbit_camera_step_times() {
    let (mut with, mut without, mut blocks) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..15 {
        without.push(run(None));
        with.push(run(Some(ORBIT)));
        blocks.push(run(Some(BLOCKS)));
    }
    let (m0, lo0, hi0) = spread(without);
    let (m1, lo1, hi1) = spread(with);
    let (m2, lo2, hi2) = spread(blocks);
    println!("stress world, walking, no camera:   {m0:.2} us a step ({lo0:.2} - {hi0:.2})");
    println!("stress world, walking, orbit + collide: {m1:.2} us a step ({lo1:.2} - {hi1:.2})");
    println!("the camera's share: {:.2} us a step", m1 - m0);
    println!("orbit + a playing track + a wheel binding: {m2:.2} us a step ({lo2:.2} - {hi2:.2})");
    println!("the blocks' share: {:.2} us a step", m2 - m1);
}
