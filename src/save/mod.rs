//! Saving and loading a game's named values: save files in a folder, one per
//! slot, that people can read and agents can diff. The game (`game::saving`)
//! decides what goes in one and when; this module owns the files.
//!
//! # How saving works
//!
//! A slot `NAME` is the file `NAME.save` in the game's save folder
//! ([`folder`]): letters, digits, `-` and `_`, at most 64, and none of the
//! names Windows keeps for devices (`con`, `nul`, `com1`...), so a slot can
//! never name a path. The file's lines are in `text.rs`: the game, the save
//! version, the scene and the values, then a checksum.
//!
//! A write goes to `NAME.save.tmp` in the same folder, is flushed to the disk
//! (`File::sync_all`, which is `FlushFileBuffers`), then the old file
//! becomes `NAME.save.bak` and the new one takes its place, each with
//! `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` (`sys::files`). A rename
//! is not crash-proof on every disk, so reading falls back: a file whose
//! check fails (or that is missing while its `.bak` is there) is read from
//! the `.bak`; if that fails too there is no save, and the error says why.
//! All of a write happens on one thread per folder (`writer.rs`), so a game
//! step never waits for the disk (a flush took 2 ms to 4.5 s on a busy
//! PC); the game is told how it went [`TOLD_AFTER`] steps later. Until a
//! slot's save is on the disk, reading it gives the save as written and
//! listing includes it; deleting waits for the queued writes first.
//!
//! Files: `mod.rs` (Saved, Save, Saves: the folder, write, read with the
//! fallback, delete, list; slot names), `text.rs` (the file's lines, values
//! as text, quoting, the checksum), `folder.rs` (which folder: `--saves`,
//! `LUMEL_SAVES`, Saved Games, or a throwaway one for headless runs).

pub mod folder;
pub mod text;
mod writer;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

/// A saved value: what `set_value` holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    Num(f64),
    Text(String),
    Bool(bool),
}

/// One save file's contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// The game it belongs to.
    pub game: String,
    /// The scene's `save-version` when it was written (0 without one).
    pub version: u32,
    /// The scene it was saved in, as `scene()` names it.
    pub scene: String,
    /// Sorted by name, one each.
    pub values: Vec<(String, Saved)>,
}

/// Whether `name` is a value name: letters, digits and `_`, 1 to 64.
pub fn value_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Device names Windows reserves in every folder, whatever the extension.
const DEVICES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// `Err` says why `slot` can't name a save (it would reach outside the folder, say).
pub fn check_slot(slot: &str) -> Result<(), String> {
    let ok = !slot.is_empty()
        && slot.len() <= 64
        && slot.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !DEVICES.contains(&slot.to_ascii_lowercase().as_str());
    if ok {
        Ok(())
    } else {
        Err(format!("'{slot}' is not a save slot: use letters, digits, - and _ (at most 64), like \"slot1\""))
    }
}

/// The save folder of one game.
#[derive(Debug)]
pub struct Saves {
    dir: PathBuf,
    /// Made for this run only: removed when the last game using it goes.
    throwaway: bool,
    /// The thread writing this folder's saves, started by the first one.
    writer: RefCell<Option<writer::Writer>>,
    /// Saves written whose result the game hasn't been told: (the tick it is told at, number, slot).
    due: RefCell<VecDeque<(u64, u64, String)>>,
    /// Each slot's last save asked for, with its number, until the disk has it.
    queued: RefCell<HashMap<String, (u64, Save)>>,
    /// [`Saves::tick`]s so far.
    ticks: Cell<u64>,
}

/// Steps after a save that the game is told how it went (two seconds):
/// always the same step, whatever the disk's speed, so a run replays the
/// same; that step waits for the disk only if it is still behind (a flush
/// took up to 0.3 s on a busy PC, once 4.5 s).
pub const TOLD_AFTER: u64 = 120;

/// Saves told about at once that need no more room: those made within
/// [`TOLD_AFTER`] steps (two every step); the lists are made this big at
/// the first save, so a game saving often doesn't grow them as it runs.
pub const TOLD_ROOM: usize = 256;

