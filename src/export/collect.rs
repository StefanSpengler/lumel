//! Which files a game uses, found by following what each file names from
//! the start scene: a scene's images, models (and a glTF model's .bin and
//! image files), sounds, scripts, UI files and pieces (`use` lines, spawns
//! of a piece file in commands and scripts; a piece's own files the same
//! way, relative to it); a UI file's fonts, sounds, images and icons; and
//! every scene reached from there (`load-scene` in `on`, object and `bind`
//! lines, a UI's `scene` action, `load_scene` or `run("load-scene ...")` in
//! a script), each followed the same way.
//!
//! Each name is resolved as the engine resolves it at run time: relative to
//! the file that names it (a script's scene to the scene running it, a
//! bind's `scene` action to the scene's UI files), and packed under that
//! same name, because the running game looks files up by the name written,
//! not by where a link or short name leads on this disk. So a name must be
//! relative (no drive, no leading `\`) and stay inside the game's folder
//! (the start scene's), and the file it reaches must too, by its real path
//! (links followed). Nothing is packed while any problem is left; the error
//! lists them all.

use lumel::control::bind::BindAction;
use lumel::control::command::Command;
use lumel::scene_file::{self, Property, SceneFile, Shape};
use lumel::script::SceneLoad;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// What a game is made of.
pub struct Collected {
    /// Each file as (path in the pack, its file on disk), sorted by path.
    pub files: Vec<(String, PathBuf)>,
    /// The start scene's path in the pack.
    pub start: String,
    /// The start scene, read.
    pub scene: SceneFile,
}

struct Walk {
    /// The game's folder, by its real path.
    root: PathBuf,
    /// Lowercase pack path -> (pack path, real path).
    files: BTreeMap<String, (String, PathBuf)>,
    /// Scenes found but not yet followed, by pack path.
    todo: Vec<String>,
    /// Pieces followed: (pack path, the folder of the scene running them), lowercase.
    pieces: Vec<(String, String)>,
    problems: Vec<String>,
}

/// A path as people write it, without the `\\?\` that Windows' real paths start with.
fn plain(path: &Path) -> String {
    let shown = path.display().to_string();
    shown.strip_prefix(r"\\?\").map_or(shown.clone(), str::to_string)
}

/// The folder of a pack path (`""` for the game's folder).
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What `name` written in pack folder `dir` means, as the running game
/// reads it: `Err` names why it can't be (absolute, or above the folder).
fn resolve(dir: &str, name: &str) -> Result<String, &'static str> {
    let mut parts: Vec<String> = dir.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(part) => parts.push(part.to_str().ok_or("bad name")?.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop().ok_or("outside the game folder")?;
            }
            Component::Prefix(_) | Component::RootDir => return Err("absolute"),
        }
    }
    Ok(parts.join("/"))
}

/// Every file the game starting at `start` uses, or every problem found.
pub fn collect(start: &Path) -> Result<Collected, String> {
    let real =
        std::fs::canonicalize(start).map_err(|e| format!("can't read the start scene {}: {e}", start.display()))?;
    let root = real.parent().ok_or("the start scene has no folder")?.to_path_buf();
    let mut walk = Walk { root, files: BTreeMap::new(), todo: Vec::new(), pieces: Vec::new(), problems: Vec::new() };
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    walk.add("the command line", "", &name);
    let mut followed = Vec::new();
    while let Some(scene) = walk.todo.pop() {
        if !followed.contains(&scene) {
            walk.scene(&scene);
            followed.push(scene);
        }
    }
    if !walk.problems.is_empty() {
        let n = walk.problems.len();
        let list = walk.problems.join("\n  ");
        return Err(format!(
            "{n} problem{} in the game, so nothing was written:\n  {list}",
            if n == 1 { "" } else { "s" }
        ));
    }
    let text = std::fs::read_to_string(&real).map_err(|e| format!("can't read {}: {e}", real.display()))?;
    Ok(Collected { files: walk.files.into_values().collect(), start: name, scene: scene_file::parse(&text).0 })
}

impl Walk {
    /// The file a pack path names on this disk.
    fn disk(&self, path: &str) -> PathBuf {
        let mut out = self.root.clone();
        path.split('/').for_each(|part| out.push(part));
        out
    }

