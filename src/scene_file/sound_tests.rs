//! Tests for sounds in scenes: `sound` and `music` lines and the `sound`
//! and `emitter` parts read and write back, every problem names its line,
//! and the fingerprint counts the sound files (only for scenes with sounds).

use super::*;

const SCENE: &str = "\
lumel scene 1
sound coin coin.wav pitch 0.9 1.1 copies 4  # picked up
sound hum hum.qoa 3d 2 30 loop
sound song song.wav bus music loop
music song

object coin 1
  shape ring
  collectible
  sound coin

object engine
  shape box
  emitter hum
";

/// A folder of its own under the system's temp folder.
fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lumel-sound-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn kinds(text: &str) -> Vec<(usize, &'static str)> {
    parse(text).1.iter().map(|p| (p.line, p.kind)).collect()
}

#[test]
fn sounds_read_and_write_back_the_same() {
    let (scene_file, problems) = parse(SCENE);
    assert_eq!(problems, []);
    assert_eq!(scene_file.sounds.len(), 3);
    assert_eq!(scene_file.cue("COIN").map(|c| c.value.cue.max_copies), Some(4));
    assert_eq!(scene_file.music.as_ref().map(|m| m.value.as_str()), Some("song"));
    let engine = scene_file.find("engine").unwrap();
    let emitter = engine.get(|p| if let Property::Emitter(e) = p { Some(e.cue.clone()) } else { None });
    assert_eq!(emitter, Some("hum".into()));
    let text = scene_file.to_text();
    assert_eq!(parse(&text).0.to_text(), text);
    assert!(text.contains("sound coin coin.wav pitch 0.9 1.1 copies 4  # picked up\n"), "{text}");
}

#[test]
fn every_sound_problem_names_its_line() {
    let with = |extra: &str| SCENE.replacen("music song\n", extra, 1);
    assert_eq!(kinds(&with("music tune\n")), [(5, "unknown_cue")]);
    assert_eq!(kinds(&with("music song\nmusic song\n")), [(6, "duplicate_property")]);
    assert_eq!(kinds(&with("sound COIN a.wav\n")), [(5, "duplicate_name")]);
    assert_eq!(kinds(&with("sound coin\n")), [(5, "syntax")]);
    assert_eq!(kinds(&SCENE.replace("  sound coin", "  sound clink")), [(10, "unknown_cue")]);
    assert_eq!(kinds(&SCENE.replace("  emitter hum", "  emitter")), [(14, "syntax")]);
    // A sound on something nothing touches is a warning; music after an object an error.
    assert_eq!(kinds(&SCENE.replace("  emitter hum", "  sound hum")), [(14, "unused_sound")]);
    assert_eq!(kinds(&format!("{SCENE}music song\n")), [(15, "syntax")]);
}

#[test]
fn sound_files_must_be_there_and_read() {
    let dir = folder("files");
    std::fs::write(dir.join("coin.wav"), crate::audio::encode_wav(&[0.0, 0.0, 0.5, 0.5])).unwrap();
    std::fs::write(dir.join("hum.qoa"), b"qoaf broken").unwrap();
    let path = dir.join("a.scene");
    std::fs::write(&path, SCENE).unwrap();
    let (_, problems) = read(path.to_str().unwrap()).unwrap();
    let got: Vec<_> = problems.iter().map(|p| (p.line, p.kind)).collect();
    assert_eq!(got, [(3, "broken_sound"), (4, "missing_sound")]);
    assert!(problems[1].what.contains("song.wav"), "{}", problems[1].what);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_fingerprint_counts_sound_files_only_when_there_are_sounds() {
    let dir = folder("print");
    let bare = parse("lumel scene 1\nobject a\n  shape box\n").0;
    let plain = bare.fingerprint(&dir);
    assert_eq!(plain, write::fnv1a(bare.to_text().as_bytes()), "no sounds: the text alone");
    let scene_file = parse(SCENE).0;
    let missing = scene_file.fingerprint(&dir);
    std::fs::write(dir.join("coin.wav"), crate::audio::encode_wav(&[0.0, 0.0])).unwrap();
    let one = scene_file.fingerprint(&dir);
    std::fs::write(dir.join("coin.wav"), crate::audio::encode_wav(&[0.5, 0.5])).unwrap();
    let changed = scene_file.fingerprint(&dir);
    assert!(missing != one && one != changed);
    // Comments on sound lines don't count.
    assert_eq!(parse(&SCENE.replace("# picked up", "")).0.fingerprint(&dir), changed);
    let _ = std::fs::remove_dir_all(dir);
}
