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
    let hint = crate::script::did_you_mean(cue, scene_file.sounds.iter().map(|c| c.value.name.as_str()));
    let what = format!("{keyword} names the cue '{cue}'{hint}, but no sound line has that name");
    bad("unknown_cue", what, names(scene_file))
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
    found.extend(bus_checks(&scene_file.buses, scene_file.sounds.iter().map(|c| (c.line, &c.value))));
    if let Some(music) = scene_file.music.as_ref().filter(|m| scene_file.cue(&m.value).is_none()) {
        found.push((music.line, unknown(scene_file, "music", &music.value), true));
    }
    let mut buses: Vec<String> = crate::audio::Bus::DEFAULTS.iter().map(|d| d.to_string()).collect();
    buses.extend(scene_file.buses.iter().map(|b| b.value.name.clone()));
    for object in &scene_file.objects {
        for p in &object.properties {
            let cue = match &p.value {
                Property::Sound(cue) => cue,
                Property::Emitter(e) => {
                    if let Some(bus) = e.bus.as_ref().filter(|b| !buses.contains(b)) {
                        found.push((p.line, unknown_bus(&buses, "emitter", bus), true));
                    }
                    &e.cue
                }
                Property::Do(crate::control::command::Command::PlaySound(s)) => {
                    if let Some(bus) = s.bus.as_ref().filter(|b| !buses.contains(b)) {
                        found.push((p.line, unknown_bus(&buses, "play-sound", bus), true));
                    }
                    if scene_file.cue(&s.cue).is_none() {
                        found.push((p.line, unknown(scene_file, "play-sound", &s.cue), true));
                    }
                    continue;
                }
                _ => continue,
            };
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

/// A bus name nothing declares, with a guess at the one meant.
fn unknown_bus(known: &[String], what: &str, name: &str) -> Bad {
    let hint = crate::script::did_you_mean(name, known.iter().map(String::as_str));
    let what = format!("{what} names the bus '{name}'{hint}, but no bus line declares it");
    bad("unknown_bus", what, format!("declare it above: bus {name} (buses: {})", known.join(", ")))
}

/// The bus lines (each once, a parent declared above it, at most
/// `audio::MAX_BUSES` in all) and every cue's bus (declared): a scene's and a
/// UI file's alike.
pub fn bus_checks<'a>(
    buses: &[super::Placed<crate::audio::BusLine>],
    cues: impl Iterator<Item = (usize, &'a crate::audio::CueLine)>,
) -> Vec<(usize, Bad, bool)> {
    let mut found = Vec::new();
    let mut above: Vec<String> = crate::audio::Bus::DEFAULTS.iter().map(|d| d.to_string()).collect();
    for (i, b) in buses.iter().enumerate() {
        let name = &b.value.name;
        if let Some(first) = buses[..i].iter().find(|o| o.value.name == *name) {
            let what = format!("two bus lines declare '{name}' (the other is on line {})", first.line);
            found.push((b.line, bad("duplicate_name", what, "keep one; case doesn't count"), true));
        }
        if let Some(parent) = b.value.parent.as_ref().filter(|p| !above.contains(p)) {
            found.push((b.line, unknown_bus(&above, &format!("bus {name}"), parent), true));
        }
        if !above.contains(name) {
            above.push(name.clone());
        }
    }
    if above.len() > crate::audio::MAX_BUSES {
        let what = format!("{} buses are declared, but a game has at most {}", above.len(), crate::audio::MAX_BUSES);
        found.push((buses.last().map_or(0, |b| b.line), bad("out_of_range", what, "merge some buses"), true));
    }
    for (line, cue) in cues {
        if let Some(bus) = cue.bus.as_ref().filter(|b| !above.contains(b)) {
            found.push((line, unknown_bus(&above, &format!("sound {}", cue.name), bus), true));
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