    /// Adds the file `name` means in pack folder `dir` (as `from` names it); its pack path if it can go in.
    fn add(&mut self, from: &str, dir: &str, name: &str) -> Option<String> {
        let path = match resolve(dir, name) {
            Ok(path) => path,
            Err(why) => {
                let fix = "write it relative to the file that names it, inside the game's folder";
                self.problems.push(format!("{why}: {from} names {name} ({fix})"));
                return None;
            }
        };
        let wanted = self.disk(&path);
        let real = match std::fs::canonicalize(&wanted) {
            Ok(real) if real.is_file() => real,
            _ => {
                self.problems.push(format!("missing: {from} names {name}, which is not there ({})", plain(&wanted)));
                return None;
            }
        };
        if !real.starts_with(&self.root) {
            let (real, root) = (plain(&real), plain(&self.root));
            self.problems.push(format!("outside the game folder: {from} names {name} ({real}; the folder is {root})"));
            return None;
        }
        if !lumel::assets::pack::valid_path(&path) {
            self.problems.push(format!("bad name: {from} names {name}, whose name can't go in a game"));
            return None;
        }
        match self.files.get(&path.to_lowercase()) {
            Some((other, real_other)) if *real_other != real => {
                self.problems.push(format!("duplicate name: {path} and {other} differ only in case"));
                None
            }
            Some(_) => Some(path),
            None => {
                self.files.insert(path.to_lowercase(), (path.clone(), real));
                if path.to_ascii_lowercase().ends_with(".scene") {
                    self.todo.push(path.clone());
                }
                Some(path)
            }
        }
    }

    /// The scene `load-scene NAME` (or `load_scene("NAME")`) means from a scene in `dir`.
    fn load_scene(&mut self, from: &str, dir: &str, name: &str) {
        let name = name.trim();
        let file = if name.ends_with(".scene") { name.to_string() } else { format!("{name}.scene") };
        self.add(from, dir, &file);
    }

    /// Reads an added file's text.
    fn text(&mut self, path: &str) -> Option<String> {
        let read = std::fs::read_to_string(self.disk(path));
        read.map_err(|e| self.problems.push(format!("unreadable: {path}: {e}"))).ok()
    }

