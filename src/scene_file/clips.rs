//! `clip NAME [weight W] [speed S] [time T] [loop on|off]`: how one clip of
//! an object's glTF model plays from the start (`crate::anim`; the game runs
//! it in `game::anim`). Repeatable, one line per clip. A line alone plays
//! the clip at weight 1; the values not written keep their defaults (speed
//! 1, time 0, loop on). `check` loads the model and refuses a clip it lacks
//! (`unknown_clip`, naming the clips it has) and a clip line on a shape
//! that has none (`no_clips`).

use super::values::{bad, limit, number, Bad};
use super::{Problem, Property, SceneFile, SceneFileTextures, Shape};
use std::path::Path;

/// One `clip` line.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipLine {
    /// The clip's name as written (one word; found in any case).
    pub name: String,
    pub weight: f32,
    pub speed: f32,
    pub time: f32,
    pub looping: bool,
}

/// How the line is written, for error messages.
pub const FORM: &str = "clip NAME [weight 0..1] [speed -100..100] [time SECONDS] [loop on|off]";

/// The words after `clip`.
pub(super) fn parse(args: &[&str]) -> Result<ClipLine, Bad> {
    let wrong = || bad("syntax", "this clip line doesn't read", format!("write it as {FORM}"));
    let [name, rest @ ..] = args else { return Err(wrong()) };
    let mut line = ClipLine { name: name.to_string(), weight: 1.0, speed: 1.0, time: 0.0, looping: true };
    if rest.len() % 2 != 0 {
        return Err(wrong());
    }
    let mut seen: Vec<String> = Vec::new();
    for pair in rest.chunks_exact(2) {
        let (key, value) = (pair[0].to_ascii_lowercase(), pair[1]);
        if seen.contains(&key) {
            return Err(bad("syntax", format!("this clip line gives {key} twice"), "write each value once"));
        }
        seen.push(key.clone());
        let ranged = |lo: f32, hi: f32| {
            number(value)
                .and_then(|v| limit(v, (lo..=hi).contains(&v), &format!("clip {key}"), &format!("from {lo} to {hi}")))
        };
        match key.as_str() {
            "weight" => line.weight = ranged(0.0, 1.0)?,
            "speed" => line.speed = ranged(-100.0, 100.0)?,
            "time" => line.time = ranged(0.0, 3600.0)?,
            "loop" if value.eq_ignore_ascii_case("on") => line.looping = true,
            "loop" if value.eq_ignore_ascii_case("off") => line.looping = false,
            _ => return Err(wrong()),
        }
    }
    Ok(line)
}

/// The line's words after `clip`, the values that differ from the defaults.
pub(super) fn text(c: &ClipLine) -> String {
    let n = super::write::number;
    let mut out = c.name.clone();
    if c.weight != 1.0 {
        out += &format!(" weight {}", n(c.weight));
    }
    if c.speed != 1.0 {
        out += &format!(" speed {}", n(c.speed));
    }
    if c.time != 0.0 {
        out += &format!(" time {}", n(c.time));
    }
    if !c.looping {
        out += " loop off";
    }
    out
}

/// Each clip line naming a clip its object's model lacks, or on a shape without clips.
pub(super) fn problems(scene_file: &SceneFile, dir: &Path, images: &SceneFileTextures) -> Vec<Problem> {
    let mut found = Vec::new();
    let mut loaded: Vec<(String, Option<Vec<String>>)> = Vec::new();
    for object in &scene_file.objects {
        let lines: Vec<_> = object.properties.iter().filter(|p| matches!(p.value, Property::Clip(_))).collect();
        if lines.is_empty() {
            continue;
        }
        let shape = object.get(|p| if let Property::Shape(s) = p { Some(s.clone()) } else { None });
        let path = match shape {
            Some(Shape::Model(path)) if crate::gltf::is_gltf(&path) => path,
            _ => {
                found.push(Problem {
                    line: lines[0].line,
                    kind: "no_clips",
                    what: format!("'{}' has clip lines, but only a glTF model has clips", object.name),
                    fix: "give it shape model FILE.gltf (a model with animations), or drop the clip lines".into(),
                    error: true,
                });
                continue;
            }
        };
        if !loaded.iter().any(|(p, _)| *p == path) {
            // A broken model is reported by `models::problems`; its clips are then unknown.
            let clips = (images.models.gltf(&dir.join(&path)))
                .ok()
                .map(|m| m.rig.map_or(Vec::new(), |r| r.clips.into_iter().map(|c| c.name).collect()));
            loaded.push((path.clone(), clips));
        }
        let Some(Some(clips)) = loaded.iter().find(|(p, _)| *p == path).map(|(_, c)| c.as_ref()) else { continue };
        for line in lines {
            let Property::Clip(c) = &line.value else { continue };
            if clips.iter().any(|n| n.eq_ignore_ascii_case(&c.name)) {
                continue;
            }
            let has = if clips.is_empty() { "none".to_string() } else { clips.join(", ") };
            found.push(Problem {
                line: line.line,
                kind: "unknown_clip",
                what: format!("model {path} has no clip '{}' (it has: {has})", c.name),
                fix: format!(
                    "use one of the clips it has{}",
                    crate::script::did_you_mean(&c.name, clips.iter().map(String::as_str))
                ),
                error: true,
            });
        }
    }
    found
}
