//! The checks on a scene's sounds: cue names (unique, and every `sound`,
//! `emitter` and `music` naming one), and the sound files on disk (there,
//! and readable). The `sound` line itself is read in `crate::audio`, which
//! scene and UI files share.

use super::values::{bad, Bad};
use super::{Problem, Property, SceneFile};

/// The cue names in the file, as a fix lists them.
fn names(scene_file: &SceneFile) -> String {
    let names: Vec<&str> = scene_file.sounds.iter().map(|c| c.value.name.as_str()).collect();
    match names.is_empty() {
        true => "declare it at the top: sound NAME FILE.wav".into(),
        false => format!("use one of: {}, or declare it at the top", names.join(", ")),
    }
}

fn unknown(scene_file: &SceneFile, keyword: &str, cue: &str) -> Bad {
    bad("unknown_cue", format!("{keyword} names the cue '{cue}', but no sound line has that name"), names(scene_file))
}

/// Cue names across the file: duplicates, unknown names, sounds nothing plays.
pub(super) fn cue_checks(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, cue) in scene_file.sounds.iter().enumerate() {
        let name = &cue.value.name;
        if let Some(first) = scene_file.sounds[..i].iter().find(|c| c.value.name.eq_ignore_ascii_case(name)) {
            let what = format!("two cues are called '{name}' (the other is on line {})", first.line);
            found.push((cue.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
    }
    if let Some(music) = scene_file.music.as_ref().filter(|m| scene_file.cue(&m.value).is_none()) {
        found.push((music.line, unknown(scene_file, "music", &music.value), true));
    }
    for object in &scene_file.objects {
        for p in &object.properties {
            let (Property::Sound(cue) | Property::Emitter(cue)) = &p.value else { continue };
            if scene_file.cue(cue).is_none() {
                found.push((p.line, unknown(scene_file, p.value.keyword(), cue), true));
            } else if p.value.keyword() == "sound" && !["collectible", "kill", "trigger"].iter().any(|k| object.has(k))
            {
                let what = format!("'{}' has a sound but nothing touches it off", object.name);
                let fix = "add collectible, kill or a trigger, or use emitter for a sound that plays on its own";
                found.push((p.line, bad("unused_sound", what, fix), false));
            }
        }
    }
    found
}

/// The sound files: each must be there and read as WAV or QOA (from `dir`).
pub(super) fn problems(scene_file: &SceneFile, dir: &std::path::Path) -> Vec<Problem> {
    let mut out = Vec::new();
    for cue in &scene_file.sounds {
        for file in &cue.value.files {
            let (kind, what) = match crate::assets::read(dir.join(file)) {
                Err(_) => ("missing_sound", format!("the sound file {file} is not there")),
                Ok(bytes) => match crate::audio::load_shared(&bytes) {
                    Ok(_) => continue,
                    Err(why) => ("broken_sound", format!("the sound file {file} doesn't read: {why}")),
                },
            };
            let fix = "put a .wav or .qoa file there (relative to this scene) or fix the path".into();
            out.push(Problem { line: cue.line, kind, what, fix, error: true });
        }
    }
    out
}
