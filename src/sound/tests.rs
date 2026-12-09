//! A game's sound step by step: touches, emitters, music kept or
//! crossfaded, UI sounds and volumes, reloads, and the mix following it.

use super::*;
use crate::audio::{encode_wav, render, Bus, Event, Source};
use crate::camera::Camera;
use crate::game::{Event as GameEvent, Game};
use crate::math::Vec3;
use crate::ui::{Request, Stepped};

const SCENE: &str = "\
lumel scene 1
sound coin coin.wav
sound hum hum.wav 3d loop
sound song song.wav bus music loop
music song

object coin
  shape ring
  template
  collectible
  sound coin

object engine
  shape box
  at 3 0 0
  emitter hum
";

/// A folder with the three sounds and the scene, and the scene read.
fn setup(name: &str) -> (PathBuf, SceneFile) {
    let dir = std::env::temp_dir().join(format!("lumel-game-sound-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, value) in [("coin.wav", 0.5), ("hum.wav", 0.25), ("song.wav", 0.125)] {
        std::fs::write(dir.join(file), encode_wav(&vec![value; 2000])).unwrap();
    }
    let scene_file = crate::scene_file::parse(SCENE).0;
    (dir, scene_file)
}

fn plays(events: &[Timed]) -> Vec<(u32, Option<Vec3>, f32)> {
    events
        .iter()
        .filter_map(|e| match e.event {
            Event::Play(p) => Some((p.voice.0, p.position, p.volume)),
            _ => None,
        })
        .collect()
}

fn step(sound: &mut GameSound, stepped: &Stepped, game: &Game) -> Vec<Timed> {
    sound.react(stepped, game);
    sound.end_step(game, &Camera::new(Vec3::ZERO));
    sound.last_events().to_vec()
}

#[test]
fn without_cues_nothing_happens() {
    let mut sound = GameSound::new();
    sound.load(None, &Ui::default());
    let game = Game::from_scene(crate::scene::Scene::default(), Camera::new(Vec3::ZERO));
    assert!(!sound.active());
    assert_eq!(step(&mut sound, &Stepped::default(), &game), []);
    assert_eq!(sound.time(), 800);
}

#[test]
fn touches_emitters_and_music_play_at_their_steps() {
    let (dir, scene_file) = setup("parts");
    let mut game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.follow(false);
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    // Step 0: the music, the listener, the engine's hum at the engine.
    let first = step(&mut sound, &Stepped::default(), &game);
    assert_eq!(plays(&first), [(1, None, 1.0), (2, Some(Vec3::new(3.0, 0.0, 0.0)), 1.0)]);
    assert!(matches!(first[1].event, Event::SetListener(_)), "{first:?}");
    assert_eq!(sound.started, [(0, "song".to_string()), (0, "hum".to_string())]);
    // A copy of the coin template is collected: the coin cue, unnamed.
    let got = Stepped { events: vec![GameEvent::Collected("coin #3".into())], ..Stepped::default() };
    let second = step(&mut sound, &got, &game);
    assert_eq!(plays(&second), [(0, None, 1.0)]);
    assert!(second.iter().all(|e| e.time == 800));
    // The engine goes: its voice stops.
    game.remove(game.find("engine").unwrap());
    let third = step(&mut sound, &Stepped::default(), &game);
    assert!(third.iter().any(|e| e.event == Event::Stop(VoiceId(2))), "{third:?}");
    assert_eq!(sound.mixer().unwrap().voices().filter(|v| v.voice == VoiceId(2) && !v.fading).count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn music_carries_on_for_the_same_cue_and_crossfades_to_another() {
    let (dir, scene_file) = setup("music");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    step(&mut sound, &Stepped::default(), &game);
    // A restart: the same music goes on; the emitter starts again.
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let again = step(&mut sound, &Stepped::default(), &game);
    assert_eq!(plays(&again).iter().map(|p| p.0).collect::<Vec<_>>(), [3]);
    // Another scene with other music: the old fades out over a second, the new in.
    let other = crate::scene_file::parse(&SCENE.replace("music song", "music hum")).0;
    sound.load(Some((&other, &dir)), &Ui::default());
    let mut all = Vec::new();
    for _ in 0..CROSSFADE_STEPS + 1 {
        all.extend(step(&mut sound, &Stepped::default(), &game));
    }
    let volumes = |v: u32| -> Vec<f32> {
        all.iter()
            .filter_map(|e| if let Event::SetVolume(VoiceId(x), to) = e.event { (x == v).then_some(to) } else { None })
            .collect()
    };
    let (out, into) = (volumes(1), volumes(4));
    assert_eq!((out.len(), into.len()), (CROSSFADE_STEPS as usize, CROSSFADE_STEPS as usize));
    assert_eq!((out[0], out[59], into[0], into[59]), (1.0 - 1.0 / 60.0, 0.0, 1.0 / 60.0, 1.0));
    assert!(all.iter().any(|e| e.event == Event::Stop(VoiceId(1))));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ui_sounds_and_bus_volumes() {
    let (dir, _) = setup("ui");
    std::fs::write(dir.join("m.ui"), "lumel ui 1\nsound click coin.wav bus ui\n").unwrap();
    let ui = Ui::read(&[dir.join("m.ui").to_string_lossy().into_owned()]).unwrap();
    let game = Game::from_scene(crate::scene::Scene::default(), Camera::new(Vec3::ZERO));
    let mut sound = GameSound::new();
    sound.load(None, &ui);
    let requests = vec![
        Request::Sound { file: 0, cue: "CLICK".into() },
        Request::Sound { file: 1, cue: "click".into() }, // no such file: nothing
        Request::Volume { bus: Bus::Music, percent: -30, relative: true },
        Request::Volume { bus: Bus::Music, percent: -90, relative: true },
    ];
    let events = step(&mut sound, &Stepped { requests, ..Stepped::default() }, &game);
    let cue = sound.cue(Scope::Ui(0), "click").unwrap();
    assert!(matches!(events[0].event, Event::Play(p) if p.source == Source::Cue(cue)));
    assert_eq!(
        (events[1].event, events[2].event),
        (Event::SetBusVolume(Bus::Music, 0.7), Event::SetBusVolume(Bus::Music, 0.0))
    );
    assert_eq!(sound.volume(Bus::Music), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_script_fade_moves_a_bus_and_the_players_own_change_stops_it() {
    let (dir, scene_file) = setup("fade");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    sound.fade_bus(Bus::Music, 0.0, 4, crate::game::Ease::Linear);
    step(&mut sound, &Stepped::default(), &game);
    assert_eq!(sound.volume(Bus::Music), 75, "a quarter of the way after one of four steps");
    let set = Stepped {
        requests: vec![Request::Volume { bus: Bus::Music, percent: 90, relative: false }],
        ..Stepped::default()
    };
    step(&mut sound, &set, &game);
    for _ in 0..3 {
        step(&mut sound, &Stepped::default(), &game);
    }
    assert_eq!(sound.volume(Bus::Music), 90, "the fade let go of the bus");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_changed_file_is_read_again_and_the_mix_matches_the_offline_render() {
    let (dir, scene_file) = setup("reload");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.follow(true);
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let mut events = Vec::new();
    events.extend(step(&mut sound, &Stepped::default(), &game));
    assert_eq!(sound.reload(), Ok(false), "nothing changed");
    let before = (sound.cue(Scope::Scene, "coin").unwrap(), sound.bank_version);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("coin.wav"), encode_wav(&vec![0.75; 2000])).unwrap();
    assert_eq!(sound.reload(), Ok(true));
    let after = sound.cue(Scope::Scene, "coin").unwrap();
    assert!(after == before.0 && sound.bank_version > before.1, "the same cue, its sound read again");
    assert_eq!(sound.bank_from(), 800, "the device swaps it at the next step, as this mix does");
    let got = Stepped { events: vec![GameEvent::Collected("coin".into())], ..Stepped::default() };
    events.extend(step(&mut sound, &got, &game));
    let played_new = |e: &Timed| matches!(e.event, Event::Play(p) if p.source == Source::Cue(after));
    assert!(events.iter().any(played_new), "the coin plays the new sound");
    for _ in 0..3 {
        events.extend(step(&mut sound, &Stepped::default(), &game));
    }
    let offline = render(sound.bank(), &MixerSettings::default(), &events, 5 * 800);
    assert_eq!(sound.recording.as_deref(), Some(&offline[..]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn checking_a_scene_and_loading_its_sounds_decode_each_file_once() {
    let (dir, _) = setup("once");
    // A file no other test has: its first decode is this test's.
    std::fs::write(dir.join("coin.wav"), encode_wav(&vec![0.3125; 2222])).unwrap();
    std::fs::write(dir.join("a.scene"), SCENE).unwrap();
    let (scene_file, problems) = crate::scene_file::read(dir.join("a.scene").to_str().unwrap()).unwrap();
    assert!(!problems.iter().any(|p| p.error), "{problems:?}");
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let again = crate::audio::load_shared(&std::fs::read(dir.join("coin.wav")).unwrap()).unwrap();
    let coin = sound.bank().cues[sound.cue(Scope::Scene, "coin").unwrap().0 as usize].sounds[0];
    assert!(std::sync::Arc::ptr_eq(&sound.bank().sounds[coin.0 as usize].samples, &again.samples));
    // Other bytes are another sound.
    let other = crate::audio::load_shared(&encode_wav(&vec![0.3125; 2224])).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&other.samples, &again.samples));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn growing_a_bank_the_device_holds_copies_no_samples() {
    let (dir, scene_file) = setup("grow");
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let device = sound.bank().clone(); // the device thread's copy
                                       // Another scene with one more file: the bank grows.
    std::fs::write(dir.join("boom.wav"), encode_wav(&vec![0.6; 2000])).unwrap();
    let other = crate::scene_file::parse(&SCENE.replace(
        "music song
",
        "music song
sound boom boom.wav
",
    ))
    .0;
    sound.load(Some((&other, &dir)), &Ui::default());
    let grown = sound.bank();
    assert!(!std::sync::Arc::ptr_eq(&device, grown) && grown.sounds.len() == device.sounds.len() + 1);
    for (old, new) in device.sounds.iter().zip(&grown.sounds) {
        assert!(std::sync::Arc::ptr_eq(&old.samples, &new.samples), "the same samples, not a copy");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn saving_a_sound_file_again_and_again_keeps_one_copy() {
    let (dir, scene_file) = setup("saves");
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let sounds = sound.bank().sounds.len();
    for i in 0..20 {
        // Each save a new length, so its change time and its bytes differ.
        std::fs::write(dir.join("coin.wav"), encode_wav(&vec![0.5; 2000 + 2 * i])).unwrap();
        let path = dir.join("coin.wav");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(i as u64 + 1);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        assert_eq!(sound.reload(), Ok(true), "save {i}");
    }
    assert_eq!(sound.bank().sounds.len(), sounds, "the bank holds each file once");
    let coin = sound.bank().cues[sound.cue(Scope::Scene, "coin").unwrap().0 as usize].sounds[0];
    assert_eq!(sound.bank().sounds[coin.0 as usize].frames(), 1000 + 19, "the last save");
    let _ = std::fs::remove_dir_all(dir);
}

/// Saves `bytes` as `file` with a later change time than any save before it.
fn save(dir: &Path, file: &str, bytes: &[u8], later_by: u64) {
    let path = dir.join(file);
    std::fs::write(&path, bytes).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(later_by);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
}

fn playing(sound: &GameSound, voice: VoiceId) -> bool {
    sound.mixer().unwrap().voices().any(|v| v.voice == voice && !v.fading)
}

#[test]
fn a_broken_save_keeps_the_old_sound_playing() {
    let (dir, scene_file) = setup("broken");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.follow(false);
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    step(&mut sound, &Stepped::default(), &game);
    // Half written: the music's file won't read.
    save(&dir, "song.wav", b"RIFF....WAVEjunk", 1);
    let err = sound.reload().unwrap_err();
    assert!(err.contains("song.wav"), "{err}");
    for _ in 0..3 {
        step(&mut sound, &Stepped::default(), &game);
    }
    assert!(playing(&sound, VoiceId(1)), "the music goes on with the old sound");
    let song = sound.bank().cues[sound.cue(Scope::Scene, "song").unwrap().0 as usize].sounds[0];
    assert_eq!(sound.bank().sounds[song.0 as usize].frames(), 1000);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn music_and_emitters_whose_file_was_broken_play_once_it_is_fixed() {
    let (dir, scene_file) = setup("fixed");
    save(&dir, "song.wav", b"RIFF....WAVEjunk", 1);
    save(&dir, "hum.wav", b"RIFF....WAVEjunk", 1);
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.follow(false);
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    step(&mut sound, &Stepped::default(), &game);
    step(&mut sound, &Stepped::default(), &game);
    assert!(!playing(&sound, VoiceId(1)) && !playing(&sound, VoiceId(2)), "nothing to play");
    // The scene restarts: still the same music, still nothing.
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    step(&mut sound, &Stepped::default(), &game);
    save(&dir, "song.wav", &encode_wav(&vec![0.125; 2000]), 2);
    save(&dir, "hum.wav", &encode_wav(&vec![0.25; 2000]), 2);
    assert_eq!(sound.reload(), Ok(true));
    let events = step(&mut sound, &Stepped::default(), &game);
    let started: Vec<&str> = sound.started.iter().filter(|s| s.0 == 3).map(|s| s.1.as_str()).collect();
    assert_eq!(started, ["song", "hum"], "{events:?}");
    let live = sound.mixer().unwrap().voices().filter(|v| !v.fading).count();
    assert_eq!(live, 2, "the music and the engine's hum play again");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_name_ending_in_a_number_is_its_own_object_and_copies_find_their_template() {
    let (dir, _) = setup("names");
    let text = "lumel scene 1
sound coin coin.wav
sound hum hum.wav 3d loop

object engine #1
  shape box
                  emitter hum

object coin #1
  shape box
  collectible
  sound coin
";
    let scene_file = crate::scene_file::parse(text).0;
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let first = step(&mut sound, &Stepped::default(), &game);
    assert_eq!(plays(&first).len(), 1, "engine #1 hums: {first:?}");
    let got = Stepped { events: vec![GameEvent::Collected("coin #1".into())], ..Stepped::default() };
    assert_eq!(plays(&step(&mut sound, &got, &game)).len(), 1, "coin #1 has its own sound line");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_touch_plays_an_objects_sound_once_however_many_parts_it_has() {
    let (dir, scene_file) = setup("once-a-step");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    step(&mut sound, &Stepped::default(), &game);
    let triggered =
        |by: &str| GameEvent::Triggered { by: by.into(), action: crate::scene_file::Action::Start, target: "x".into() };
    let events = vec![
        GameEvent::Collected("coin #2".into()),
        triggered("coin #2"),
        triggered("coin #2"),
        GameEvent::Collected("coin #3".into()),
    ];
    let got = step(&mut sound, &Stepped { events, ..Stepped::default() }, &game);
    assert_eq!(plays(&got).len(), 2, "once for each of the two copies: {got:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn switching_music_mid_crossfade_fades_from_where_it_is() {
    let (dir, scene_file) = setup("refade");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default()); // song, voice 1
    step(&mut sound, &Stepped::default(), &game);
    let other = crate::scene_file::parse(&SCENE.replace("music song", "music hum")).0;
    sound.load(Some((&other, &dir)), &Ui::default()); // hum fades in
    let mut last = Vec::new();
    for _ in 0..CROSSFADE_STEPS / 2 {
        last = step(&mut sound, &Stepped::default(), &game);
    }
    let hum = |events: &[Timed]| -> Vec<(u32, f32)> {
        events
            .iter()
            .filter_map(|e| if let Event::SetVolume(v, to) = e.event { Some((v.0, to)) } else { None })
            .collect()
    };
    // Voice 1 is the song fading out; the other one is the hum fading in.
    let (voice, half) = *hum(&last).iter().find(|(v, _)| *v != 1).expect("the new music fading in");
    assert!(half > 0.4 && half < 0.6, "{half}");
    // Back to the first scene's music half way: the hum fades out from half, not from full.
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let next = step(&mut sound, &Stepped::default(), &game);
    let out = hum(&next).into_iter().find(|(v, _)| *v == voice).expect("the hum fades").1;
    assert!(out < half && out > half - 0.05, "{out} after {half}");
    let _ = std::fs::remove_dir_all(dir);
}
