//! An `emitter` line's own volume, pitch, range, bus and loop reach the
//! voice it starts, and a spawned copy carries its template's; a UI file's
//! `play-sound` plays its own cue; `stop-sound` stops by name, the music too.

use super::*;
use crate::audio::{encode_wav, Bus, Distance, Event, Play};
use crate::camera::Camera;
use crate::game::Game;
use crate::math::Vec3;
use crate::ui::Stepped;

const SCENE: &str = "\
lumel scene 1
bus machines effects
sound hum hum.wav
music hum

object engine
  shape box
  at 3 0 0
  emitter hum volume 0.5 pitch 1.5 range 2 20 bus machines loop on

object drone
  shape ball
  template
  emitter hum
";

#[test]
fn an_emitter_line_sets_its_voice() {
    let dir = std::env::temp_dir().join(format!("lumel-emitter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hum.wav"), encode_wav(&vec![0.25; 2000])).unwrap();
    let (scene_file, problems) = crate::scene_file::parse(SCENE);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let camera = Camera::new(Vec3::ZERO);
    sound.end_step(&game, &camera);
    let plays: Vec<Play> = sound
        .last_events()
        .iter()
        .filter_map(|e| if let Event::Play(p) = e.event { Some(p) } else { None })
        .filter(|p| p.position.is_some())
        .collect();
    let machines = sound.bus("machines").unwrap();
    assert_eq!(plays.len(), 1, "the template plays nothing");
    let p = plays[0];
    assert_eq!((p.volume, p.pitch, p.bus, p.looping), (0.5, 1.5, Some(machines), Some(true)));
    assert_eq!(p.distance, Some(Distance { reference: 2.0, max: 20.0, ..Distance::default() }));
    assert_eq!(p.position, Some(Vec3::new(3.0, 0.0, 0.0)));
    // A copy plays its template's line; destroyed, its voice stops.
    game.run(&crate::control::command::Command::parse_line("spawn drone at 0 1 0").unwrap()).unwrap();
    sound.end_step(&game, &camera);
    let copy = sound.last_events().iter().find_map(|e| match e.event {
        Event::Play(p) if p.position == Some(Vec3::new(0.0, 1.0, 0.0)) => Some(p),
        _ => None,
    });
    let copy = copy.expect("the copy's emitter starts");
    assert_eq!((copy.volume, copy.bus, copy.distance), (1.0, None, None), "the plain line plays as the cue says");
    assert_ne!(machines, Bus::EFFECTS);
    game.run(&crate::control::command::Command::parse_line("destroy drone #1").unwrap()).unwrap();
    let mut player = crate::control::Player::new(scene_file.start_camera(), 0.0, false);
    let events = game.step(&mut player);
    sound.react(&Stepped { events, ..Stepped::default() }, &game);
    sound.end_step(&game, &camera);
    assert!(sound.last_events().iter().any(|e| e.event == Event::Stop(copy.voice)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_ui_files_play_sound_plays_its_own_cue_and_stop_sound_stops_by_name() {
    let dir = std::env::temp_dir().join(format!("lumel-cue-scope-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (f, v) in [("a.wav", 0.1), ("b.wav", 0.2), ("s.wav", 0.3)] {
        std::fs::write(dir.join(f), encode_wav(&vec![v; 2000])).unwrap();
    }
    std::fs::write(dir.join("a.ui"), "lumel ui 1\nsound click a.wav\n").unwrap();
    std::fs::write(dir.join("b.ui"), "lumel ui 1\nsound click b.wav\nsound tock b.wav\n").unwrap();
    let ui = Ui::read(&["a.ui", "b.ui"].map(|f| dir.join(f).to_string_lossy().into_owned())).unwrap();
    let (scene_file, _) = crate::scene_file::parse("lumel scene 1\nsound song s.wav bus music loop\nmusic song\n");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &ui);
    let camera = Camera::new(Vec3::ZERO);
    sound.end_step(&game, &camera);
    assert!(sound.music.is_some(), "the music plays");
    let start = |ui_file| Start { volume: 1.0, pitch: 1.0, ui_file, ..Start::default() };
    sound.play_handle(1, "click", start(Some(1))).unwrap();
    sound.play_handle(2, "click", start(None)).unwrap();
    sound.play_handle(3, "tock", start(None)).unwrap();
    sound.end_step(&game, &camera);
    let (a, b) = (sound.cue(Scope::Ui(0), "click").unwrap(), sound.cue(Scope::Ui(1), "click").unwrap());
    assert_ne!(a, b);
    let voices: Vec<_> = sound.script_voices.iter().map(|v| v.voice).collect();
    let cue_of = |voice| {
        sound.last_events().iter().find_map(|e| match e.event {
            Event::Play(p) if p.voice == voice => Some(p.source),
            _ => None,
        })
    };
    assert_eq!(cue_of(voices[0]), Some(crate::audio::Source::Cue(b)), "b.ui's button plays b.ui's click");
    assert_eq!(cue_of(voices[1]), Some(crate::audio::Source::Cue(a)), "anyone else gets the first file's");
    // b.ui's click and tock are the same files: stopping tock must leave that click playing.
    sound.stop_cue("tock", 0);
    sound.stop_cue("song", 0);
    sound.end_step(&game, &camera);
    let stopped: Vec<_> =
        sound.last_events().iter().filter_map(|e| if let Event::Stop(v) = e.event { Some(v) } else { None }).collect();
    assert_eq!(stopped.len(), 2, "tock and the music: {stopped:?}");
    assert!(stopped.contains(&voices[2]) && !stopped.contains(&voices[0]) && !stopped.contains(&voices[1]));
    assert!(sound.music.is_none(), "the music is gone");
    let _ = std::fs::remove_dir_all(dir);
}
