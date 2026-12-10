//! Reading scene files line by line. Every problem in the file is collected,
//! not only the first, each with its line, what is wrong and how to fix it,
//! so `check` can list them all at once. The values on each line are read in
//! `values`; this file owns the file's structure (header, start, objects,
//! comments) and the checks across objects (names, references).

use super::camera::{blend, camera_prop, mouse, CameraProp, SceneFileCamera};
use super::values::{bad, gravity, mode, property, push, start, Bad};
use super::{Names, Notes, Placed, Problem, Property, SceneFile, SceneFileObject, VERSION};
use crate::control::command::SceneValue;

/// Reads a scene file. The scene file holds every line that could be read; it is
/// only usable if none of the problems is an error.
pub fn parse(text: &str) -> (SceneFile, Vec<Problem>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text); // a byte-order mark some editors add
    let mut parser = Parser::default();
    for (i, raw) in text.lines().enumerate() {
        parser.line(i + 1, raw);
    }
    parser.finish()
}

#[derive(Default)]
struct Parser {
    scene_file: SceneFile,
    problems: Vec<Problem>,
    /// Comment lines waiting for the next line with something on it.
    pending: Vec<String>,
    header_seen: bool,
    /// Lines go into the last camera (a `camera` line came after the last `object` line, if any).
    in_camera: bool,
    /// Lines go into the last track.
    in_track: bool,
    /// A track line had an error: its own lines are skipped, not reported again.
    in_bad_track: bool,
    /// `point` lines go into the last path.
    in_path: bool,
    /// Noise lines go into the last noise block.
    in_noise: bool,
}

/// Lines that only go above the first object.
fn before_objects(scene_file: &SceneFile, keyword: &str) -> Result<(), Bad> {
    if scene_file.objects.is_empty() {
        return Ok(());
    }
    Err(bad("syntax", format!("{keyword} must come before the first object"), "move it under the header"))
}

impl Parser {
    fn report(&mut self, line: usize, (kind, what, fix): Bad, error: bool) {
        self.problems.push(Problem { line, kind, what, fix, error });
    }

    fn line(&mut self, number: usize, raw: &str) {
        let (code, comment) = crate::control::script::split_comment(raw);
        let comment = comment.map(|c| c.trim().to_string());
        let words: Vec<&str> = code.split_whitespace().collect();
        if words.is_empty() {
            self.pending.extend(comment);
            return;
        }
        let notes = Notes { above: std::mem::take(&mut self.pending), after: comment };
        if !self.header_seen {
            self.header_seen = true;
            if words.len() >= 2 && words[0].eq_ignore_ascii_case("lumel") && words[1].eq_ignore_ascii_case("scene") {
                self.scene_file.header = notes;
                if let Err(b) = version(&words[2..]) {
                    self.report(number, b, true);
                }
                return;
            }
            if words.len() >= 2 && words[0].eq_ignore_ascii_case("lumel") && words[1].eq_ignore_ascii_case("level") {
                let what = "levels are now scenes: the first line is 'lumel scene 1'";
                self.report(number, bad("syntax", what, "change 'lumel level 1' to 'lumel scene 1'"), true);
                return;
            }
            let b =
                bad("syntax", "a scene file starts with the line 'lumel scene 1'", "add 'lumel scene 1' at the top");
            self.report(number, b, true);
        }
        if let Err(b) = self.content(number, &words, notes) {
            self.report(number, b, true);
        }
    }

