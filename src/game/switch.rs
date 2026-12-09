//! Switching scenes while the game runs: another scene file (or this one
//! again, or a save's) replaces the whole world, and only the values marked
//! `keep` carry over.
//!
//! # How a switch works
//!
//! `load_scene` (script), `load-scene NAME` (any command line: an `on` line,
//! a UI button, a `bind`), `restart_scene`/`restart-scene`, a UI `scene` or
//! `restart` action, and a save's `load` only ask ([`Game::request`]); the
//! last request of a step wins. After the step, whoever steps the game
//! (`ui_run::Session` in the binary, for the window and `play`) calls
//! [`Game::switch`]: the old scene hears `leaving(to)` (a drain: its
//! scripts can still save), then the new scene file is read and built with a
//! [`Carry`], and replaces this game. A scene that can't be read or built
//! leaves the old one running and the step reports the error.
//!
//! What carries over: the step counter (so `step()`, replays and traces go
//! on), the values marked `keep` (a `value NAME START keep` line in any
//! scene so far marks NAME for the rest of the run), the save folder, the
//! game's name, the save version (a scene's `save-version` line sets it for
//! the rest of the run), the scripts' printed lines and errors (for `expect`), and a
//! count of switches that goes into each script's `random` seed, so a scene
//! loaded again gets new numbers (the first scene's are as they always were).
//! Everything else starts again from the file: objects, physics, cameras,
//! timers (counted from the new scene's first step), rules, scripts, the
//! score and the UI. The new scene's first step sends `start`, then
//! `scene_loaded(from)`, then (after a load) `save_loaded(version)`.
//!
//! Names: `load_scene("cellar")` is `cellar.scene` in the running scene's
//! folder (`.scene` may be written or left off; subfolders like
//! `rooms/cellar` work). `scene()` names the running scene relative to the
//! first scene's folder (the game's folder) without `.scene`; saves store
//! that name, so a load finds it from any scene.

use super::rules::EventKind;
use super::{Event, Game};
use crate::save::{Save, Saves};
use crate::scene_file::{SceneFile, SceneFileTextures};
use crate::script::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What a switch asks for.
#[derive(Clone, Debug)]
pub enum Request {
    /// That scene file (already found).
    Path(PathBuf),
    /// The running scene's file again.
    Restart,
    /// A save: its slot and what was read from it.
    Load(String, Box<Save>),
}

/// What a game knows about the run it is part of (see the module doc).
#[derive(Debug, Default)]
pub(super) struct Run {
    /// The game's folder: scene names are relative to it.
    pub(super) root: Option<PathBuf>,
    /// The running scene's file.
    pub(super) file: Option<PathBuf>,
    /// Switches so far.
    pub(super) loads: u32,
    /// The step count when this scene began.
    pub(super) born: u64,
    pending: Option<Request>,
    /// Value names marked `keep` so far.
    pub(super) kept: BTreeSet<String>,
    /// `None` until the first save asks: then a throwaway folder.
    pub(super) saves: Option<Rc<Saves>>,
    pub(super) game: String,
    pub(super) save_version: u32,
    /// What the first step tells the scripts: the scene it came from, a loaded save's version.
    pub(super) arrival: Option<(String, Option<u32>)>,
}

pub use super::carry::Carry;
/// What a switch did, for the step's report.
pub struct Switched {
    /// The new scene's file.
    pub path: PathBuf,
    /// What happened: `leaving` handlers' output, the switch, a load's values.
    pub events: Vec<Event>,
}

/// A switch that couldn't be made: why, and what `leaving` did before it failed.
pub struct Failed {
    pub error: String,
    pub events: Vec<Event>,
}

/// A scene's name: `path` relative to `root`, `/` between folders, no `.scene`.
fn name_of(root: Option<&Path>, path: &Path) -> String {
    let rel = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
    let text = rel.to_string_lossy().replace('\\', "/");
    text.strip_suffix(".scene").map_or(text.clone(), str::to_string)
}

impl Game {
    /// The running scene's name (see the module doc); empty for a built-in world.
    pub fn scene_name(&self) -> String {
        self.run.file.as_deref().map_or(String::new(), |f| name_of(self.run.root.as_deref(), f))
    }

    /// The running scene's file, if it came from one.
    pub fn scene_file_path(&self) -> Option<&Path> {
        self.run.file.as_deref()
    }

    /// The scene file `name` means from the running scene (its folder; `.scene` added if left off).
    pub fn find_scene(&self, name: &str) -> Result<PathBuf, String> {
        let dir = self.run.file.as_deref().and_then(Path::parent).or(self.run.root.as_deref());
        scene_path(dir.unwrap_or(Path::new("")), name)
    }

    /// Asks for a switch at the end of the step (the last request wins).
    pub fn request(&mut self, request: Request) {
        // A UI's `scene ../hub.scene` names the same scene as `hub`.
        let request = match request {
            Request::Path(path) => Request::Path(tidy(&path)),
            other => other,
        };
        self.run.pending = Some(request);
    }

    /// Whether a switch waits for the end of the step.
    pub fn switch_pending(&self) -> bool {
        self.run.pending.is_some()
    }

    /// `load-scene NAME`: finds it now (an error if it isn't there), switches at the end of the step.
    pub(super) fn ask_scene(&mut self, name: &str) -> Result<(), String> {
        let path = self.find_scene(name)?;
        self.request(Request::Path(path));
        Ok(())
    }

    /// `restart-scene`.
    pub(super) fn ask_restart(&mut self) -> Result<(), String> {
        if self.run.file.is_none() {
            return Err("this world is not from a scene file, so it can't restart-scene".into());
        }
        self.request(Request::Restart);
        Ok(())
    }

