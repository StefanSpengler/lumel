//! Scripts in the running world: a scene's `script FILE.script` lines
//! (above the objects: the scene's script; in an object block: that
//! object's), loaded with the world, run as handlers of its events.
//!
//! # How scripts run
//!
//! Each file is compiled once against [`super::schema::SCHEMA`]; each object
//! with a `script` line gets its own instance (its own globals, `self` = it),
//! and so does each copy spawned from it (a template's copies too), made
//! when its `spawned` event is heard, just before its handler runs. Top
//! levels run when the world is built: the scene's script first, then the
//! objects' in slot order.
//!
//! Scripts hear the event queue (`rules.rs`) at each drain, after the
//! scene file's `on` lines and before a Rust [`super::Listener`]: an event
//! about an object runs that object's script, then the scene's; a
//! scene-wide event (start, step, timer, custom) runs the scene's script,
//! then every object's in slot order. Handlers get the event's values
//! (`schema::EVENTS`). `step` and `hit` are only sent while something
//! handles them, so a scene without them pays nothing.
//!
//! All scripts share one instruction budget per step (`script-budget`,
//! default [`DEFAULT_BUDGET`]); a handler that runs out stops with a line
//! error, and the rest of that step's handlers are skipped (said once).
//! A runtime error stops only that handler. Errors and `print` lines come
//! back from the step as `Event::ScriptError` and `Event::Log` (play traces
//! show them) and are kept for `inspect` and `expect` (`Game::script_lines`).
//!
//! A reload ([`Game::reload_script`], the window's live reload) compiles
//! the file again; if it has no errors every instance of it starts over
//! (globals and `random` reset, the top level runs again); the world,
//! object properties and `set_value` values stay.

use super::rules::{EventKind, WorldEvent};
use super::schema::SCHEMA;
use super::script_host::{gid, sid, World};
use super::{Event, Game, ObjectId};
use crate::script::Schema;
use crate::script::{Program, Script, Value};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Instructions all scripts may use in one step unless the scene says (`script-budget`).
pub const DEFAULT_BUDGET: u64 = 200_000;
/// Log lines and errors the game keeps (the oldest go first).
pub const KEPT_LINES: usize = 1000;
/// The most items a list value holds (a UI `repeat` shows at most this many).
pub const MAX_LIST: usize = 500;

/// One script file of the scene.
struct File {
    /// As the scene wrote it.
    path: String,
    /// Where it is on disk.
    full: PathBuf,
    program: Rc<Program>,
}

/// One running copy of a file.
struct Instance {
    owner: Option<ObjectId>,
    file: u16,
    script: Script,
}

/// The scene's scripts. See the module doc.
pub(super) struct Scripts {
    files: Vec<File>,
    scene: Option<Instance>,
    /// One per object with a script, by slot.
    objects: Vec<Instance>,
    // Indices into objects, in the same slot order as a full scan.
    listeners: Option<std::collections::HashMap<String, Vec<usize>>>,
    budget: u64,
    /// What is left of this step's budget.
    left: u64,
    /// The budget ran out this step (said once).
    out: bool,
}

impl Drop for Scripts {
    /// The scene unloads (another scene, a restart, the game ends): its
    /// scripts go first, then the cycles their values made are freed now,
    /// not when a later scene happens to make enough lists to collect.
    fn drop(&mut self) {
        drop(self.scene.take());
        drop(std::mem::take(&mut self.objects));
        crate::script::value::collect_cycles();
        // The game's other parts (queued events' values) drop after this: once more at the next call.
        crate::script::value::collect_soon();
    }
}

/// What the game keeps of its scripts' output, for `inspect` and `expect`.
#[derive(Clone, Debug, Default)]
pub struct ScriptLines {
    /// `print` lines, the last 1000 (`KEPT_LINES`).
    pub log: Vec<String>,
    /// Errors (script and rule), the last 1000 (`KEPT_LINES`).
    pub errors: Vec<String>,
}