    fn content(&mut self, line: usize, words: &[&str], notes: Notes) -> Result<(), Bad> {
        let keyword = words[0].to_ascii_lowercase();
        let args = &words[1..];
        // A track's own lines; anything else ends the track (so camera blocks go above tracks).
        if self.in_track && super::track::KEYWORDS.contains(&keyword.as_str()) {
            let track = self.scene_file.tracks.last_mut().expect("in_track is set by a track line");
            use super::track::{Keys, TrackLine};
            let keys = match track.lines.iter().find(|l| l.value.rank() == 0).map(|l| &l.value) {
                Some(TrackLine::Moves(_)) => Keys::Object,
                Some(TrackLine::Scene) => Keys::Scene,
                _ => Keys::Camera,
            };
            let value = super::track::track_line(&keyword, args, keys)?;
            let once = !matches!(value, super::track::TrackLine::Key(_));
            if let Some(first) = track.lines.iter().find(|l| once && l.value.rank() == value.rank()) {
                let (name, k) = (&track.name, first.value.keyword());
                let what = format!("track '{name}' already has a {k} line (line {})", first.line);
                let fix = match value.rank() {
                    0 => "keep one camera, moves or scene line: a track moves one camera, one object or the scene"
                        .to_string(),
                    _ => format!("keep one {k} line"),
                };
                return Err(bad("duplicate_property", what, fix));
            }
            track.lines.push(Placed { line, notes, value });
            return Ok(());
        }
        if self.in_bad_track && super::track::KEYWORDS.contains(&keyword.as_str()) {
            return Ok(());
        }
        (self.in_track, self.in_bad_track) = (false, false);
        // A path's points; anything else ends the path.
        if self.in_path && keyword == "point" {
            let path = self.scene_file.paths.last_mut().expect("in_path is set by a path line");
            path.points.push(Placed { line, notes, value: super::PathPoint::read(args)? });
            return Ok(());
        }
        self.in_path = false;
        // A noise block's lines; anything else ends it.
        if self.in_noise && super::noise::KEYWORDS.contains(&keyword.as_str()) {
            let value = super::noise::NoiseLine::read(&keyword, args)?;
            let noise = self.scene_file.noises.last_mut().expect("in_noise is set by a noise line");
            if let Some(first) = noise.lines.iter().find(|l| l.value.rank() == value.rank()) {
                let what = format!("noise '{}' already has a {keyword} line (line {})", noise.name, first.line);
                return Err(bad("duplicate_property", what, format!("keep one {keyword} line")));
            }
            noise.lines.push(Placed { line, notes, value });
            return Ok(());
        }
        self.in_noise = false;
        match keyword.as_str() {
            "lumel" => return Err(bad("syntax", "the 'lumel scene' header can only be the first line", "remove it")),
            "start" => {
                if !self.scene_file.objects.is_empty() {
                    return Err(bad("syntax", "start must come before the first object", "move it under the header"));
                }
                if let Some(first) = &self.scene_file.start {
                    let what = format!("start is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one start line"));
                }
                self.scene_file.start = Some(Placed { line, notes, value: start(args)? });
            }
            "player" => {
                if !self.scene_file.objects.is_empty() {
                    return Err(bad("syntax", "player must come before the first object", "move it under the header"));
                }
                if let Some(first) = &self.scene_file.player {
                    let what = format!("player is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one player line"));
                }
                self.scene_file.player = Some(Placed { line, notes, value: mode(args)? });
            }
            "gravity" => {
                before_objects(&self.scene_file, "gravity")?;
                if let Some(first) = &self.scene_file.gravity {
                    let what = format!("gravity is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one gravity line"));
                }
                self.scene_file.gravity = Some(Placed { line, notes, value: gravity(args)? });
            }
            "push" => {
                before_objects(&self.scene_file, "push")?;
                if let Some(first) = &self.scene_file.push {
                    let what = format!("push is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one push line"));
                }
                self.scene_file.push = Some(Placed { line, notes, value: push(args)? });
            }
            "ui" => {
                if !self.scene_file.objects.is_empty() {
                    return Err(bad("syntax", "ui must come before the first object", "move it under the header"));
                }
                if args.is_empty() {
                    return Err(bad("syntax", "ui needs a UI file", "write it like 'ui hud.ui'"));
                }
                self.scene_file.ui.push(Placed { line, notes, value: args.join(" ") });
            }
            "sound" if self.scene_file.objects.is_empty() => {
                let value = crate::audio::read_cue(args)?;
                self.scene_file.sounds.push(Placed { line, notes, value });
            }
            "bus" => {
                before_objects(&self.scene_file, "bus")?;
                let value = crate::audio::read_bus(args)?;
                self.scene_file.buses.push(Placed { line, notes, value });
            }
            "music" => {
                if !self.scene_file.objects.is_empty() {
                    return Err(bad("syntax", "music must come before the first object", "move it under the header"));
                }
                if let Some(first) = &self.scene_file.music {
                    let what = format!("music is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one music line"));
                }
                let [cue] = args else {
                    return Err(bad("syntax", "music needs one cue name", "write it as music CUE"));
                };
                self.scene_file.music = Some(Placed { line, notes, value: cue.to_string() });
            }
            "mouse" => {
                before_objects(&self.scene_file, "mouse")?;
                if let Some(first) = &self.scene_file.mouse {
                    let what = format!("mouse is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one mouse line"));
                }
                self.scene_file.mouse = Some(Placed { line, notes, value: mouse(args)? });
            }
            "blend" => {
                before_objects(&self.scene_file, "blend")?;
                self.scene_file.blends.push(Placed { line, notes, value: blend(args)? });
            }
            "bind" => {
                before_objects(&self.scene_file, "bind")?;
                let value = crate::control::bind::Binding::parse(args)?;
                self.scene_file.binds.push(Placed { line, notes, value });
            }
            "cursor" => {
                before_objects(&self.scene_file, "cursor")?;
                if let Some(first) = &self.scene_file.cursor {
                    let what = format!("cursor is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one cursor line"));
                }
                self.scene_file.cursor = Some(Placed { line, notes, value: crate::control::bind::cursor(args)? });
            }
            "track" => {
                before_objects(&self.scene_file, "track")?;
                let [name] = args else {
                    let fix = match args.len() {
                        0 => "write it like 'track sweep'".to_string(),
                        _ => format!("join the words: 'track {}'", args.join("_")),
                    };
                    (self.in_bad_track, self.in_camera) = (true, false);
                    return Err(bad("syntax", "track needs a one-word name", fix));
                };
                let track = super::SceneFileTrack { name: name.to_string(), line, notes, lines: Vec::new() };
                self.scene_file.tracks.push(track);
                (self.in_track, self.in_camera) = (true, false);
            }
            // Inside a camera block `path NAME` is the camera's line, so path blocks go above the cameras.
            "path" if !self.in_camera => {
                before_objects(&self.scene_file, "path")?;
                let [name] = args else {
                    return Err(bad("syntax", "path needs a one-word name", "write it like 'path rail'"));
                };
                if name.eq_ignore_ascii_case("none") {
                    return Err(bad(
                        "syntax",
                        "a path can't be called none (path none takes a camera off its path)",
                        "pick another name",
                    ));
                }
                let path = super::SceneFilePath { name: name.to_string(), line, notes, points: Vec::new() };
                self.scene_file.paths.push(path);
                self.in_path = true;
            }
            "noise" => {
                before_objects(&self.scene_file, "noise")?;
                self.in_camera = false;
                let [name] = args else {
                    return Err(bad("syntax", "noise needs a one-word name", "write it like 'noise shake'"));
                };
                let noise = super::noise::SceneFileNoise { name: name.to_string(), line, notes, lines: Vec::new() };
                self.scene_file.noises.push(noise);
                self.in_noise = true;
            }
            "point" => {
                let fix =
                    "put it under a 'path NAME' line above the cameras (in a camera block, path NAME is its path)";
                return Err(bad("syntax", "'point' must be inside a path", fix));
            }
            "timer" => {
                before_objects(&self.scene_file, "timer")?;
                self.scene_file.timers.push(Placed { line, notes, value: super::rules::timer(args)? });
            }
            "on" if self.scene_file.objects.is_empty() => {
                self.scene_file.rules.push(Placed { line, notes, value: super::rules::rule(args)? });
            }
            "script" if self.scene_file.objects.is_empty() => {
                if let Some(first) = &self.scene_file.script {
                    let what = format!("the scene's script is set twice (first on line {})", first.line);
                    let fix = "keep one script line above the objects (one script can emit events to others)";
                    return Err(bad("duplicate_property", what, fix));
                }
                self.scene_file.script = Some(Placed { line, notes, value: super::values::script_file(args)? });
            }
            "script-budget" => {
                before_objects(&self.scene_file, "script-budget")?;
                if let Some(first) = &self.scene_file.script_budget {
                    let what = format!("script-budget is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, "keep one script-budget line"));
                }
                self.scene_file.script_budget =
                    Some(Placed { line, notes, value: super::values::script_budget(args)? });
            }
            word if SceneValue::from_name(word).is_some() => {
                before_objects(&self.scene_file, word)?;
                let p = SceneValue::from_name(word).expect("matched above");
                if let Some(first) = self.scene_file.scene_lines.iter().find(|l| l.value.0 == p) {
                    let what = format!("{word} is set twice (first on line {})", first.line);
                    return Err(bad("duplicate_property", what, format!("keep one {word} line")));
                }
                let value = p.read(args)?;
                if let (SceneValue::Renderer, [w]) = (p, args) {
                    if !w.eq_ignore_ascii_case(crate::control::options_value::renderer_word(w)) {
                        let what = format!("renderer {w}: Direct3D 11 was removed, so Direct3D 12 draws");
                        self.report(line, bad("old_renderer", what, "write renderer d3d12"), false);
                    }
                }
                self.scene_file.scene_lines.push(Placed { line, notes, value: (p, value) });
            }
            "game" | "save-version" | "value" => {
                super::game_lines::read(&mut self.scene_file, &keyword, args, line, notes)?;
            }
            "walkmap" => super::walkmap::read(&mut self.scene_file, args, line, notes)?,
            "camera" => {
                before_objects(&self.scene_file, "camera")?;
                let [name] = args else {
                    return Err(bad("syntax", "camera needs a one-word name", "write it like 'camera follow'"));
                };
                self.scene_file.cameras.push(SceneFileCamera {
                    name: name.to_string(),
                    line,
                    notes,
                    properties: Vec::new(),
                });
                (self.in_camera, self.in_track) = (true, false);
            }
            "object" => {
                let name = args.join(" ");
                if name.is_empty() {
                    return Err(bad("syntax", "object needs a name", "write it like 'object red ball'"));
                }
                if name.bytes().all(|b| b.is_ascii_digit()) {
                    let what = format!("the name '{name}' is only a number, which commands read as an object's index");
                    return Err(bad("syntax", what, format!("add a word, like 'coin {name}'")));
                }
                self.scene_file.objects.push(SceneFileObject { name, line, notes, properties: Vec::new() });
                (self.in_camera, self.in_track) = (false, false);
            }
            _ if self.in_camera => {
                let camera = self.scene_file.cameras.last_mut().expect("in_camera is set by a camera line");
                let value = camera_prop(&keyword, args)?;
                let look = |k: &str| k == "look" || k == "look-at";
                let place = |k: &str| k == "offset" || k == "height" || k == "shoulder";
                let same = |p: &CameraProp| {
                    let (a, b) = (p.keyword(), value.keyword());
                    p.rank() == value.rank()
                        || look(a) && look(b)
                        || place(a) && place(b) && (a == "offset" || b == "offset")
                };
                if let Some(first) = camera.properties.iter().find(|p| same(&p.value)) {
                    let (name, other) = (&camera.name, first.value.keyword());
                    if other != value.keyword() && place(other) {
                        let what = format!("camera '{name}' has both {other} (line {}) and {keyword}", first.line);
                        let fix =
                            "keep only offset RIGHT UP BACK (height H is offset 0 H 0, shoulder S is offset S 0 0)";
                        return Err(bad("duplicate_property", what, fix));
                    }
                    let what = format!("{other} is already set in camera '{name}' (on line {})", first.line);
                    return Err(bad("duplicate_property", what, format!("keep one {other} line")));
                }
                camera.properties.push(Placed { line, notes, value });
            }
            _ => {
                let Some(object) = self.scene_file.objects.last_mut() else {
                    if super::track::KEYWORDS[1..].contains(&keyword.as_str()) {
                        let what = format!("'{keyword}' must be inside a track");
                        return Err(bad("syntax", what, "put it under a 'track NAME' line (above the objects)"));
                    }
                    let what = format!("'{keyword}' must be inside an object");
                    return Err(bad("syntax", what, "start an object above it with 'object NAME'"));
                };
                let value = match words[0].rsplit_once('.') {
                    // `PART.LINE ...`: a line for a part of the piece this object places.
                    Some((path, inner)) => super::pieces::override_line(path, &inner.to_ascii_lowercase(), args)?,
                    None => property(&keyword, args)?,
                };
                let twice = object.properties.iter().find(|p| super::pieces::same_line(&p.value, &value));
                let many = super::pieces::may_repeat(&value, twice.is_some());
                if let (Some(first), false) = (twice, many) {
                    let what = format!("{keyword} is set twice in '{}' (first on line {})", object.name, first.line);
                    return Err(bad("duplicate_property", what, format!("keep one {keyword} line")));
                }
                let clashes: &[(&str, &str)] = match value.keyword() {
                    "color" => &[("checker", "checker sets the color")],
                    "texture" => &[("checker", "both cover the surface")],
                    "checker" => &[("color", "checker sets the color"), ("texture", "both cover the surface")],
                    "body" => &[("mover", "both would move it")],
                    "mover" => &[("body", "both would move it")],
                    _ => &[],
                };
                if let Some((other, why)) = clashes.iter().find(|(other, _)| object.has(other)) {
                    let (name, mine) = (&object.name, value.keyword());
                    let what = format!("'{name}' has both {other} and {mine}, and {why}");
                    return Err(bad("duplicate_property", what, format!("drop the {other} line or the {mine} line")));
                }
                object.properties.push(Placed { line, notes, value });
            }
        }
        Ok(())
    }

    /// The checks across objects, then every problem in line order.
    fn finish(mut self) -> (SceneFile, Vec<Problem>) {
        if !self.header_seen {
            let b = bad("syntax", "the file is empty; a scene file starts with 'lumel scene 1'", "add that line");
            self.report(1, b, true);
        }
        self.scene_file.tail = std::mem::take(&mut self.pending);
        for (line, b, error) in across(&self.scene_file) {
            self.report(line, b, error);
        }
        self.problems.sort_by_key(|p| p.line);
        (self.scene_file, self.problems)
    }
}

