//! Saving and loading named values from the running game (`save`, `load`,
//! `has_save`, `delete_save`, `saves` in scripts). The files are
//! `crate::save`'s; this is what goes into one and what a load does.
//!
//! `save(slot)` writes every named value now (`save(slot, names)` only
//! those), with the game's name, the scene's `save-version` and the scene's
//! name. `load(slot)` reads the file now: no save gives false; a broken one
//! (and its backup) gives false and a script error saying why; a save of
//! another game, or whose scene is gone, is an error at the call. A good
//! one is a switch request (`switch.rs`): at the end of the step the save's
//! scene loads, the keep values carry over, then the saved values are set
//! on top, and the first step sends `save_loaded(version)` after
//! `scene_loaded`. The step reports each save and load (play traces show
//! them, with every loaded value, so a replay can be checked). The file is
//! written on another thread; one the disk failed to take is told
//! `crate::save::TOLD_AFTER` steps later as "save SLOT failed" and a script
//! error saying why.

use super::switch::Request;
use super::{Event, Game};
use crate::save::{Save, Saved, Saves};
use crate::script::Value;
use std::rc::Rc;

/// A saved value as a script holds it.
pub(super) fn to_value(v: &Saved) -> Value {
    match v {
        Saved::Num(x) => Value::Num(*x),
        Saved::Text(s) => Value::text(s),
        Saved::Bool(b) => Value::Bool(*b),
    }
}

fn to_saved(v: &Value) -> Option<Saved> {
    match v {
        Value::Num(x) => Some(Saved::Num(*x)),
        Value::Str(s) => Some(Saved::Text(s.to_string())),
        Value::Bool(b) => Some(Saved::Bool(*b)),
        _ => None,
    }
}

impl Game {
    /// The game's saves (a throwaway folder if the run gave none).
    fn saves(&mut self) -> Rc<Saves> {
        self.run.saves.get_or_insert_with(|| Rc::new(crate::save::folder::throwaway())).clone()
    }

    /// Where this game's saves go.
    pub fn save_folder(&mut self) -> std::path::PathBuf {
        self.saves().dir().to_path_buf()
    }

    /// Writes the named values (all, or `names`) into `slot`.
    pub fn save(&mut self, slot: &str, names: Option<&[String]>) -> Result<(), String> {
        let mut values = Vec::new();
        for (name, v) in &self.values {
            if names.map_or(true, |names| names.contains(name)) {
                values.push((name.clone(), to_saved(v).expect("values are numbers, texts or bools")));
            }
        }
        if let Some(missing) = names.and_then(|n| n.iter().find(|n| self.value(n).is_none())) {
            return Err(format!("there is no value called {missing} to save (set_value makes one)"));
        }
        let save =
            Save { game: self.run.game.clone(), version: self.run.save_version, scene: self.scene_name(), values };
        self.saves().write(slot, &save)?;
        self.rules.report.push(Event::Save(format!("saved {slot}")));
        Ok(())
    }

    /// Each step: a save the disk failed to take, told
    /// `crate::save::TOLD_AFTER` steps after `save` ("save SLOT failed" and
    /// a script error saying why, which `expect no-errors` catches).
    pub(super) fn tell_saves(&mut self) {
        let Some(saves) = self.run.saves.clone() else { return };
        for (slot, result) in saves.tick() {
            if let Err(e) = result {
                self.rules.report.push(Event::Save(format!("save {slot} failed")));
                self.script_note(Event::ScriptError(e));
            }
        }
    }

    /// Reads `slot` and, if there is a good save, asks for it to load at the
    /// end of the step (true). False: no save (a broken one also logs why).
    pub fn load(&mut self, slot: &str) -> Result<bool, String> {
        let save = match self.saves().read(slot) {
            Ok(Some(save)) => save,
            Ok(None) => return Ok(false),
            Err(e) if crate::save::check_slot(slot).is_err() => return Err(e),
            Err(e) => {
                self.script_note(Event::ScriptError(e));
                return Ok(false);
            }
        };
        if save.game != self.run.game {
            return Err(format!("save '{slot}' is from the game '{}', not '{}'", save.game, self.run.game));
        }
        let root = self.run.root.clone().unwrap_or_default();
        if let Err(e) = super::switch::saved_scene_path(&root, &save.scene) {
            return Err(format!("save '{slot}' was made in scene '{}', which is not there any more: {e}", save.scene));
        }
        self.request(Request::Load(slot.to_string(), Box::new(save)));
        Ok(true)
    }

    /// Whether `slot` has a save.
    pub fn has_save(&mut self, slot: &str) -> Result<bool, String> {
        self.saves().has(slot)
    }

    /// Deletes `slot`'s save (and backup); false if there was none.
    pub fn delete_save(&mut self, slot: &str) -> Result<bool, String> {
        self.saves().delete(slot)
    }

    /// Every slot with a save, sorted.
    pub fn save_slots(&mut self) -> Vec<String> {
        self.saves().list()
    }

    /// Waits until every save asked for is on the disk (before quitting, or
    /// before measuring what the game holds: a save on its way holds its text).
    pub fn flush_saves(&mut self) {
        if let Some(saves) = &self.run.saves {
            saves.flush();
        }
    }
}
