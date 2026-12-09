//! What a new scene's game takes over from the run when it starts: the first
//! scene of a run, a switch (`switch.rs`), a live reload of the running
//! scene, or a fresh start for a recording. The list of what carries over
//! and why is in `switch.rs`.

use super::rules::EventKind;
use super::{Game, ScriptLines};
use crate::control::bind::BindAction;
use crate::control::command::{SceneValue, Value as GameValue};
use crate::save::Saves;
use crate::script::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What a new scene's game takes over from the run (see `switch.rs`).
#[derive(Debug, Default)]
pub struct Carry {
    pub root: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub saves: Option<Rc<Saves>>,
    /// The game's name (from the first scene's `game` line or folder).
    pub game: String,
    pub(super) steps: u64,
    pub(super) loads: u32,
    pub(super) save_version: u32,
    pub(super) kept: BTreeSet<String>,
    pub(super) values: Vec<(String, Value)>,
    pub(super) lines: ScriptLines,
    pub(super) arrival: Option<(String, Option<u32>)>,
    /// The window's scene properties and the moved keys (`options_value.rs`):
    /// a scene without lines of its own keeps the run's.
    pub(super) options: Vec<(SceneValue, GameValue)>,
}

impl Carry {
    /// The first scene of a run, from the file at `path`, its saves in `saves`.
    pub fn start(path: &Path, game: String, saves: Saves) -> Carry {
        let path = super::switch::tidy(path);
        let root = path.parent().map(Path::to_path_buf);
        Carry { root, file: Some(path), saves: Some(Rc::new(saves)), game, ..Carry::default() }
    }
}

impl Game {
    /// What a live reload of the running scene keeps: the run (root, saves,
    /// name, keep values, switch count), not the step count or printed lines.
    pub fn carry_for_reload(&self) -> Carry {
        let values = self.values.iter().filter(|(n, _)| self.run.kept.contains(n)).cloned().collect();
        let (root, file, saves) = (self.run.root.clone(), self.run.file.clone(), self.run.saves.clone());
        let (game, kept) = (self.run.game.clone(), self.run.kept.clone());
        let save_version = self.run.save_version;
        let options = self.options();
        Carry {
            root,
            file,
            saves,
            game,
            kept,
            values,
            loads: self.run.loads,
            save_version,
            options,
            ..Carry::default()
        }
    }

    /// What carries of the window and the keys: the window's properties, and
    /// each key the player picked while it ran (a scene's own bindings stay its own).
    pub(super) fn options(&self) -> Vec<(SceneValue, GameValue)> {
        let window = [
            SceneValue::WindowSize,
            SceneValue::Fullscreen,
            SceneValue::Vsync,
            SceneValue::Antialias,
            SceneValue::Renderer,
        ];
        let window = window.into_iter().map(|p| (p, self.scene_property(p)));
        // Only keys picked while it ran: a key the scene's own lines or scripts took stays here.
        window.chain(self.keys_chosen.iter().cloned()).collect()
    }

    /// The running scene as `play` starts it: its files and the game's name,
    /// and no saves (a throwaway folder once one is made), so a recording
    /// started from it replays the same with `play`.
    pub fn carry_fresh(&self) -> Carry {
        let (root, file) = (self.run.root.clone(), self.run.file.clone());
        Carry { root, file, game: self.run.game.clone(), ..Carry::default() }
    }

    /// Takes over `carry` as the scene `scene_file` starts (before its scripts load).
    pub(super) fn arrive(&mut self, scene_file: &crate::scene_file::SceneFile, carry: Carry) {
        (self.steps, self.run.born, self.run.loads) = (carry.steps, carry.steps, carry.loads);
        for clock in &mut self.rules.clocks {
            clock.next = clock.next.map(|n| n + carry.steps);
        }
        self.tracks_begin_at(carry.steps);
        let lines = &scene_file.game_lines;
        for v in &lines.values {
            // Checked when the file was read.
            let _ = self.set_value(&v.value.name, super::saving::to_value(&v.value.start));
        }
        for (name, value) in carry.values {
            let _ = self.set_value(&name, value);
        }
        self.run.kept = carry.kept;
        self.run.kept.extend(lines.values.iter().filter(|v| v.value.keep).map(|v| v.value.name.clone()));
        (self.run.root, self.run.file, self.run.saves, self.run.game) =
            (carry.root, carry.file, carry.saves, carry.game);
        // A scene's line sets it for the rest of the run; a scene without one keeps the run's.
        self.run.save_version = lines.save_version.as_ref().map_or(carry.save_version, |v| v.value);
        (self.lines, self.run.arrival) = (carry.lines, carry.arrival);
        let own: Vec<SceneValue> = scene_file.scene_values().into_iter().map(|(p, _)| p).collect();
        // A `bind KEY move MOVE` line is the scene's own say over that move too.
        let bound = |p: SceneValue| {
            let key = p.key_move();
            scene_file.binds.iter().any(|b| key.is_some_and(|k| b.value.action == BindAction::Move(k)))
        };
        for (p, value) in carry.options.into_iter().filter(|&(p, _)| !own.contains(&p) && !bound(p)) {
            // Unchanged it leaves the scene's bits alone; read in range when it was set.
            if self.scene_property(p) != value {
                let _ = self.set_scene(p, value, 0.0, crate::control::command::Ease::Linear);
            }
        }
    }

    /// `scene_loaded` and `save_loaded`, right after the first step's `start`.
    pub(super) fn arrival_events(&mut self) {
        if let Some((from, version)) = self.run.arrival.take() {
            self.emit(EventKind::SceneLoaded(from), None, None);
            if let Some(v) = version {
                self.emit(EventKind::SaveLoaded(v), None, None);
            }
        }
    }

    /// The step the scene began at (0 for the first scene).
    pub fn born(&self) -> u64 {
        self.run.born
    }
}
