//! A game's sound step by step: touches, emitters, music kept or
//! crossfaded, UI sounds and volumes, reloads, and the mix following it.

use super::*;
use crate::audio::{encode_wav, render, Bus, Event, Source};
use crate::camera::Camera;
use crate::game::{Event as GameEvent, Game};
use crate::math::Vec3;
use crate::ui::Stepped;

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
fn a_games_buses_join_the_tree_by_name_and_its_cues_play_in_them() {
    let (dir, _) = setup("ui");
    let ui_file = "lumel ui 1\nbus menu ui volume 0.5\nbus voice\nbus loop menu\nsound click coin.wav bus menu\n";
    std::fs::write(dir.join("m.ui"), ui_file).unwrap();
    std::fs::write(dir.join("n.ui"), "lumel ui 1\nbus voice music muted\n").unwrap();
    let files = ["m.ui", "n.ui"].map(|f| dir.join(f).to_string_lossy().into_owned());
    let ui = Ui::read(&files).unwrap();
    let game = Game::from_scene(crate::scene::Scene::default(), Camera::new(Vec3::ZERO));
    let mut sound = GameSound::new();
    sound.load(None, &ui);
    // A line that would hang a bus under one below it is left out (files can't, but a tree may grow).
    sound.declare(&[crate::audio::read_bus(&["menu", "loop"]).unwrap()]);
    let names: Vec<_> = sound.bus_list().into_iter().map(|b| (b.0, b.1)).collect();
    let under = |n: &str, p: &str| (n.to_string(), Some(p.to_string()));
    assert_eq!(
        names,
        [
            ("master".to_string(), None),
            under("music", "master"),
            under("effects", "master"),
            under("ui", "master"),
            under("menu", "ui"),
            under("voice", "music"),
            under("loop", "menu"),
        ],
        "voice moves under music; menu under loop would be a loop, so it stays"
    );
    let menu = sound.bus("MENU").unwrap();
    let events = step(&mut sound, &Stepped::default(), &game);
    let tree: Vec<Event> = events.iter().map(|e| e.event).filter(|e| !matches!(e, Event::SetListener(_))).collect();
    assert_eq!(
        tree,
        [
            Event::SetBusParent(menu, Bus::UI),
            Event::SetBusVolume(menu, 0.5),
            Event::SetBusParent(Bus(6), menu),
            Event::SetBusParent(Bus(5), Bus::MUSIC),
        ],
        "a declaration's start applies once: the second voice line moves it but doesn't mute it"
    );
    let cue = sound.cue(Scope::Ui(0), "click").unwrap();
    assert_eq!(sound.bank().cues[cue.0 as usize].bus, menu);
    // A new game keeps the tree and the volumes a player set.
    sound.fade_bus("menu", 80.0, false, 0, crate::game::Ease::Linear).unwrap();
    sound.load(None, &ui);
    assert_eq!(sound.volume(menu), 80.0);
    assert!(sound
        .fade_bus("menus", 1.0, false, 0, crate::game::Ease::Linear)
        .unwrap_err()
        .contains("did you mean menu?"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_bus_fade_moves_it_and_a_new_change_replaces_the_fade() {
    let (dir, scene_file) = setup("fade");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    sound.fade_bus("music", 0.0, false, 4, crate::game::Ease::Linear).unwrap();
    step(&mut sound, &Stepped::default(), &game);
    assert_eq!(sound.volume(Bus::MUSIC), 75.0, "a quarter of the way after one of four steps");
    sound.fade_bus("music", 15.0, true, 0, crate::game::Ease::Linear).unwrap();
    for _ in 0..3 {
        step(&mut sound, &Stepped::default(), &game);
    }
    assert_eq!(sound.volume(Bus::MUSIC), 90.0, "the fade let go of the bus");
    sound.mute_bus("music", true).unwrap();
    let events = step(&mut sound, &Stepped::default(), &game);
    assert!(events.iter().any(|e| e.event == Event::SetBusVolume(Bus::MUSIC, 0.0)));
    assert_eq!(sound.volume(Bus::MUSIC), 90.0, "muted keeps its volume");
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

/// A script's sound start: `pitch`, from `start` seconds in, looping as `looping` says (else as its cue).
fn start(pitch: f32, at: f32, looping: Option<bool>) -> Start {
    Start { at: None, bus: None, looping, volume: 1.0, pitch, fade: 0, start: at, ui_file: None }
}

/// Whether sound `handle` plays, as scripts are told (an ended one is let go: not there).
fn script_playing(sound: &GameSound, handle: u32) -> bool {
    sound.script_sounds().iter().any(|s| s.handle == handle && s.playing)
}

#[test]
fn script_sounds_end_on_time_and_a_fade_out_to_the_end_stays_one() {
    let (dir, scene_file) = setup("script-sounds");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    // coin.wav is 1000 stereo frames: 1.25 steps, so 2. At half pitch from 0.015 s in, what is left
    // plays twice as long: (1000/48000 - 0.015) * 2 = 0.7 steps, so 1 (not 1000/48000 * 2 - 0.015: 2).
    sound.play_handle(1, "coin", start(1.0, 0.0, None)).unwrap();
    sound.play_handle(2, "coin", start(0.5, 0.015, None)).unwrap();
    sound.play_handle(3, "hum", start(1.0, 0.0, None)).unwrap();
    step(&mut sound, &Stepped::default(), &game);
    assert_eq!((script_playing(&sound, 1), script_playing(&sound, 2)), (true, false));
    step(&mut sound, &Stepped::default(), &game);
    assert!(!script_playing(&sound, 1), "2 steps");
    assert!(script_playing(&sound, 3), "hum's cue loops");
    // Fading out to its end over 4 steps: a volume change meanwhile doesn't keep it going.
    assert!(sound.fade_sound(3, 0.0, 4, crate::game::Ease::Linear, true));
    assert!(sound.fade_sound(3, 0.5, 0, crate::game::Ease::Linear, false));
    for _ in 0..4 {
        step(&mut sound, &Stepped::default(), &game);
    }
    assert!(!script_playing(&sound, 3));
    assert!(!sound.fade_sound(99, 1.0, 0, crate::game::Ease::Linear, false), "no sound has handle 99");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ten_thousand_script_sounds_started_and_stopped_hold_nothing_more() {
    let (dir, scene_file) = setup("script-churn");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let held = |s: &GameSound| [s.script_voices.len(), s.voice_fades.len(), s.bus_fades.len(), s.events.len()];
    let mut after_warm_up = [0; 4];
    for round in 0..100u32 {
        // 100 a step: half stop at once, half fade out over 2 steps; one blends the music bus.
        for i in 0..100 {
            let handle = round * 100 + i + 1;
            sound.play_handle(handle, "hum", start(1.0, 0.0, None)).unwrap();
            assert!(sound.fade_sound(handle, 0.0, i % 2 * 2, crate::game::Ease::Linear, true));
        }
        sound.fade_bus("music", (round % 2 * 100) as f32, false, 3, crate::game::Ease::Linear).unwrap();
        step(&mut sound, &Stepped::default(), &game);
        if round == 9 {
            after_warm_up = held(&sound);
        }
    }
    assert!(held(&sound)[0] <= 256 && held(&sound)[1] <= 50, "{:?}", held(&sound));
    assert_eq!(held(&sound), after_warm_up, "[voices, voice fades, bus fades, events] flat after the warm-up");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_full_list_lets_ended_sounds_go_and_never_a_live_one() {
    let (dir, scene_file) = setup("script-room");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    sound.play_handle(1, "hum", start(1.0, 0.0, None)).unwrap();
    for h in 2..=256 {
        sound.play_handle(h, "coin", start(1.0, 0.0, None)).unwrap();
    }
    for _ in 0..2 {
        step(&mut sound, &Stepped::default(), &game);
    }
    // The coins ended: room for more, and the looping hum keeps its handle.
    sound.play_handle(257, "coin", start(1.0, 0.0, None)).unwrap();
    assert!(script_playing(&sound, 1));
    for h in 258..=511 {
        sound.play_handle(h, "hum", start(1.0, 0.0, None)).unwrap();
    }
    let full = sound.play_handle(512, "hum", start(1.0, 0.0, None)).unwrap_err();
    assert!(full.contains("at most 256 script sounds play at once"), "{full}");
    assert!(sound.fade_sound(1, 0.0, 0, crate::game::Ease::Linear, true), "the first is still reachable");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_music_by_handle_and_a_new_game_ends_the_old_games_sounds() {
    let (dir, scene_file) = setup("script-music");
    let game = Game::from_scene_file(&scene_file, &dir).unwrap();
    let mut sound = GameSound::new();
    sound.load(Some((&scene_file, &dir)), &Ui::default()); // song, voice 1
    step(&mut sound, &Stepped::default(), &game);
    assert!(sound.music_wants_handle());
    sound.name_music(7);
    assert!(!sound.music_wants_handle());
    let music = sound.script_sounds()[0].clone();
    assert_eq!((music.handle, music.cue.as_str(), music.bus.as_str(), music.looping), (7, "song", "music", true));
    assert!(sound.fade_sound(7, 0.2, 0, crate::game::Ease::Linear, false));
    assert_eq!(sound.script_sounds()[0].volume, 0.2);
    sound.play_handle(8, "hum", start(1.0, 0.0, Some(true))).unwrap();
    let hum = plays(sound.last_events()).last().unwrap().0;
    // A restart keeps the song: back at its own volume, the hum ends, and the handles start over.
    sound.load(Some((&scene_file, &dir)), &Ui::default());
    let events = step(&mut sound, &Stepped::default(), &game);
    assert!(events.iter().any(|e| e.event == Event::Stop(VoiceId(hum))), "{events:?}");
    assert!(events.iter().any(|e| e.event == Event::SetVolume(VoiceId(1), 1.0)), "{events:?}");
    assert!(sound.music_wants_handle() && sound.script_sounds().is_empty());
    // A script turned it down, then another scene's music: it fades out from there, not from full.
    sound.name_music(1);
    assert!(sound.fade_sound(1, 0.2, 0, crate::game::Ease::Linear, false));
    let other = crate::scene_file::parse(&SCENE.replace("music song", "music hum")).0;
    sound.load(Some((&other, &dir)), &Ui::default());
    let events = step(&mut sound, &Stepped::default(), &game);
    let mut out =
        events.iter().filter_map(|e| if let Event::SetVolume(VoiceId(1), v) = e.event { Some(v) } else { None });
    assert_eq!(out.next_back(), Some(0.2 - 0.2 / 60.0), "{events:?}");
    // A game swapped in without a load: its sounds end, the music plays on at its own volume.
    sound.name_music(1);
    let new_music = sound.music_handle().unwrap();
    assert!(sound.fade_sound(new_music, 0.5, 0, crate::game::Ease::Linear, false));
    sound.play_handle(2, "coin", start(1.0, 0.0, Some(true))).unwrap();
    sound.new_game();
    assert!(sound.music_wants_handle() && sound.script_sounds().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