    fn scene(&mut self, path: &str) {
        let dir = folder(path).to_string();
        let Some(text) = self.text(path) else { return };
        let (scene, problems) = scene_file::parse(&text);
        if let Some(errors) = scene_file::errors(path, &problems) {
            return self.problems.push(format!("errors: {}", errors.replace('\n', "\n  ")));
        }
        self.objects(path, &scene, &dir, &dir);
        let at = |line: usize| format!("{path} line {line}");
        for (line, piece) in scene_file::pieces::spawn_commands(&scene) {
            if let Some(piece) = self.add(&at(line), &dir, &piece) {
                self.piece(&piece, &dir);
            }
        }
        for cue in &scene.sounds {
            for file in &cue.value.files {
                self.add(&at(cue.line), &dir, file);
            }
        }
        let objects = scene.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
            Property::Script(name) => Some((p.line, name)),
            _ => None,
        });
        for (line, name) in scene.script.iter().map(|s| (s.line, &s.value)).chain(objects) {
            if let Some(script) = self.add(&at(line), &dir, name) {
                self.script(&script, &dir);
            }
        }
        for rule in &scene.rules {
            self.command(&at(rule.line), &dir, &rule.value.command);
        }
        // A bind's UI action runs from the top screen shown: relative to its UI file.
        let ui_dirs: Vec<String> =
            scene.ui.iter().filter_map(|u| resolve(&dir, &u.value).ok()).map(|p| folder(&p).to_string()).collect();
        for bind in &scene.binds {
            match &bind.value.action {
                BindAction::Command(command) => self.command(&at(bind.line), &dir, command),
                BindAction::Ui(words) => {
                    let words: Vec<&str> = words.iter().map(String::as_str).collect();
                    if let Ok(lumel::ui::Action::Scene(to)) = lumel::ui::read_action(&words) {
                        self.bound_scene(&at(bind.line), &ui_dirs, &to);
                    }
                }
                BindAction::Camera(_) | BindAction::Move(_) | BindAction::None => {}
            }
        }
        for ui in &scene.ui {
            if let Some(file) = self.add(&at(ui.line), &dir, &ui.value) {
                self.ui(&file);
            }
        }
    }

    /// The files the objects of `file` (a scene, or a piece at `path`) name:
    /// images, models and pieces relative to the file (pack folder `dir`),
    /// scenes their commands load relative to the scene running them (`scene_dir`).
    fn objects(&mut self, path: &str, file: &SceneFile, dir: &str, scene_dir: &str) {
        let at = |line: usize| format!("{path} line {line}");
        for p in file.objects.iter().flat_map(|o| &o.properties) {
            let value = match &p.value {
                Property::Override { line, .. } => line.as_ref(),
                other => other,
            };
            match value {
                Property::Texture(name) | Property::Map { path: name, .. } => {
                    self.add(&at(p.line), dir, name);
                }
                Property::Shape(Shape::Model(name)) => {
                    let Some(model) = self.add(&at(p.line), dir, name) else { continue };
                    if lumel::gltf::is_gltf(name) {
                        self.model(&model);
                    }
                }
                Property::On(rule) => self.command(&at(p.line), scene_dir, &rule.command),
                Property::Do(command) => self.command(&at(p.line), scene_dir, command),
                Property::Use(name) => {
                    if let Some(piece) = self.add(&at(p.line), dir, name) {
                        self.piece(&piece, scene_dir);
                    }
                }
                _ => {}
            }
        }
    }

    /// A piece file's own files (its scripts run for the scene in `scene_dir`), once per scene folder.
    fn piece(&mut self, path: &str, scene_dir: &str) {
        let key = (path.to_lowercase(), scene_dir.to_lowercase());
        if self.pieces.contains(&key) {
            return;
        }
        self.pieces.push(key);
        let dir = folder(path).to_string();
        let Some(text) = self.text(path) else { return };
        let (piece, problems) = scene_file::parse_piece::parse_piece(&text);
        if let Some(errors) = scene_file::errors(path, &problems) {
            return self.problems.push(format!("errors: {}", errors.replace('\n', "\n  ")));
        }
        self.objects(path, &piece, &dir, scene_dir);
        // A piece's spawn commands name pieces relative to it, as its other paths.
        for (line, spawned) in scene_file::pieces::spawn_commands(&piece) {
            if let Some(spawned) = self.add(&format!("{path} line {line}"), &dir, &spawned) {
                self.piece(&spawned, scene_dir);
            }
        }
        let scripts = piece.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
            Property::Script(name) => Some((p.line, name)),
            _ => None,
        });
        for (line, name) in scripts {
            if let Some(script) = self.add(&format!("{path} line {line}"), &dir, name) {
                self.script(&script, scene_dir);
            }
        }
    }

    /// A bind's `scene` action: from whichever UI file's screen is on top,
    /// so each folder of the scene's UI files that has it (one must).
    fn bound_scene(&mut self, from: &str, ui_dirs: &[String], to: &str) {
        let mut dirs: Vec<&String> = Vec::new();
        for d in ui_dirs {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        let found: Vec<&String> =
            dirs.iter().copied().filter(|d| resolve(d, to).is_ok_and(|p| self.disk(&p).is_file())).collect();
        // None has it: the first one's is the one to name as missing. No UI file: the action never runs.
        let wanted = if found.is_empty() { dirs.first().copied().into_iter().collect() } else { found };
        for d in wanted {
            self.add(from, d, to);
        }
    }

    fn command(&mut self, from: &str, dir: &str, command: &Command) {
        if let Command::LoadScene(name) = command {
            self.load_scene(from, dir, name);
        }
    }

    /// A glTF model's .bin and image files.
    fn model(&mut self, path: &str) {
        let dir = folder(path).to_string();
        match std::fs::read(self.disk(path)).map_err(|e| e.to_string()).and_then(|bytes| lumel::gltf::files(&bytes)) {
            Ok(files) => {
                for f in files {
                    self.add(path, &dir, &f);
                }
            }
            Err(e) => self.problems.push(format!("errors: {path}: {e}")),
        }
    }

    /// The scenes a script loads and the pieces it spawns, relative to `scene_dir` (the scene running it).
    fn script(&mut self, path: &str, scene_dir: &str) {
        let Some(text) = self.text(path) else { return };
        for (line, piece) in lumel::script::pieces_spawned(&text) {
            if let Some(piece) = self.add(&format!("{path} line {line}"), scene_dir, &piece) {
                self.piece(&piece, scene_dir);
            }
        }
        let found = match lumel::script::scenes_loaded(&text) {
            Ok(found) => found,
            Err(p) => return self.problems.push(format!("errors: {path} line {}: {}", p.line, p.what)),
        };
        for (line, load) in found {
            let from = format!("{path} line {line}");
            let what = match load {
                SceneLoad::Named(name) => {
                    self.load_scene(&from, scene_dir, &name);
                    continue;
                }
                SceneLoad::WorkedOut => "loads a scene by a name",
                SceneLoad::Command => "runs a command",
            };
            self.problems.push(format!(
                "unknown scene: {from} {what} worked out while the game runs, which export can't follow \
                 (write the scene's name as text: load_scene(\"NAME\") or run(\"load-scene NAME\"))"
            ));
        }
    }

    /// A UI file's fonts, sounds, images and the scenes its buttons load.
    fn ui(&mut self, path: &str) {
        let dir = folder(path).to_string();
        let Some(text) = self.text(path) else { return };
        let (file, problems) = lumel::ui::parse(&text);
        if let Some(errors) = scene_file::errors(path, &problems) {
            return self.problems.push(format!("errors: {}", errors.replace('\n', "\n  ")));
        }
        let at = |line: usize| format!("{path} line {line}");
        for font in &file.fonts {
            self.add(&at(font.line), &dir, &font.value.path);
        }
        for cue in &file.sounds {
            for f in &cue.value.files {
                self.add(&at(cue.line), &dir, f);
            }
        }
        for p in file.elements.iter().flat_map(|e| &e.props) {
            use lumel::ui::{Action, Prop};
            if let Prop::File(name) | Prop::Press(Action::Scene(name)) | Prop::Back(Action::Scene(name)) = &p.value {
                self.add(&at(p.line), &dir, name);
            }
        }
    }
}
