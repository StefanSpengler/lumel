//! Tests for a camera's film lines (exposure, tonemap, white balance, auto
//! exposure): read from the scene file into the camera the frame draws with,
//! written back, checked, and changed by set, add and tracks.

use super::*;
use crate::control::command::{CameraValue, Command, FilmValue, Value};
use crate::control::{Input, Player};
use crate::render::{Auto, Curve, Film, Grade, Lens, RenderSettings};

fn start(text: &str) -> (Game, Player) {
    let (scene_file, problems) = crate::scene_file::parse(text);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    player.set_mode(game.mode());
    (game, player)
}

fn run(game: &mut Game, player: &mut Player, steps: usize) {
    let mut settings = RenderSettings::default();
    for _ in 0..steps {
        advance(player, game, &Input::default(), &mut settings);
    }
}

fn scene(camera: &str) -> String {
    format!("lumel scene 1\nstart 0 1.6 8 0 0\n\ncamera c\n  mode first-person\n{camera}\nobject floor\n  shape box\n")
}

const FILM: &str = "  exposure -1.5\n  tonemap neutral\n  white-balance 3200\n  tint -10\n  auto-exposure on\n  \
                    exposure-min 8\n  exposure-max 10\n  adapt-up 2\n  adapt-down 4\n  meter-target 0.25\n  \
                    bloom 0.2\n  bloom-radius 0.5\n  cdl-slope 1.1 1 0.9\n  contrast 1.2\n  lift 0 0 0.02\n  \
                    shadows-tint 0.9 1 1.1\n  split-balance 20\n  saturation 1.3\n  dither 2\n  vignette 0.3\n  \
                    natural-vignette on\n  distortion -0.1 0.02\n  panini 0.5\n  anti-aliasing taa\n  \
                    taa-feedback 0.94\n  taa-sharpen 0.4\n  depth-of-field on\n  f-stop 1.8\n  \
                    focus-distance 4.5\n  aperture-blades 6\n  shutter-angle 180\n  blur-samples 9\n  \
                    blur-max-length 0.04\n  blur-source objects\n";

#[test]
fn film_lines_reach_the_camera_the_frame_draws_with() {
    let (mut game, mut player) = start(&scene(FILM));
    run(&mut game, &mut player, 1);
    let want = Film {
        exposure: -1.5,
        curve: Curve::Neutral,
        white_balance: 3200.0,
        tint: -10.0,
        auto: Auto { on: true, min: 8.0, max: 10.0, up: 2.0, down: 4.0, target: 0.25 },
        bloom: 0.2,
        bloom_radius: 0.5,
        grade: Grade {
            slope: [1.1, 1.0, 0.9],
            contrast: 1.2,
            lift: [0.0, 0.0, 0.02],
            shadows: [0.9, 1.0, 1.1],
            split_balance: 20.0,
            saturation: 1.3,
            ..Grade::default()
        },
        dither: 2.0,
        lens: Lens { vignette: 0.3, natural_vignette: true, distortion: [-0.1, 0.02], panini: 0.5, ..Lens::default() },
        antialiasing: crate::render::taa::Method::Taa,
        taa_feedback: 0.94,
        taa_sharpen: 0.4,
        dof: crate::render::dof::Dof { on: true, f_stop: 1.8, focus_distance: 4.5, blades: 6.0, ..Default::default() },
        blur: crate::render::blur::Blur {
            shutter: 180.0,
            samples: 9.0,
            max_length: 0.04,
            source: crate::render::blur::Source::Objects,
        },
    };
    assert_eq!(game.view(&player).film, want, "a min above the default max still goes in");
    let (plain, player) = start(&scene(""));
    assert_eq!(plain.view(&player).film, Film::default(), "no film lines: the defaults");
}

#[test]
fn film_lines_write_back_as_read() {
    let (scene_file, problems) = crate::scene_file::parse(&scene(FILM));
    assert!(problems.is_empty(), "{problems:?}");
    let text = scene_file.to_text();
    for line in FILM.lines() {
        assert!(text.contains(line.trim()), "{line} in\n{text}");
    }
    assert_eq!(crate::scene_file::parse(&text).0.to_text(), text);
}

#[test]
fn check_names_every_wrong_film_line() {
    for (line, kind) in [
        ("  exposure 20", "out_of_range"),
        ("  tonemap filmic", "syntax"),
        ("  white-balance 1000", "out_of_range"),
        ("  auto-exposure yes", "syntax"),
        ("  meter-target 0", "out_of_range"),
        ("  exposure-min 7", "out_of_range"),
        ("  exposure-min 2\n  exposure-max 1", "out_of_range"),
    ] {
        let (_, problems) = crate::scene_file::parse(&scene(line));
        assert!(problems.iter().any(|p| p.error && p.kind == kind), "{line}: {problems:?}");
    }
}

#[test]
fn set_blends_film_numbers_and_switches_words_at_once() {
    let (mut game, mut player) = start(&scene(""));
    for line in ["set camera c exposure 2 0.5", "set camera c tonemap none", "set camera c auto-exposure on"] {
        game.run(&Command::parse_line(line).unwrap()).unwrap();
    }
    run(&mut game, &mut player, 15);
    let film = game.view(&player).film;
    assert!((film.exposure - 1.0).abs() < 1e-3, "half way, eased: {}", film.exposure);
    assert_eq!((film.curve, film.auto.on), (Curve::None, true));
    run(&mut game, &mut player, 15);
    assert_eq!(game.view(&player).film.exposure, 2.0);
    game.run(&Command::parse_line("add camera c white-balance -100000").unwrap()).unwrap();
    run(&mut game, &mut player, 1);
    assert_eq!(game.view(&player).film.white_balance, 1667.0, "add keeps to the range");
    let value = game.cameras().unwrap().value("c", CameraValue::Film(FilmValue::Tonemap));
    assert_eq!(value, Some(Value::Name("none".into())));
    assert!(Command::parse_line("set camera c tonemap filmic").is_err(), "only the four curves");
    game.run(&Command::parse_line("set camera c tonemap agx").unwrap()).unwrap();
    run(&mut game, &mut player, 1);
    assert_eq!(game.view(&player).film.curve, Curve::Agx);
}

#[test]
fn a_track_moves_exposure() {
    let text = "lumel scene 1\nstart 0 1.6 8 0 0\n\ncamera c\n  mode first-person\n\ntrack dusk\n  camera c\n  \
                playing\n  key 0 exposure 0\n  key 1 exposure -3\n\nobject floor\n  shape box\n";
    let (mut game, mut player) = start(text);
    run(&mut game, &mut player, 31);
    let half = game.view(&player).film.exposure;
    assert!(half < -0.5 && half > -2.5, "on its way: {half}");
    run(&mut game, &mut player, 60);
    assert_eq!(game.view(&player).film.exposure, -3.0);
}
