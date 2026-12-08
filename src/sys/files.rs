//! Files and known folders: moving a file over another so the disk has it
//! before the call returns (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING |
//! MOVEFILE_WRITE_THROUGH`, kernel32), and the user's Saved Games folder
//! (`SHGetKnownFolderPath(FOLDERID_SavedGames)`, shell32; the string it
//! returns is freed with `CoTaskMemFree`, ole32). Values from the Windows 10
//! SDK's `winbase.h`, `shlobj_core.h` and `knownfolders.h`.

use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
/// Don't make the folder if it isn't there (the default; `KF_FLAG_DEFAULT`).
const KF_FLAG_DEFAULT: u32 = 0;

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// FOLDERID_SavedGames: {4C5C32FF-BB9D-43b0-B5B4-2D72E54EAAA4}.
const FOLDERID_SAVED_GAMES: Guid =
    Guid { data1: 0x4C5C_32FF, data2: 0xBB9D, data3: 0x43b0, data4: [0xB5, 0xB4, 0x2D, 0x72, 0xE5, 0x4E, 0xAA, 0xA4] };

#[link(name = "kernel32")]
extern "system" {
    fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

fn wide(path: &Path) -> Vec<u16> {
    OsStr::new(path).encode_wide().chain(Some(0)).collect()
}

/// Moves `from` to `to`, replacing it, and returns once the move is on the disk.
pub fn move_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated wide strings that live through the call.
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The user's Saved Games folder (`C:\Users\NAME\Saved Games`), if Windows knows one.
pub fn saved_games() -> Option<PathBuf> {
    let mut path: *mut u16 = std::ptr::null_mut();
    // SAFETY: the GUID lives through the call; Windows writes a string it allocated into `path`.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_SAVED_GAMES, KF_FLAG_DEFAULT, std::ptr::null_mut(), &mut path) };
    let found = (hr >= 0 && !path.is_null()).then(|| {
        // SAFETY: on success `path` is a NUL-terminated wide string.
        let len = (0..).take_while(|&i| unsafe { *path.add(i) } != 0).count();
        // SAFETY: `len` characters before the NUL were just counted.
        PathBuf::from(OsString::from_wide(unsafe { std::slice::from_raw_parts(path, len) }))
    });
    // SAFETY: freed once, as the function's docs say, even when it failed (null is fine).
    unsafe { CoTaskMemFree(path.cast()) };
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_replaces_the_file_and_the_known_folder_is_found() {
        let dir = std::env::temp_dir().join(format!("lumel-move-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "new").unwrap();
        std::fs::write(&b, "old").unwrap();
        move_replacing(&a, &b).unwrap();
        let (moved, gone) = (std::fs::read_to_string(&b).unwrap(), a.exists());
        let missing = move_replacing(&a, &b).is_err();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((moved.as_str(), gone, missing), ("new", false, true));
        // Only read: nothing is written there.
        let saved = saved_games().expect("Windows 10 has a Saved Games folder");
        assert!(saved.is_absolute(), "{}", saved.display());
    }
}