    /// Carries out the switch the step asked for, if any (see the module doc).
    /// `Some(Err)`: the new scene can't be used; this game goes on.
    pub fn switch(&mut self) -> Option<Result<Switched, Failed>> {
        let request = self.run.pending.take()?;
        let mut events = Vec::new();
        Some(match self.switch_to(request, &mut events) {
            Ok(path) => Ok(Switched { path, events }),
            Err(error) => {
                // `expect no-errors` sees it; this scene goes on.
                self.keep_error(error.clone());
                Err(Failed { error, events })
            }
        })
    }

    fn switch_to(&mut self, request: Request, events: &mut Vec<Event>) -> Result<PathBuf, String> {
        let path = self.switch_target(&request)?;
        // Read before `leaving`: a scene with errors leaves this one untouched.
        let mut read = Some(read_scene(&path)?);
        let (from, to) = (self.scene_name(), name_of(self.run.root.as_deref(), &path));
        self.emit(EventKind::Leaving(to.clone()), None, None);
        self.drain();
        // Kept even if the switch fails below: what `leaving` did happened.
        self.end_more_rules();
        events.append(&mut self.rules.report);
        // A `leaving` handler may ask again: the last request wins, without a second `leaving`.
        let (request, path) = match self.run.pending.take() {
            Some(again) => {
                let p = self.switch_target(&again)?;
                read = None;
                (again, p)
            }
            None => (request, path),
        };
        let read = match read {
            Some(read) => read,
            None => read_scene(&path)?,
        };
        let (next, loaded) = self.next_game(&request, &path, read, from.clone())?;
        let to = next.scene_name();
        let tracing = self.rules.tracing;
        *self = next;
        self.trace_changes(tracing); // an agent's trace goes on in the next scene
        events.push(Event::Scene(format!("{from} -> {to}")));
        events.extend(loaded.map(Event::Save));
        Ok(path)
    }

    /// The scene file a request names.
    fn switch_target(&self, request: &Request) -> Result<PathBuf, String> {
        match request {
            Request::Path(path) => Ok(path.clone()),
            Request::Restart => self.run.file.clone().ok_or("this world is not from a scene file".into()),
            Request::Load(slot, save) => {
                let root = self.run.root.as_deref().unwrap_or(Path::new(""));
                saved_scene_path(root, &save.scene)
                    .map_err(|e| format!("save '{slot}' was made in scene '{}': {e}", save.scene))
            }
        }
    }

    /// The game of `path` with what carries over, and the text of a load's values.
    fn next_game(
        &mut self,
        request: &Request,
        path: &Path,
        (scene_file, textures): (SceneFile, SceneFileTextures),
        from: String,
    ) -> Result<(Game, Option<String>), String> {
        let shown = path.to_string_lossy().into_owned();
        let mut values: Vec<(String, Value)> =
            self.values.iter().filter(|(n, _)| self.run.kept.contains(n)).cloned().collect();
        let mut loaded = None;
        let mut version = None;
        if let Request::Load(slot, save) = request {
            for (name, v) in &save.values {
                values.retain(|(n, _)| n != name);
                values.push((name.clone(), super::saving::to_value(v)));
            }
            let list: Vec<String> =
                save.values.iter().map(|(n, v)| format!("{n}={}", crate::save::text::value_text(v))).collect();
            loaded = Some(format!("loaded {slot} (version {}): {}", save.version, list.join(" ")));
            version = Some(save.version);
        }
        let carry = Carry {
            root: self.run.root.clone().or_else(|| path.parent().map(Path::to_path_buf)),
            file: Some(path.to_path_buf()),
            saves: self.run.saves.clone(),
            game: self.run.game.clone(),
            steps: self.steps,
            loads: self.run.loads + 1,
            save_version: self.run.save_version,
            kept: self.run.kept.clone(),
            values,
            lines: self.lines.clone(),
            arrival: Some((from, version)),
            options: self.options(),
        };
        let dir = path.parent().unwrap_or(Path::new(""));
        let built = Game::from_scene_file_carrying(&scene_file, dir, &textures, carry);
        match built {
            Ok(game) => Ok((game, loaded)),
            Err(e) => Err(format!("{shown} {e}")),
        }
    }
}

/// `path` without `.` and with each `NAME/..` dropped, so a scene has one
/// name however it was reached (`rooms/../hub` is `hub`).
pub(super) fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The scene file at `path` and its images, or its errors.
fn read_scene(path: &Path) -> Result<(SceneFile, SceneFileTextures), String> {
    let shown = path.to_string_lossy();
    let (scene_file, problems, textures) = crate::scene_file::read_with_images(&shown)?;
    match crate::scene_file::errors(&shown, &problems) {
        Some(errors) => Err(errors),
        None => Ok((scene_file, textures)),
    }
}

/// The scene file a save's `scene` line names in the game's folder `root`.
/// A save file can be edited, so only a name inside the folder counts: no
/// drive, no leading `/`, no `..` above it.
pub(super) fn saved_scene_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let inside = tidy(Path::new(name.trim())).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if !inside {
        return Err("a save's scene must be inside the game's folder".into());
    }
    scene_path(root, name)
}

/// The scene file `name` means in `dir`: `.scene` added if left off; an error if it isn't there.
pub fn scene_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a scene needs a name".into());
    }
    let file = if name.ends_with(".scene") { name.to_string() } else { format!("{name}.scene") };
    let path = tidy(&dir.join(&file));
    if crate::assets::is_file(&path) {
        Ok(path)
    } else {
        Err(format!("there is no scene '{name}' (looked for {})", path.display()))
    }
}