/// A scene's script files as compiled programs: the scene's own line first,
/// then each object's in file order, once per file. `Err` names the first
/// file that can't be read or has errors (`check` lists them all).
pub fn compile_scene_scripts(
    scene_file: &crate::scene_file::SceneFile,
    dir: &Path,
) -> Result<Vec<(String, PathBuf, Program)>, String> {
    let mut out: Vec<(String, PathBuf, Program)> = Vec::new();
    for path in scene_file.script_paths() {
        if out.iter().any(|(p, ..)| p == path) {
            continue;
        }
        let full = dir.join(path);
        let source =
            crate::assets::read_to_string(&full).map_err(|e| format!("can't read script {}: {e}", full.display()))?;
        let program = compile(path, &source)?;
        out.push((path.to_string(), full, program));
    }
    Ok(out)
}

/// Compiles one script against the game's names; `Err` lists its errors.
fn compile(path: &str, source: &str) -> Result<Program, String> {
    let (program, problems) = crate::script::compile(path, source, &super::schema::SCHEMA);
    program.ok_or_else(|| {
        let errors: Vec<String> = problems.iter().filter(|p| p.error).map(|p| format!("{path}:{p}")).collect();
        errors.join("\n")
    })
}

impl Scripts {
    pub(super) fn invalidate(&mut self) {
        self.listeners = None;
    }

    fn index_handlers(&mut self, game: &Game) {
        self.objects.retain(|s| s.owner.is_some_and(|o| game.get(o).is_some()));
        let mut listeners = std::collections::HashMap::<String, Vec<usize>>::new();
        for (i, instance) in self.objects.iter().enumerate() {
            for (event, _) in &instance.script.program().handlers {
                listeners.entry(event.clone()).or_default().push(i);
            }
        }
        self.listeners = Some(listeners);
    }

    fn program(&self, file: u16) -> Rc<Program> {
        self.files[file as usize].program.clone()
    }

    /// Whether any file handles `event`.
    pub(super) fn handles(&self, event: &str) -> bool {
        self.files.iter().any(|f| f.program.handler(event).is_some())
    }

    /// The buttons the files name as texts in `held`, `pressed`, `released` and `axis`.
    fn keys_read(&self) -> u64 {
        self.files.iter().flat_map(|f| &f.program.inputs).filter_map(|k| key_bit(k)).fold(0, |a, b| a | b)
    }

    /// Runs `on_EVENT` of instance `at` (the scene's, or object `at`) if it
    /// has one, against what is left of the step's budget.
    fn call(&mut self, game: &mut Game, at: Option<usize>, event: &str, args: &[Value], other: Option<ObjectId>) {
        let instance = match at {
            Some(i) => &mut self.objects[i],
            None => self.scene.as_mut().expect("called for the scene's script"),
        };
        if !instance.script.handles(event) {
            return;
        }
        if self.left == 0 {
            if !std::mem::replace(&mut self.out, true) {
                let what = format!("this step's script budget of {} instructions is used up: the rest of this step's handlers are skipped (raise it with script-budget N)", self.budget);
                game.script_note(Event::ScriptError(what));
            }
            return;
        }
        let left = self.left;
        let mut world = World { game, me: instance.owner, other };
        let result = instance.script.handle(event, args, &mut world, left);
        let used = instance.script.used().min(left);
        self.left -= used;
        if let Err(mut e) = result {
            if used >= left {
                e.message = format!(
                    "ran out of this step's script budget ({} instructions for all scripts; a loop that never ends? raise it with script-budget N)",
                    self.budget
                );
            }
            game.script_note(Event::ScriptError(e.to_string()));
        }
    }

    /// Starts an instance of `file` for `owner`: its top level runs now.
    fn start(&mut self, game: &mut Game, owner: Option<ObjectId>, file: u16, budget: u64) -> Instance {
        let mut script = Script::new(self.program(file), owner.map(sid));
        let mut world = World { game, me: owner, other: None };
        if let Err(e) = script.start(&mut world, budget) {
            game.script_note(Event::ScriptError(e.to_string()));
        }
        Instance { owner, file, script }
    }

    /// The instance of object `id`, if it is alive and has one.
    fn find(&self, id: ObjectId) -> Option<usize> {
        let i = self.objects.binary_search_by_key(&id.index, |s| s.owner.expect("objects' instances").index).ok()?;
        (self.objects[i].owner == Some(id)).then_some(i)
    }

