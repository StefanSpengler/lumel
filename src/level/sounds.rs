//! The checks on a level's sounds: cue names (unique, and every `sound`,
//! `emitter` and `music` naming one), and the sound files on disk (there,
//! and readable). The `sound` line itself is read in `crate::audio`, which
//! level and UI files share.

use super::values::{bad, Bad};
use super::{Level, Problem, Property};

/// The cue names in the file, as a fix lists them.
fn names(level: &Level) -> String {
    let names: Vec<&str> = level.sounds.iter().map(|c| c.value.name.as_str()).collect();
    match names.is_empty() {
        true => "declare it at the top: sound NAME FILE.wav".into(),
        false => format!("use one of: {}, or declare it at the top", names.join(", ")),
    }
}

fn unknown(level: &Level, keyword: &str, cue: &str) -> Bad {
    bad("unknown_cue", format!("{keyword} names the cue '{cue}', but no sound line has that name"), names(level))
}

/// Cue names across the file: duplicates, unknown names, sounds nothing plays.
pub(super) fn cue_checks(level: &Level) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    for (i, cue) in level.sounds.iter().enumerate() {
        let name = &cue.value.name;
        if let Some(first) = level.sounds[..i].iter().find(|c| c.value.name.eq_ignore_ascii_case(name)) {
            let what = format!("two cues are called '{name}' (the other is on line {})", first.line);
            found.push((cue.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
    }
    if let Some(music) = level.music.as_ref().filter(|m| level.cue(&m.value).is_none()) {
        found.push((music.line, unknown(level, "music", &music.value), true));
    }
    for object in &level.objects {
        for p in &object.properties {
            let (Property::Sound(cue) | Property::Emitter(cue)) = &p.value else { continue };
            if level.cue(cue).is_none() {
                found.push((p.line, unknown(level, p.value.keyword(), cue), true));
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
pub(super) fn problems(level: &Level, dir: &std::path::Path) -> Vec<Problem> {
    let mut out = Vec::new();
    for cue in &level.sounds {
        for file in &cue.value.files {
            let (kind, what) = match std::fs::read(dir.join(file)) {
                Err(_) => ("missing_sound", format!("the sound file {file} is not there")),
                Ok(bytes) => match crate::audio::load_shared(&bytes) {
                    Ok(_) => continue,
                    Err(why) => ("broken_sound", format!("the sound file {file} doesn't read: {why}")),
                },
            };
            let fix = "put a .wav or .qoa file there (relative to this level) or fix the path".into();
            out.push(Problem { line: cue.line, kind, what, fix, error: true });
        }
    }
    out
}