/// The names `written` (a scene as read) gives that none of `expanded`'s
/// objects has: parts its pieces don't have (`door3.panl`). Reading the
/// file let any dotted name under a `use` object pass until the pieces were read.
pub(super) fn recheck_names(written: &SceneFile, expanded: &SceneFile) -> Vec<Problem> {
    let before = across(written);
    let mut strict = written.clone();
    strict.pieces.names = Some(expanded.objects.iter().map(|o| o.name.clone()).collect());
    let found = across(&strict)
        .into_iter()
        .filter(|(line, b, _)| b.0 == "missing_object" && !before.iter().any(|(l, a, _)| l == line && a.1 == b.1));
    found.map(|(line, (kind, what, fix), error)| Problem { line, kind, what, fix, error }).collect()
}

/// Every problem across a scene's objects, cameras, tracks and rules (not
/// in line order).
fn across(scene_file: &SceneFile) -> Vec<(usize, Bad, bool)> {
    let mut found = super::sounds::cue_checks(scene_file);
    let names = Names::new(scene_file);
    // A script may spawn a template by a name `check` can't follow.
    let scripted = scene_file.has_scripts();
    for (i, object) in scene_file.objects.iter().enumerate() {
        if let Some(first) = names.first(&object.name).filter(|&f| f < i).map(|f| &scene_file.objects[f]) {
            let what = format!("two objects are called '{}' (the other is on line {})", object.name, first.line);
            found.push((object.line, bad("duplicate_name", what, "rename one; case doesn't count"), true));
        }
        for p in &object.properties {
            if let Some(name) = p.value.names().filter(|name| !names.knows(scene_file, name)) {
                let what = format!("{} names '{name}', but no object in this file has that name", p.value.keyword());
                let fix = "write the name of an object in this file, last on the line";
                found.push((p.line, bad("missing_object", what, fix), true));
            }
        }
        let spawners: Vec<&SceneFileObject> =
            names.spawners(&object.name).iter().map(|&s| &scene_file.objects[s]).collect();
        if object.has("template") && spawners.is_empty() && !scripted && !super::rules::spawns(scene_file, &object.name)
        {
            let what = format!("template '{}' is never used by a spawner", object.name);
            found.push((object.line, bad("unused_template", what, "add a spawner naming it, or remove it"), false));
        }
        if let [first, second, ..] = spawners[..] {
            // Each spawner counts its own copies, so both would make "NAME #1".
            let what = format!(
                "'{}' and '{}' both copy '{}', so their copies get the same names",
                first.name, second.name, object.name
            );
            let fix = "give each spawner its own template (copy the template object under a new name)";
            found.push((second.line, bad("shared_template", what, fix), false));
        }
        if let Some(tile) = object.properties.iter().find(|p| p.value.keyword() == "tile") {
            // The tile repeats the finish maps too.
            let mapped = object.properties.iter().any(|p| matches!(p.value, Property::Map { .. }));
            if !object.has("texture") && !mapped {
                let what = format!("'{}' has a tile line but no texture, so it does nothing", object.name);
                found.push((
                    tile.line,
                    bad("unused_tile", what, "add 'texture FILE.png' or drop the tile line"),
                    false,
                ));
            }
        }
        if !object.has("shape") && !object.properties.iter().any(|p| p.value.is_part()) {
            let what = format!("'{}' has no shape and no parts, so it does nothing", object.name);
            found.push((object.line, bad("does_nothing", what, "give it a shape (shape box) or a part"), false));
        }
    }
    found.extend(super::camera::problems(scene_file, &names));
    found.extend(super::views::problems(scene_file));
    found.extend(super::track::problems(scene_file, &names));
    found.extend(super::path::problems(&scene_file.paths).into_iter().map(|(line, b)| (line, b, true)));
    found.extend(super::noise::problems(scene_file).into_iter().map(|(line, b)| (line, b, true)));
    found.extend(super::bodies::problems(scene_file));
    found.extend(super::rules::problems(scene_file, &names));
    found.extend(super::lights::problems(scene_file));
    found.extend(super::particles::problems(scene_file));
    found.extend(super::finish::problems(scene_file));
    found.extend(super::pieces::problems(scene_file));
    found
}

fn version(args: &[&str]) -> Result<(), Bad> {
    match args {
        [n] => match n.parse::<u32>() {
            Ok(VERSION) => Ok(()),
            Ok(v) if v > VERSION => Err(bad(
                "version",
                format!("this is a version {v} scene, but this lumel reads version {VERSION}"),
                "update lumel",
            )),
            _ => Err(bad("version", format!("'{n}' is not a scene version"), format!("write 'lumel scene {VERSION}'"))),
        },
        _ => Err(bad("version", "the header needs one version number", format!("write 'lumel scene {VERSION}'"))),
    }
}