    /// Gives a just-spawned object its own instance if it has a script.
    fn adopt(&mut self, game: &mut Game, id: ObjectId) {
        let Some(file) = game.get(id).and_then(|t| t.script) else { return };
        if self.find(id).is_some() {
            return;
        }
        let left = self.left;
        let instance = self.start(game, Some(id), file, left);
        self.left -= instance.script.used().min(left);
        self.invalidate();
        match self.objects.binary_search_by_key(&id.index, |s| s.owner.expect("objects' instances").index) {
            Ok(i) => self.objects[i] = instance, // a removed object's slot, taken again
            Err(i) => self.objects.insert(i, instance),
        }
    }

    /// Runs every handler `event` wakes, in the order of the module doc.
    fn heard(&mut self, game: &mut Game, event: &WorldEvent) {
        let name = event.kind.name();
        if matches!(event.kind, EventKind::Custom(_)) && SCHEMA.event(name).is_some() {
            return; // a rule's `emit start`: on_start is for the engine's start only
        }
        let args = arguments(event);
        match event.about {
            Some(id) => {
                if event.kind == EventKind::Spawned {
                    self.adopt(game, id);
                }
                if let Some(i) = self.find(id) {
                    self.call(game, Some(i), name, &args, event.other);
                }
                if self.scene.is_some() {
                    self.call(game, None, name, &args, event.other);
                }
            }
            None => {
                if self.scene.is_some() {
                    self.call(game, None, name, &args, event.other);
                }
                if self.listeners.is_none() {
                    self.index_handlers(game);
                }
                let listeners = self.listeners.take().expect("indexed above");
                if let Some(indices) = listeners.get(name) {
                    for &i in indices {
                        self.call(game, Some(i), name, &args, event.other);
                    }
                }
                self.listeners = Some(listeners);
            }
        }
    }
}

/// The values an event hands its handler (`schema::EVENTS`).
fn arguments(event: &WorldEvent) -> Vec<Value> {
    let obj = |id: Option<ObjectId>| id.map_or(Value::Nil, |id| Value::Obj(sid(id)));
    match &event.kind {
        EventKind::Start | EventKind::Step => Vec::new(),
        EventKind::Timer(name)
        | EventKind::Leaving(name)
        | EventKind::SceneLoaded(name)
        | EventKind::Respawned(name) => vec![Value::text(name)],
        EventKind::SaveLoaded(version) => vec![Value::Num(*version as f64)],
        EventKind::Custom(_) | EventKind::Ui | EventKind::ValueChanged => event.args.0.clone(),
        EventKind::TrackFinished(name) => vec![Value::text(name)],
        EventKind::ClipFinished(clip) => vec![obj(event.about), Value::text(clip)],
        EventKind::SceneFinished(p) => vec![Value::text(&p.script_name())],
        EventKind::Finished(p) => vec![obj(event.about), Value::text(super::schema::script_name(*p))],
        EventKind::Hit(impulse) => vec![obj(event.about), obj(event.other), Value::Num(*impulse as f64)],
        EventKind::Touched | EventKind::Left | EventKind::Collected | EventKind::Spawned | EventKind::Destroyed => {
            vec![obj(event.about), obj(event.other)]
        }
    }
}

