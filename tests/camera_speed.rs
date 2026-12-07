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

fn world(camera: bool) -> Game {
    let mut game = Game::from_scene(build_stress(STRESS_OBJECTS), STRESS.default_camera());
    if camera {
        let text = "lumel level 1\ncamera follow\n  mode orbit\n  shoulder 0.5\n  smooth 0.05\n  collide 0.2\n";
        game.set_cameras(Cameras::new(lumel::level::parse(text).0.camera_setup().unwrap()));
    }
    game
}

/// Microseconds a step of a 20 s walk through the world, turning as it goes.
fn run(camera: bool) -> f64 {
    let mut game = world(camera);
    let mut player = Player::new(STRESS.default_camera(), 0.0, false);
    player.set_mode(Mode::Walk);
    let mut settings = RenderSettings::default();
    let started = Instant::now();
    for i in 0..STEPS {
        let mut input = Input::default().hold(Key::W).hold(Key::Shift);
        input.turn = [((i / 90) % 3) as i32 * 400 - 400, 0];
        advance(&mut player, &mut game, &input, &mut settings);
    }
    if camera {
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
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for _ in 0..15 {
        without.push(run(false));
        with.push(run(true));
    }
    let (m0, lo0, hi0) = spread(without);
    let (m1, lo1, hi1) = spread(with);
    println!("stress world, walking, no camera:   {m0:.2} us a step ({lo0:.2} - {hi0:.2})");
    println!("stress world, walking, orbit + collide: {m1:.2} us a step ({lo1:.2} - {hi1:.2})");
    println!("the camera's share: {:.2} us a step", m1 - m0);
}