impl Drop for Saves {
    fn drop(&mut self) {
        // The queued saves reach the disk before the folder may go.
        drop(self.writer.take());
        if self.throwaway {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

impl Saves {
    /// Saves in `dir` (made when the first save is written).
    pub fn new(dir: PathBuf, throwaway: bool) -> Saves {
        let (writer, due, queued) = Default::default();
        Saves { dir, throwaway, writer, due, queued, ticks: Cell::new(0) }
    }

    /// `slot`'s save as last written, while the disk doesn't have it yet.
    fn queued(&self, slot: &str) -> Option<Save> {
        let mut queued = self.queued.borrow_mut();
        let &(id, _) = queued.get(slot)?;
        let done = self.writer.borrow_mut().as_mut().map_or(true, |w| w.finished(id));
        if done {
            queued.remove(slot);
            return None;
        }
        queued.get(slot).map(|q| q.1.clone())
    }

    /// One game step: the saves whose results are due now (see
    /// [`TOLD_AFTER`]), each with how it went.
    pub fn tick(&self) -> Vec<(String, Result<(), String>)> {
        self.ticks.set(self.ticks.get() + 1);
        if let Some(w) = self.writer.borrow_mut().as_mut() {
            w.take_ready();
        }
        let mut told = Vec::new();
        let mut due = self.due.borrow_mut();
        while due.front().is_some_and(|d| d.0 <= self.ticks.get()) {
            let (_, id, slot) = due.pop_front().expect("looked at above");
            let result = self.writer.borrow_mut().as_mut().map_or(Ok(()), |w| w.wait(id));
            told.push((slot, result));
        }
        told
    }

    /// Waits until every save asked for is on the disk (deleting does this first).
    pub fn flush(&self) {
        if let Some(w) = self.writer.borrow_mut().as_mut() {
            w.flush();
        }
    }

    /// Where the files go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file(&self, slot: &str, end: &str) -> PathBuf {
        self.dir.join(format!("{slot}.save{end}"))
    }

    /// Writes `save` into `slot`, keeping the file it replaces as `.bak`, on
    /// the writer thread: this returns at once, and [`Saves::tick`] tells
    /// how it went. `Err` only for a slot that can't be one.
    pub fn write(&self, slot: &str, save: &Save) -> Result<(), String> {
        check_slot(slot)?;
        let mut writer = self.writer.borrow_mut();
        if writer.is_none() {
            *writer = Some(writer::Writer::start()?);
            self.due.borrow_mut().reserve(TOLD_ROOM);
        }
        let id = writer.as_mut().expect("started above").ask(self.dir.clone(), slot, text::write(save));
        self.due.borrow_mut().push_back((self.ticks.get() + TOLD_AFTER, id, slot.to_string()));
        self.queued.borrow_mut().insert(slot.to_string(), (id, save.clone()));
        Ok(())
    }

    /// The save in `slot`: the one written last if the disk doesn't have it
    /// yet, else the file, or its `.bak` if the file is missing or broken.
    /// `Ok(None)`: there is none. `Err`: both are broken (says why).
    pub fn read(&self, slot: &str) -> Result<Option<Save>, String> {
        check_slot(slot)?;
        if let Some(save) = self.queued(slot) {
            return Ok(Some(save));
        }
        let attempt = |path: PathBuf| -> Option<Result<Save, String>> {
            let bytes = std::fs::read(&path).ok()?;
            if bytes.len() > MAX_BYTES {
                return Some(Err(format!("it is over {MAX_BYTES} bytes")));
            }
            Some(String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string()).and_then(|t| text::read(&t)))
        };
        let main = attempt(self.file(slot, ""));
        if let Some(Ok(save)) = main {
            return Ok(Some(save));
        }
        match (main, attempt(self.file(slot, ".bak"))) {
            (_, Some(Ok(save))) => Ok(Some(save)),
            (None, None) => Ok(None),
            (Some(Err(e)), _) | (None, Some(Err(e))) => {
                Err(format!("save '{slot}' is broken and so is its backup ({e}): there is no save to load"))
            }
            (Some(Ok(_)), _) => unreachable!("returned above"),
        }
    }

    /// Whether `slot` has a save (its file or its backup).
    pub fn has(&self, slot: &str) -> Result<bool, String> {
        check_slot(slot)?;
        Ok(self.queued(slot).is_some() || self.file(slot, "").exists() || self.file(slot, ".bak").exists())
    }

    /// Deletes `slot`'s file and backup; false if there was none.
    pub fn delete(&self, slot: &str) -> Result<bool, String> {
        check_slot(slot)?;
        self.flush(); // a queued save of it would come back after
        let had = self.has(slot)?;
        for end in ["", ".bak", ".tmp"] {
            let path = self.file(slot, end);
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| format!("can't delete {}: {e}", path.display()))?;
            }
        }
        Ok(had)
    }

    /// Every slot with a save, sorted.
    pub fn list(&self) -> Vec<String> {
        let queued: Vec<String> = self.queued.borrow().keys().cloned().collect();
        let queued = queued.into_iter().filter(|slot| self.queued(slot).is_some());
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            let mut slots: Vec<String> = queued.collect();
            slots.sort();
            return slots;
        };
        let mut slots: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".save.bak").or(n.strip_suffix(".save")).map(str::to_string))
            .chain(queued)
            .filter(|s| check_slot(s).is_ok())
            .collect();
        slots.sort();
        slots.dedup();
        slots
    }
}

/// The biggest save file read (1000 values of the longest text fit).
pub const MAX_BYTES: usize = 64 << 20;

/// Puts `text` on the disk as `slot`'s file in `dir`: written to `.tmp`
/// and flushed, the old file kept as `.bak`, then the new one moved in
/// (the writer thread runs this).
fn write_file(dir: &Path, slot: &str, text: &str) -> Result<(), String> {
    let error = |what: &str, e: std::io::Error| format!("can't {what} save '{slot}' in {}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| error("make the folder for", e))?;
    let file = |end: &str| dir.join(format!("{slot}.save{end}"));
    let (tmp, file, bak) = (file(".tmp"), file(""), file(".bak"));
    {
        use std::io::Write;
        let mut out = std::fs::File::create(&tmp).map_err(|e| error("write", e))?;
        out.write_all(text.as_bytes()).map_err(|e| error("write", e))?;
        out.sync_all().map_err(|e| error("flush", e))?;
    }
    if file.exists() {
        replace(&file, &bak).map_err(|e| error("keep the old", e))?;
    }
    replace(&tmp, &file).map_err(|e| error("finish", e))
}

/// Moves `from` over `to` (replacing it) and waits until the disk has it.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        crate::sys::files::move_replacing(from, to)
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(from, to)
    }
}

#[cfg(test)]
mod tests;