impl Game {
    /// Loads a scene's scripts (`programs` from [`compile_scene_scripts`]): every
    /// object whose `script` line names one gets it, and every top level
    /// runs, the scene's first. Nothing without scripts.
    pub(super) fn load_scripts(
        &mut self,
        scene_file: &crate::scene_file::SceneFile,
        programs: Vec<(String, PathBuf, Program)>,
    ) {
        if programs.is_empty() {
            return;
        }
        if self.queries.is_none() && programs.iter().any(|(_, _, p)| p.asks_world()) {
            self.queries = Some(Box::new(super::query_index::Index::new(self)));
        }
        let files: Vec<File> =
            programs.into_iter().map(|(path, full, p)| File { path, full, program: Rc::new(p) }).collect();
        let mut paths = std::collections::HashMap::with_capacity(files.len());
        for (i, file) in files.iter().enumerate() {
            paths.entry(file.path.as_str()).or_insert(i as u16);
        }
        let index = |path: &str| paths.get(path).copied();
        let scene_script = scene_file.script.as_ref().and_then(|s| index(&s.value));
        for object in &scene_file.objects {
            let Some(file) = object.script().and_then(index) else { continue };
            if let Some(t) = self.find(&object.name).and_then(|id| self.get_mut(id)) {
                t.script = Some(file);
            }
        }
        self.mark_felt(&files, scene_script);
        let budget = scene_file.script_budget.as_ref().map_or(DEFAULT_BUDGET, |b| b.value);
        let mut s =
            Scripts { files, scene: None, objects: Vec::new(), listeners: None, budget, left: budget, out: false };
        self.rules.listening = true;
        self.listen_for(self.rules.line_events, |e| s.handles(e));
        self.keys_read = s.keys_read();
        if let Some(file) = scene_script {
            let instance = s.start(self, None, file, budget);
            s.scene = Some(instance);
        }
        let owners: Vec<(ObjectId, u16)> =
            self.things().filter(|(_, t)| !t.template).filter_map(|(id, t)| Some((id, t.script?))).collect();
        for (id, file) in owners {
            let instance = s.start(self, Some(id), file, budget);
            s.objects.push(instance);
        }
        self.scripts = Some(Box::new(s));
    }

    /// Touching an object a script listens for (`on_touched`, `on_left`:
    /// its own script's, or the scene's for every object) does something,
    /// so the step must watch it; templates too, so their copies are watched.
    fn mark_felt(&mut self, files: &[File], scene_script: Option<u16>) {
        let feels = |file: Option<u16>| {
            file.is_some_and(|f| ["touched", "left"].iter().any(|e| files[f as usize].program.handler(e).is_some()))
        };
        let everywhere = feels(scene_script);
        for slot in self.slots.iter_mut() {
            if let Some(t) = slot.thing.as_mut() {
                t.felt = everywhere || feels(t.script);
            }
        }
        self.active = (0..self.slots.len() as u32)
            .filter(|&i| self.slots[i as usize].thing.as_ref().is_some_and(|t| t.active()))
            .collect();
    }

    /// The step begins: the scripts' budget is full again.
    pub(super) fn refill_scripts(&mut self) {
        let Some(mut s) = self.scripts.take() else { return };
        (s.left, s.out) = (s.budget, false);
        // Copies whose `spawned` event was dropped (too many or too deep).
        for id in std::mem::take(&mut self.unadopted) {
            s.adopt(self, id);
        }
        self.scripts = Some(s);
    }

    /// Runs the scripts' handlers for `event` (from the drain, `rules.rs`).
    pub(super) fn run_scripts(&mut self, event: &WorldEvent) {
        let Some(mut s) = self.scripts.take() else { return };
        s.heard(self, event);
        self.scripts = Some(s);
    }

    /// A script's log line or error: into the step's events and the kept lines.
    pub(super) fn script_note(&mut self, event: Event) {
        match &event {
            Event::Log(line) => keep(&mut self.lines.log, line.clone()),
            Event::ScriptError(what) => keep(&mut self.lines.errors, what.clone()),
            _ => return,
        }
        self.rules.report.push(event);
    }

    /// A rule's error, kept with the scripts' (the step already reports it).
    pub(super) fn keep_error(&mut self, what: String) {
        keep(&mut self.lines.errors, what);
    }

    /// Sets the named value `name` (a number, text or bool) that UI labels
    /// show as `{name}` (`set_value` in scripts).
    pub fn set_value(&mut self, name: &str, value: Value) -> Result<(), String> {
        let ok = !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !ok {
            return Err(format!("'{name}' is not a value name (letters, digits and _, at most 64)"));
        }
        let flat = |v: &Value| matches!(v, Value::Num(_) | Value::Str(_) | Value::Bool(_));
        // A list is copied as it is now: changing the script's list later doesn't change the value.
        let value = match value {
            Value::List(list) => {
                let items = list.0.borrow();
                if items.len() > MAX_LIST {
                    return Err(format!("a list value holds at most {MAX_LIST} items, not {}", items.len()));
                }
                if let Some(bad) = items.iter().find(|v| !flat(v) && !matches!(v, Value::Obj(_))) {
                    return Err(format!(
                        "a list value holds numbers, texts, bools and objects, not a {}",
                        bad.ty().name()
                    ));
                }
                Value::list(items.clone())
            }
            v if flat(&v) => v,
            v => return Err(format!("a value is a number, text, bool or list, not a {}", v.ty().name())),
        };
        match self.values.binary_search_by(|v| v.0.as_str().cmp(name)) {
            Ok(i) => self.values[i].1 = value,
            Err(_) if self.values.len() >= 1000 => return Err("a game keeps at most 1000 named values".into()),
            Err(i) => self.values.insert(i, (name.to_string(), value)),
        }
        Ok(())
    }

