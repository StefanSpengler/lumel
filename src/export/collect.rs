//! Which files a game uses, found by following what each file names from
//! the start scene: a scene's images, models (and a glTF model's .bin and
//! image files), sounds, scripts and UI files; a UI file's fonts, sounds,
//! images and icons; and every scene reached from there (`load-scene` in
//! `on`, object and `bind` lines, a UI's `scene` action, `load_scene("NAME")`
//! in a script), each followed the same way. Each name is resolved as the
//! engine resolves it at run time (relative to the file that names it; a
//! script's scene relative to the scene running it). The game's folder is
//! the start scene's: every file must be inside it, by its real path
//! (links followed). Nothing is packed while any problem is left; the error
//! lists them all.

use lumel::control::bind::BindAction;
use lumel::control::command::Command;
use lumel::scene_file::{self, Property, SceneFile, Shape};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    /// Scenes found but not yet followed.
    todo: Vec<PathBuf>,
    problems: Vec<String>,
}

/// A path as people write it, without the `\\?\` that Windows' real paths start with.
fn plain(path: &Path) -> String {
    let shown = path.display().to_string();
    shown.strip_prefix(r"\\?\").map_or(shown.clone(), str::to_string)
}

/// Every file the game starting at `start` uses, or every problem found.
pub fn collect(start: &Path) -> Result<Collected, String> {
    let real =
        std::fs::canonicalize(start).map_err(|e| format!("can't read the start scene {}: {e}", start.display()))?;
    let root = real.parent().ok_or("the start scene has no folder")?.to_path_buf();
    let mut walk = Walk { root, files: BTreeMap::new(), todo: Vec::new(), problems: Vec::new() };
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    walk.add("the command line", walk.root.clone().as_path(), &name);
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
    /// Adds the file `name` means in `dir` (as `from` names it); its real path if it can go in.
    fn add(&mut self, from: &str, dir: &Path, name: &str) -> Option<PathBuf> {
        let wanted = dir.join(name);
        let real = match std::fs::canonicalize(&wanted) {
            Ok(real) if real.is_file() => real,
            _ => {
                self.problems.push(format!("missing: {from} names {name}, which is not there ({})", plain(&wanted)));
                return None;
            }
        };
        let Ok(inside) = real.strip_prefix(&self.root) else {
            let (real, root) = (plain(&real), plain(&self.root));
            self.problems.push(format!("outside the game folder: {from} names {name} ({real}; the folder is {root})"));
            return None;
        };
        let parts: Option<Vec<&str>> = inside.components().map(|c| c.as_os_str().to_str()).collect();
        let Some(path) = parts.map(|p| p.join("/")).filter(|p| lumel::assets::pack::valid_path(p)) else {
            self.problems.push(format!("bad name: {from} names {name}, whose name can't go in a game"));
            return None;
        };
        match self.files.get(&path.to_lowercase()) {
            Some((other, real_other)) if *real_other != real => {
                self.problems.push(format!("duplicate name: {path} and {other} differ only in case"));
                None
            }
            Some(_) => Some(real),
            None => {
                self.files.insert(path.to_lowercase(), (path, real.clone()));
                if real.extension().is_some_and(|e| e.eq_ignore_ascii_case("scene")) {
                    self.todo.push(real.clone());
                }
                Some(real)
            }
        }
    }

    /// The pack path of an added file, for messages.
    fn shown(&self, real: &Path) -> String {
        real.strip_prefix(&self.root).map_or_else(|_| real.display().to_string(), |p| p.display().to_string())
    }

    /// The scene `load-scene NAME` (or `load_scene("NAME")`) means from a scene in `dir`.
    fn load_scene(&mut self, from: &str, dir: &Path, name: &str) {
        let name = name.trim();
        let file = if name.ends_with(".scene") { name.to_string() } else { format!("{name}.scene") };
        self.add(from, dir, &file);
    }

    fn scene(&mut self, real: &Path) {
        let shown = self.shown(real);
        let dir = real.parent().unwrap_or(Path::new("")).to_path_buf();
        let text = match std::fs::read_to_string(real) {
            Ok(text) => text,
            Err(e) => return self.problems.push(format!("unreadable: {shown}: {e}")),
        };
        let (scene, problems) = scene_file::parse(&text);
        if let Some(errors) = scene_file::errors(&shown, &problems) {
            return self.problems.push(format!("errors: {}", errors.replace('\n', "\n  ")));
        }
        let at = |line: usize| format!("{shown} line {line}");
        for p in scene.objects.iter().flat_map(|o| &o.properties) {
            match &p.value {
                Property::Texture(path) => {
                    self.add(&at(p.line), &dir, path);
                }
                Property::Shape(Shape::Model(path)) => {
                    let Some(model) = self.add(&at(p.line), &dir, path) else { continue };
                    if lumel::gltf::is_gltf(path) {
                        self.model(&model);
                    }
                }
                Property::On(rule) => self.command(&at(p.line), &dir, &rule.command),
                Property::Do(command) => self.command(&at(p.line), &dir, command),
                _ => {}
            }
        }
        for cue in &scene.sounds {
            for file in &cue.value.files {
                self.add(&at(cue.line), &dir, file);
            }
        }
        let objects = scene.objects.iter().flat_map(|o| &o.properties).filter_map(|p| match &p.value {
            Property::Script(path) => Some((p.line, path)),
            _ => None,
        });
        for (line, path) in scene.script.iter().map(|s| (s.line, &s.value)).chain(objects) {
            if let Some(script) = self.add(&at(line), &dir, path) {
                self.script(&script, &dir);
            }
        }
        for rule in &scene.rules {
            self.command(&at(rule.line), &dir, &rule.value.command);
        }
        for bind in &scene.binds {
            match &bind.value.action {
                BindAction::Command(command) => self.command(&at(bind.line), &dir, command),
                BindAction::Ui(words) => {
                    let words: Vec<&str> = words.iter().map(String::as_str).collect();
                    if let Ok(lumel::ui::Action::Scene(to)) = lumel::ui::read_action(&words) {
                        self.add(&at(bind.line), &dir, &to);
                    }
                }
                BindAction::Camera(_) => {}
            }
        }
        for ui in &scene.ui {
            if let Some(file) = self.add(&at(ui.line), &dir, &ui.value) {
                self.ui(&file);
            }
        }
    }

    fn command(&mut self, from: &str, dir: &Path, command: &Command) {
        if let Command::LoadScene(name) = command {
            self.load_scene(from, dir, name);
        }
    }

    /// A glTF model's .bin and image files.
    fn model(&mut self, real: &Path) {
        let shown = self.shown(real);
        let dir = real.parent().unwrap_or(Path::new("")).to_path_buf();
        match std::fs::read(real).map_err(|e| e.to_string()).and_then(|bytes| lumel::gltf::files(&bytes)) {
            Ok(files) => {
                for f in files {
                    self.add(&shown, &dir, &f);
                }
            }
            Err(e) => self.problems.push(format!("errors: {shown}: {e}")),
        }
    }

    /// The scenes a script loads by name, relative to `scene_dir` (the scene running it).
    fn script(&mut self, real: &Path, scene_dir: &Path) {
        let shown = self.shown(real);
        let found = std::fs::read_to_string(real)
            .map_err(|e| e.to_string())
            .and_then(|text| lumel::script::scenes_loaded(&text).map_err(|p| format!("line {}: {}", p.line, p.what)));
        match found {
            Err(e) => self.problems.push(format!("errors: {shown}: {e}")),
            Ok(found) => {
                for (line, name) in found {
                    let from = format!("{shown} line {line}");
                    match name {
                        Some(name) => self.load_scene(&from, scene_dir, &name),
                        None => self.problems.push(format!(
                            "unknown scene: {from} loads a scene by a name worked out while the game runs, \
                             which export can't follow (write it as load_scene(\"NAME\"))"
                        )),
                    }
                }
            }
        }
    }

    /// A UI file's fonts, sounds, images and the scenes its buttons load.
    fn ui(&mut self, real: &Path) {
        let shown = self.shown(real);
        let dir = real.parent().unwrap_or(Path::new("")).to_path_buf();
        let text = match std::fs::read_to_string(real) {
            Ok(text) => text,
            Err(e) => return self.problems.push(format!("unreadable: {shown}: {e}")),
        };
        let (file, problems) = lumel::ui::parse(&text);
        if let Some(errors) = scene_file::errors(&shown, &problems) {
            return self.problems.push(format!("errors: {}", errors.replace('\n', "\n  ")));
        }
        let at = |line: usize| format!("{shown} line {line}");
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
            if let Prop::File(path) | Prop::Press(Action::Scene(path)) | Prop::Back(Action::Scene(path)) = &p.value {
                self.add(&at(p.line), &dir, path);
            }
        }
    }
}
