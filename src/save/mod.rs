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
//!
//! Files: `mod.rs` (Saved, Save, Saves: the folder, write, read with the
//! fallback, delete, list; slot names), `text.rs` (the file's lines, values
//! as text, quoting, the checksum), `folder.rs` (which folder: `--saves`,
//! `LUMEL_SAVES`, Saved Games, or a throwaway one for headless runs).

pub mod folder;
pub mod text;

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
}

impl Drop for Saves {
    fn drop(&mut self) {
        if self.throwaway {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

impl Saves {
    /// Saves in `dir` (made when the first save is written).
    pub fn new(dir: PathBuf, throwaway: bool) -> Saves {
        Saves { dir, throwaway }
    }

    /// Where the files go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file(&self, slot: &str, end: &str) -> PathBuf {
        self.dir.join(format!("{slot}.save{end}"))
    }

    /// Writes `save` into `slot`, keeping the file it replaces as `.bak`.
    pub fn write(&self, slot: &str, save: &Save) -> Result<(), String> {
        check_slot(slot)?;
        let error =
            |what: &str, e: std::io::Error| format!("can't {what} save '{slot}' in {}: {e}", self.dir.display());
        std::fs::create_dir_all(&self.dir).map_err(|e| error("make the folder for", e))?;
        let (tmp, file, bak) = (self.file(slot, ".tmp"), self.file(slot, ""), self.file(slot, ".bak"));
        {
            use std::io::Write;
            let mut out = std::fs::File::create(&tmp).map_err(|e| error("write", e))?;
            out.write_all(text::write(save).as_bytes()).map_err(|e| error("write", e))?;
            out.sync_all().map_err(|e| error("flush", e))?;
        }
        if file.exists() {
            replace(&file, &bak).map_err(|e| error("keep the old", e))?;
        }
        replace(&tmp, &file).map_err(|e| error("finish", e))
    }

    /// The save in `slot`: the file, or its `.bak` if the file is missing or
    /// broken. `Ok(None)`: there is none. `Err`: both are broken (says why).
    pub fn read(&self, slot: &str) -> Result<Option<Save>, String> {
        check_slot(slot)?;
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
        Ok(self.file(slot, "").exists() || self.file(slot, ".bak").exists())
    }

    /// Deletes `slot`'s file and backup; false if there was none.
    pub fn delete(&self, slot: &str) -> Result<bool, String> {
        check_slot(slot)?;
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
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        let mut slots: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".save.bak").or(n.strip_suffix(".save")).map(str::to_string))
            .filter(|s| check_slot(s).is_ok())
            .collect();
        slots.sort();
        slots.dedup();
        slots
    }
}

/// The biggest save file read (1000 values of the longest text fit).
pub const MAX_BYTES: usize = 64 << 20;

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
