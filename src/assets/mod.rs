//! A game's files, read through one door: every loader (scenes, scripts,
//! UI files, fonts, images, models, sounds) calls [`read`],
//! [`read_to_string`], [`is_file`], [`size`] or [`read_at_most`] instead of
//! `std::fs`, so the same code reads from the disk or from the game's pack.
//! A game made by `lumel export` mounts its pack once at start ([`mount`]);
//! from then on paths are relative to the game's folder and never reach the
//! disk (a file not in the pack is "not found"). Without a pack (plain
//! lumel.exe, tests) these are `std::fs` exactly. Saves, recordings and the
//! dev tools' own files stay on the disk and don't come through here.
//!
//! Files: `pack.rs` (the pack format: writing it, reading it with every
//! bound checked; why it is laid out so: the export notes in the binary's
//! `export/mod.rs`), `pe.rs` (a .exe's headers: sections, subsystem,
//! signature), `tests.rs` (hostile packs: cut, flipped, forged). Imports
//! nothing from the crate, so any module may import it.

pub mod pack;
pub mod pe;
#[cfg(test)]
mod tests;

use pack::{Entry, Pack};
use std::io::{self, Read};
use std::path::Path;
use std::sync::OnceLock;

static MOUNTED: OnceLock<Pack> = OnceLock::new();

/// Makes `pack` the source of every game file for the rest of the run (once; a second call keeps the first).
pub fn mount(pack: Pack) -> &'static Pack {
    MOUNTED.get_or_init(|| pack)
}

/// The mounted pack, in a game made by `lumel export`.
pub fn mounted() -> Option<&'static Pack> {
    MOUNTED.get()
}

fn entry<'a>(pack: &'a Pack, path: &Path) -> io::Result<&'a Entry> {
    pack.find(path).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not among the game's files"))
}

/// The file's bytes (`std::fs::read`).
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    match mounted() {
        None => std::fs::read(path),
        Some(pack) => pack.read(entry(pack, path.as_ref())?),
    }
}

/// The file as UTF-8 text (`std::fs::read_to_string`).
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    match mounted() {
        None => std::fs::read_to_string(path),
        Some(_) => String::from_utf8(read(path)?)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8")),
    }
}

/// Whether there is a file at `path` (`Path::is_file`).
pub fn is_file(path: impl AsRef<Path>) -> bool {
    match mounted() {
        None => path.as_ref().is_file(),
        Some(pack) => pack.find(path.as_ref()).is_some(),
    }
}

/// The file's length in bytes.
pub fn size(path: impl AsRef<Path>) -> io::Result<u64> {
    match mounted() {
        None => std::fs::metadata(path).map(|m| m.len()),
        Some(pack) => entry(pack, path.as_ref()).map(|e| e.len),
    }
}

/// The file's first `limit` bytes (all of it if shorter).
pub fn read_at_most(path: impl AsRef<Path>, limit: u64) -> io::Result<Vec<u8>> {
    match mounted() {
        None => {
            let mut out = Vec::new();
            std::fs::File::open(path)?.take(limit).read_to_end(&mut out)?;
            Ok(out)
        }
        Some(_) => {
            let mut bytes = read(path)?;
            bytes.truncate(limit.min(usize::MAX as u64) as usize);
            Ok(bytes)
        }
    }
}

/// The pack of the program at `exe`: `Ok(None)` for a plain lumel.exe, an
/// `Err` for a game whose data is damaged, cut short or missing.
pub fn find(exe: &Path) -> Result<Option<Pack>, String> {
    let cant = |e: io::Error| format!("can't read the game's data from {}: {e}", exe.display());
    let file = std::fs::File::open(exe).map_err(cant)?;
    let len = file.metadata().map_err(cant)?.len();
    if let Some(pack) = Pack::open(file.try_clone().map_err(cant)?, len)? {
        return Ok(Some(pack));
    }
    let head = pack::read_at(&file, 0, len.min(4096) as usize).map_err(cant)?;
    // Not a Windows program (a build for another system): no pack.
    let Ok(layout) = pe::layout(&head) else { return Ok(None) };
    let mut end = len;
    // Signed after export: the signature follows the pack.
    if let Some((at, _)) = layout.signature().filter(|&(at, size)| at.checked_add(size) == Some(len)) {
        if let Some(pack) = Pack::open(file.try_clone().map_err(cant)?, at)? {
            return Ok(Some(pack));
        }
        end = at;
    }
    // A game (no console) or data after the program, but no pack: it was cut off.
    if layout.subsystem == pe::SUBSYSTEM_GUI || end > layout.image_end.next_multiple_of(8) {
        return Err(format!(
            "the game's data is damaged or cut short: {} has no complete pack at its end. \
             Download or copy the game again",
            exe.display()
        ));
    }
    Ok(None)
}