    /// The named value `name`, if a script set it.
    pub fn value(&self, name: &str) -> Option<&Value> {
        let i = self.values.binary_search_by(|v| v.0.as_str().cmp(name)).ok()?;
        Some(&self.values[i].1)
    }

    /// Every named value as UI labels show it (numbers as `print` writes
    /// them, objects by name), by name; a list as its item count, then
    /// `NAME.1`, `NAME.2`... for its items (what a UI `repeat` reads).
    pub fn value_texts(&self) -> Vec<(String, String)> {
        let show = |v: &Value| {
            let mut out = String::new();
            let mut name = |id| self.get(gid(id)).map_or(String::new(), |t| t.name.clone());
            crate::script::value::show(v, &mut name, &[], &mut out);
            out
        };
        let mut out = Vec::with_capacity(self.values.len());
        for (n, v) in &self.values {
            match v {
                Value::List(list) => {
                    let items = list.0.borrow();
                    out.push((n.clone(), items.len().to_string()));
                    out.extend(items.iter().enumerate().map(|(k, item)| (format!("{n}.{}", k + 1), show(item))));
                }
                v => out.push((n.clone(), show(v))),
            }
        }
        out
    }

    /// What the scripts printed and every script or rule error so far.
    pub fn script_lines(&self) -> &ScriptLines {
        &self.lines
    }

    /// The scene's script files: (as written, where on disk).
    pub fn script_files(&self) -> Vec<(&str, &Path)> {
        let files = self.scripts.as_ref().map_or(&[][..], |s| &s.files[..]);
        files.iter().map(|f| (f.path.as_str(), f.full.as_path())).collect()
    }

    /// Compiles the script file at `full` (one of [`Game::script_files`])
    /// from `source` again and, if it has no errors, starts every instance
    /// of it over (their top levels run; errors come with the next step's
    /// events). The world stays. `Err` lists its errors, and the old script runs on.
    pub fn reload_script(&mut self, full: &Path, source: &str) -> Result<usize, String> {
        let Some(mut s) = self.scripts.take() else { return Err("this scene has no scripts".into()) };
        let result = (|| -> Result<usize, String> {
            let file = s.files.iter().position(|f| f.full == full).ok_or("not a script of this scene")?;
            let program = Rc::new(compile(&s.files[file].path, source)?);
            s.files[file].program = program.clone();
            let budget = s.budget;
            let mut count = 0;
            s.invalidate();
            let instances = s.scene.iter_mut().chain(s.objects.iter_mut());
            for instance in instances.filter(|i| i.file as usize == file) {
                if instance.owner.is_some_and(|o| self.get(o).is_none()) {
                    continue;
                }
                let mut world = World { game: self, me: instance.owner, other: None };
                if let Err(e) = instance.script.reload(program.clone(), &mut world, budget) {
                    self.script_note(Event::ScriptError(e.to_string()));
                }
                count += 1;
            }
            Ok(count)
        })();
        self.listen_for(self.rules.line_events, |e| s.handles(e));
        self.mark_felt(&s.files, s.scene.as_ref().map(|i| i.file));
        // Keys the scripts hear but leave their jobs to (`watch`) stay unstolen.
        self.keys_read = s.keys_read() & !self.binds.seen;
        self.scripts = Some(s);
        result
    }
}

/// Adds `line` to a kept list, dropping the oldest past [`KEPT_LINES`].
fn keep(list: &mut Vec<String>, line: String) {
    if list.len() >= KEPT_LINES {
        list.remove(0);
    }
    list.push(line);
}

fn key_bit(name: &str) -> Option<u64> {
    crate::control::bind::Button::from_name(name).map(|b| b.bit())
}
